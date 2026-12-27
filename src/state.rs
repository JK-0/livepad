//! In-memory state: the notes people currently have open.
//!
//! Open notes live in memory as [`Room`]s so typing is fast. A background
//! task calls [`AppState::flush`] every few seconds to write changed notes
//! to SQLite and to drop rooms that nobody is viewing any more.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde::Serialize;
use sqlx::SqlitePool;
use tokio::sync::broadcast;

use crate::db;

/// How many unsent updates a slow client may fall behind before it skips ahead.
const CHANNEL_CAPACITY: usize = 64;

/// A message the server sends to browsers, serialized as JSON such as
/// `{"type":"text","text":"hello"}` or `{"type":"viewers","count":2}`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMsg {
    /// The full, current text of the note.
    Text { text: String },
    /// How many browser tabs have this note open.
    Viewers { count: usize },
    /// Something went wrong with the client's last message.
    Error { message: String },
}

/// What travels on a room's broadcast channel.
#[derive(Clone, Debug)]
pub struct Update {
    /// The client that caused this update, or `None` if the server did.
    /// Clients skip updates they sent themselves.
    pub from: Option<u64>,
    pub msg: ServerMsg,
}

/// One open note.
struct Room {
    text: String,
    viewers: usize,
    /// True when `text` has changed since it was last saved.
    dirty: bool,
    tx: broadcast::Sender<Update>,
}

impl Room {
    fn new(text: String) -> Self {
        Room {
            text,
            viewers: 0,
            dirty: false,
            tx: broadcast::channel(CHANNEL_CAPACITY).0,
        }
    }

    fn broadcast_viewers(&self) {
        // `send` only fails when nobody is subscribed, which is fine.
        let _ = self.tx.send(Update {
            from: None,
            msg: ServerMsg::Viewers {
                count: self.viewers,
            },
        });
    }
}

/// State shared by every request. Cloning it is cheap: the clones all
/// point at the same rooms, counter, and database pool.
#[derive(Clone)]
pub struct AppState {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    next_client_id: Arc<AtomicU64>,
    db: SqlitePool,
}

impl AppState {
    pub fn new(db: SqlitePool) -> Self {
        AppState {
            rooms: Arc::default(),
            next_client_id: Arc::default(),
            db,
        }
    }

