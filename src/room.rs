//! `NoteRoom`: one Durable Object per note.
//!
//! Cloudflare routes every connection for a given note code to the same
//! `NoteRoom` instance, wherever in the world the browsers are. The room
//! holds the WebSockets, relays edits between them, and stores the text in
//! its own private SQLite database.
//!
//! Staying inside the free plan:
//! - WebSockets use the Hibernation API (`accept_web_socket`), so an idle
//!   room is unloaded from memory and costs no duration.
//! - Edits are relayed right away, but saved at most once every
//!   [`SAVE_DELAY`] via an alarm, which keeps SQLite row writes low.
//!
//! Cleanup: when the last viewer leaves, the room notes the time and sets an
//! alarm for [`DEFAULT_NOTE_TTL`] (7 days) later. If nobody has opened the
//! note by then, the alarm deletes all of the room's storage.

use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

use serde::Deserialize;
use worker::*;

use crate::protocol::{MAX_NOTE_BYTES, ServerMsg};

/// How long after an edit the note is saved.
const SAVE_DELAY: Duration = Duration::from_secs(2);

/// How long a note is kept after its last viewer leaves. Override with the
/// `NOTE_TTL_SECONDS` variable (e.g. `wrangler dev --var NOTE_TTL_SECONDS:10`).
const DEFAULT_NOTE_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Storage key for the time (Unix ms) the last viewer left.
const LAST_SEEN_KEY: &str = "last_seen";

#[durable_object]
pub struct NoteRoom {
    state: State,
    /// The current text, loaded from SQLite on first use. `None` until then.
    /// In-memory fields reset whenever the room wakes from hibernation.
    text: RefCell<Option<String>>,
    /// True when `text` has changed since it was last saved.
    dirty: Cell<bool>,
    /// True while a save alarm is scheduled, so we don't schedule it twice.
    alarm_pending: Cell<bool>,
    /// How long to keep the note once nobody is viewing it.
    ttl: Duration,
}

#[derive(Deserialize)]
struct NoteRow {
    text: String,
}

#[derive(Deserialize)]
struct TableRow {
    #[allow(dead_code)]
    name: String,
}

impl DurableObject for NoteRoom {
    fn new(state: State, env: Env) -> Self {
        let ttl = env
            .var("NOTE_TTL_SECONDS")
            .ok()
            .and_then(|v| v.to_string().parse().ok())
            .map_or(DEFAULT_NOTE_TTL, Duration::from_secs);
        NoteRoom {
            state,
            text: RefCell::new(None),
            dirty: Cell::new(false),
            alarm_pending: Cell::new(false),
            ttl,
        }
    }

    /// A browser wants to join: accept its WebSocket and send it the note.
    async fn fetch(&self, _req: Request) -> Result<Response> {
        let pair = WebSocketPair::new()?;
        let ws = pair.server;

        // Hibernation API: the runtime holds the socket, not our code.
        self.state.accept_web_socket(&ws);
        // Tag the socket with an ID so we can skip it when relaying its own edits.
        // The ID survives hibernation because it's stored on the socket itself.
        let id = new_client_id();
        ws.serialize_attachment(id)?;

        ws.send_with_str(ServerMsg::Text { text: self.text()? }.to_json())?;
        self.broadcast_viewers(None);

        Response::from_websocket(pair.client)
    }

    /// A browser sent the note's new text.
    async fn websocket_message(
        &self,
        ws: WebSocket,
        message: WebSocketIncomingMessage,
    ) -> Result<()> {
        let WebSocketIncomingMessage::String(text) = message else {
            return Ok(()); // binary frames aren't part of the protocol
        };

        if text.len() > MAX_NOTE_BYTES {
            let message = format!("Note is too large (max {} KiB).", MAX_NOTE_BYTES / 1024);
            ws.send_with_str(ServerMsg::Error { message }.to_json())?;
            return Ok(());
        }

        let sender = client_id(&ws);
        self.broadcast(sender, &ServerMsg::Text { text: text.clone() });
        *self.text.borrow_mut() = Some(text);
        self.dirty.set(true);

        if !self.alarm_pending.get() {
            self.alarm_pending.set(true);
            self.state.storage().set_alarm(SAVE_DELAY).await?;
        }
        Ok(())
    }

    async fn websocket_close(
        &self,
        ws: WebSocket,
        _code: usize,
        _reason: String,
        _was_clean: bool,
    ) -> Result<()> {
        self.leave(&ws).await
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        self.leave(&ws).await
    }

