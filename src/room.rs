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

use std::{
    cell::{Cell, RefCell},
    time::Duration,
};

use serde::Deserialize;
use worker::*;

use crate::protocol::{MAX_NOTE_BYTES, ServerMsg};

/// How long after an edit the note is saved.
const SAVE_DELAY: Duration = Duration::from_secs(2);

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
}

#[derive(Deserialize)]
struct NoteRow {
    text: String,
}

impl DurableObject for NoteRoom {
    fn new(state: State, _env: Env) -> Self {
        // Each room has its own database holding a single row.
        if let Err(err) = state.storage().sql().exec(
            "CREATE TABLE IF NOT EXISTS note (
                id   INTEGER PRIMARY KEY CHECK (id = 1),
                text TEXT NOT NULL
            )",
            None,
        ) {
            console_error!("could not create note table: {err}");
        }
        NoteRoom {
            state,
            text: RefCell::new(None),
            dirty: Cell::new(false),
            alarm_pending: Cell::new(false),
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
        self.leave(&ws)
    }

    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> {
        self.leave(&ws)
    }

    /// The save timer fired.
    async fn alarm(&self) -> Result<Response> {
        self.alarm_pending.set(false);
        self.save()?;
        Response::ok("saved")
    }
}

impl NoteRoom {
    /// The current text, reading it from SQLite the first time.
    fn text(&self) -> Result<String> {
        if let Some(text) = self.text.borrow().as_ref() {
            return Ok(text.clone());
        }
        let rows: Vec<NoteRow> = self
            .state
            .storage()
            .sql()
            .exec("SELECT text FROM note WHERE id = 1", None)?
            .to_array()?;
        let text = rows
            .into_iter()
            .next()
            .map(|row| row.text)
            .unwrap_or_default();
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
        self.state.storage().sql().exec(
            "INSERT INTO note (id, text) VALUES (1, ?)
             ON CONFLICT(id) DO UPDATE SET text = excluded.text",
            vec![text.into()],
        )?;
        self.dirty.set(false);
        Ok(())
    }

    /// A browser disconnected: update everyone's viewer count, and save
    /// straight away if it was the last one.
    fn leave(&self, ws: &WebSocket) -> Result<()> {
        let leaving = client_id(ws);
        let remaining = self.broadcast_viewers(leaving);
        if remaining == 0 {
            self.save()?;
        }
        // Finish the closing handshake; it may already be closed.
        let _ = ws.close(Some(1000), Some("bye"));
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