    /// Hands out a unique ID for each new connection.
    pub fn new_client_id(&self) -> u64 {
        self.next_client_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Adds a viewer to the note `code`, loading it from the database if it
    /// isn't open yet. Returns the current text and a receiver for updates.
    ///
    /// Every successful `join` must be matched by a call to [`leave`](Self::leave).
    pub async fn join(
        &self,
        code: &str,
    ) -> Result<(String, broadcast::Receiver<Update>), sqlx::Error> {
        // Fast path: the note is already open.
        if let Some(room) = self.rooms.lock().unwrap().get_mut(code) {
            return Ok(Self::enter(room));
        }

        // Slow path: load it. The lock is NOT held here, because holding a
        // std `Mutex` across `.await` would block other connections.
        let saved = db::load_note(&self.db, code).await?.unwrap_or_default();

        // Someone else may have opened the room while we were loading;
        // `or_insert_with` keeps theirs if so.
        let mut rooms = self.rooms.lock().unwrap();
        let room = rooms
            .entry(code.to_string())
            .or_insert_with(|| Room::new(saved));
        Ok(Self::enter(room))
    }

    fn enter(room: &mut Room) -> (String, broadcast::Receiver<Update>) {
        // Subscribe first so the new viewer also receives the new count.
        let rx = room.tx.subscribe();
        room.viewers += 1;
        room.broadcast_viewers();
        (room.text.clone(), rx)
    }

    /// Removes a viewer from the note `code`.
    pub fn leave(&self, code: &str) {
        if let Some(room) = self.rooms.lock().unwrap().get_mut(code) {
            room.viewers = room.viewers.saturating_sub(1);
            room.broadcast_viewers();
        }
    }

    /// Replaces the note's text and sends it to every other viewer.
    pub fn edit(&self, code: &str, from: u64, text: String) {
        if let Some(room) = self.rooms.lock().unwrap().get_mut(code) {
            room.text.clone_from(&text);
            room.dirty = true;
            let _ = room.tx.send(Update {
                from: Some(from),
                msg: ServerMsg::Text { text },
            });
        }
    }

    /// The note's current text and viewer count, if it's open.
    pub fn snapshot(&self, code: &str) -> Option<(String, usize)> {
        let rooms = self.rooms.lock().unwrap();
        rooms.get(code).map(|r| (r.text.clone(), r.viewers))
    }

    /// Saves every changed note, then forgets notes with no viewers.
    pub async fn flush(&self) -> Result<(), sqlx::Error> {
        // 1. Copy out the changed notes and mark them clean.
        let changed: Vec<(String, String)> = {
            let mut rooms = self.rooms.lock().unwrap();
            rooms
                .iter_mut()
                .filter(|(_, room)| room.dirty)
                .map(|(code, room)| {
                    room.dirty = false;
                    (code.clone(), room.text.clone())
                })
                .collect()
        };

        // 2. Write them without holding the lock.
        if !changed.is_empty()
            && let Err(err) = db::save_notes(&self.db, &changed).await
        {
            // Mark them dirty again so the next flush retries.
            let mut rooms = self.rooms.lock().unwrap();
            for (code, _) in &changed {
                if let Some(room) = rooms.get_mut(code) {
                    room.dirty = true;
                }
            }
            return Err(err);
        }

        // 3. Drop rooms that are empty and fully saved. A room edited during
        //    step 2 is dirty again, so it stays until the next flush.
        self.rooms
            .lock()
            .unwrap()
            .retain(|_, room| room.viewers > 0 || room.dirty);
        Ok(())
    }

    /// How many notes are open in memory (used by tests).
    #[cfg(test)]
    fn open_rooms(&self) -> usize {
        self.rooms.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh database file in the system temp folder, unique per test.
    async fn test_db(name: &str) -> SqlitePool {
        let path =
            std::env::temp_dir().join(format!("livepad-test-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        db::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn new_note_starts_empty() {
        let state = AppState::new(test_db("empty").await);
        let (text, _rx) = state.join("abc").await.unwrap();
        assert_eq!(text, "");
    }

    #[tokio::test]
    async fn edits_reach_other_viewers_but_not_the_sender() {
        let state = AppState::new(test_db("broadcast").await);
        let (_, mut rx) = state.join("abc").await.unwrap();
        // Our own join announces 1 viewer.
        assert_eq!(
            rx.recv().await.unwrap().msg,
            ServerMsg::Viewers { count: 1 }
        );

        state.edit("abc", 7, "hi".into());
        let update = rx.recv().await.unwrap();
        assert_eq!(update.from, Some(7));
        assert_eq!(update.msg, ServerMsg::Text { text: "hi".into() });
    }

    #[tokio::test]
    async fn notes_survive_after_everyone_leaves() {
        let db = test_db("persist").await;
        let state = AppState::new(db.clone());

        let _ = state.join("abc").await.unwrap();
        state.edit("abc", 0, "saved text".into());
        state.leave("abc");
        state.flush().await.unwrap();
        assert_eq!(state.open_rooms(), 0, "empty room should be dropped");

        // A brand-new server (as after a restart) loads the saved text.
        let restarted = AppState::new(db);
        let (text, _rx) = restarted.join("abc").await.unwrap();
        assert_eq!(text, "saved text");
    }

    #[tokio::test]
    async fn rooms_with_viewers_stay_open() {
        let state = AppState::new(test_db("open").await);
        let _ = state.join("abc").await.unwrap();
        state.flush().await.unwrap();
        assert_eq!(state.open_rooms(), 1);
    }
}