    /// The alarm fired: either the save timer after an edit, or the cleanup
    /// timer set when the last viewer left. One handler covers both, since
    /// a Durable Object has a single alarm.
    async fn alarm(&self) -> Result<Response> {
        self.alarm_pending.set(false);
        self.save()?;

        // Someone is here; `leave` sets the cleanup timer when they go.
        if !self.state.get_websockets().is_empty() {
            return Response::ok("saved");
        }

        let storage = self.state.storage();
        let now = now_ms();
        let ttl_ms = self.ttl.as_millis() as u64;
        match storage.get::<u64>(LAST_SEEN_KEY).await? {
            Some(last_seen) if now >= last_seen + ttl_ms => {
                // Idle for the whole TTL: delete the note and all its storage.
                storage.delete_all().await?;
                *self.text.borrow_mut() = None;
                self.dirty.set(false);
                Response::ok("deleted")
            }
            Some(last_seen) => {
                // Opened again since this timer was set: wait out the rest.
                storage
                    .set_alarm(Duration::from_millis(last_seen + ttl_ms - now))
                    .await?;
                Response::ok("rescheduled")
            }
            None => {
                // No record of when it was last used; start the clock now
                // rather than risk deleting a note that's still in use.
                self.start_idle_timer().await?;
                Response::ok("rescheduled")
            }
        }
    }
}

impl NoteRoom {
    /// The current text, reading it from SQLite the first time.
    fn text(&self) -> Result<String> {
        if let Some(text) = self.text.borrow().as_ref() {
            return Ok(text.clone());
        }
        let sql = self.state.storage().sql();
        // The table only exists once the note has been saved, so a note
        // that was never written (or was cleaned up) has no storage at all.
        let tables: Vec<TableRow> = sql
            .exec(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'note'",
                None,
            )?
            .to_array()?;
        let text = if tables.is_empty() {
            String::new()
        } else {
            let rows: Vec<NoteRow> = sql
                .exec("SELECT text FROM note WHERE id = 1", None)?
                .to_array()?;
            rows.into_iter()
                .next()
                .map(|row| row.text)
                .unwrap_or_default()
        };
        *self.text.borrow_mut() = Some(text.clone());
        Ok(text)
    }

    /// Writes the text to SQLite if it changed.
    fn save(&self) -> Result<()> {
        if !self.dirty.get() {
            return Ok(());
        }
        let Some(text) = self.text.borrow().clone() else {
            return Ok(());
        };
        let sql = self.state.storage().sql();
        // Each room has its own database holding a single row.
        sql.exec(
            "CREATE TABLE IF NOT EXISTS note (
                id   INTEGER PRIMARY KEY CHECK (id = 1),
                text TEXT NOT NULL
            )",
            None,
        )?;
        sql.exec(
            "INSERT INTO note (id, text) VALUES (1, ?)
             ON CONFLICT(id) DO UPDATE SET text = excluded.text",
            vec![text.into()],
        )?;
        self.dirty.set(false);
        Ok(())
    }

    /// A browser disconnected: update everyone's viewer count. If it was the
    /// last one, save straight away and start the cleanup timer.
    async fn leave(&self, ws: &WebSocket) -> Result<()> {
        let leaving = client_id(ws);
        let remaining = self.broadcast_viewers(leaving);
        // Finish the closing handshake; it may already be closed.
        let _ = ws.close(Some(1000), Some("bye"));
        if remaining == 0 {
            self.save()?;
            self.start_idle_timer().await?;
        }
        Ok(())
    }

    /// Records now as the last time the note was used, and sets the alarm to
    /// clean it up after the TTL. This replaces any pending save alarm, which
    /// is fine because callers save first.
    async fn start_idle_timer(&self) -> Result<()> {
        let storage = self.state.storage();
        storage.put(LAST_SEEN_KEY, now_ms()).await?;
        storage.set_alarm(self.ttl).await?;
        self.alarm_pending.set(false);
        Ok(())
    }

    /// Sends the viewer count to everyone, not counting `leaving`. Returns the count.
    fn broadcast_viewers(&self, leaving: Option<u32>) -> usize {
        let count = self
            .state
            .get_websockets()
            .iter()
            .filter(|ws| leaving.is_none() || client_id(ws) != leaving)
            .count();
        self.broadcast(leaving, &ServerMsg::Viewers { count });
        count
    }

    /// Sends `msg` to every connected browser except `skip`.
    fn broadcast(&self, skip: Option<u32>, msg: &ServerMsg) {
        let json = msg.to_json();
        for ws in self.state.get_websockets() {
            if skip.is_none() || client_id(&ws) != skip {
                // A socket that's closing can fail to send; that's fine.
                let _ = ws.send_with_str(&json);
            }
        }
    }
}

/// The current time as Unix milliseconds.
fn now_ms() -> u64 {
    Date::now().as_millis()
}

/// The ID stored on a socket by `fetch`, if any.
fn client_id(ws: &WebSocket) -> Option<u32> {
    ws.deserialize_attachment().ok().flatten()
}

/// A random ID for a new connection (32-bit so it fits in a JavaScript
/// number). It only has to be unique within one
/// room, so `Math.random` is good enough here.
fn new_client_id() -> u32 {
    (js_sys::Math::random() * f64::from(u32::MAX)) as u32
}
