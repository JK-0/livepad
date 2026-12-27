# Contributing to LivePad

Thanks for your interest! This guide explains how the code is organized and what a pull request should include.

## Development setup

```bash
git clone https://github.com/JK-0/livepad.git
cd livepad
cargo run        # starts on http://localhost:3000 and creates ./livepad.db
```

Open the same note in two browser windows to see syncing.

Before opening a pull request, run:

```bash
cargo fmt                       # format
cargo clippy --all-targets      # lint; please fix all warnings
cargo test                      # run the tests
```

## Project layout

```
src/
├── main.rs    Configuration, HTTP routes, startup and graceful shutdown
├── ws.rs      One WebSocket connection: relays messages between a browser and its room
├── state.rs   Open notes ("rooms") in memory, viewer counts, periodic saving
└── db.rs      SQLite storage (the `notes` table)
static/
└── index.html The whole frontend: HTML, CSS and plain JavaScript, with no build step
```

`index.html` is embedded into the binary with `include_str!`, so you must rebuild after changing it.

## Architecture

### Routes

| Route | Handler | Purpose |
|---|---|---|
| `GET /` | `main::new_note` | Redirects to a new random 8-character code |
| `GET /{code}` | `main::note_page` | Serves `index.html` |
| `GET /ws/{code}` | `ws::ws_handler` | Upgrades to a WebSocket for that note |

A code must be 1–32 ASCII letters or digits. Anything else gets a `404`.

### State

`AppState` (in `state.rs`) is cloned into every request. All clones share:

- `rooms: Arc<Mutex<HashMap<String, Room>>>`: one `Room` per open note, holding its text, viewer count, a `dirty` flag, and a `tokio::sync::broadcast` channel.
- A connection ID counter, used so a client doesn't receive its own edits back.
- The SQLite connection pool.

Rules to follow when changing `state.rs`:

1. **Never hold the `Mutex` across an `.await`.** It's a `std::sync::Mutex`, and holding it while waiting would block every other connection. Copy out what you need, drop the lock, then await.
2. **Every `join` must be paired with a `leave`.** `ws::handle_socket` guarantees this. Keep that guarantee if you restructure it, or viewer counts will drift.

### Lifecycle of a note

1. **First viewer joins:** `AppState::join` loads the text from SQLite, or uses an empty string, and creates the room.
2. **Someone types:** `AppState::edit` updates the text, marks the room `dirty`, and broadcasts it.
3. **Every 2 seconds:** `AppState::flush` saves dirty rooms in one transaction, then removes rooms with no viewers and no unsaved changes. If the save fails, rooms are marked dirty again and retried.
4. **Shutdown (`Ctrl+C` or `SIGTERM`):** one final `flush` runs before the process exits.

### Database

One table, created on startup if missing:

```sql
CREATE TABLE notes (
    code       TEXT PRIMARY KEY,
    text       TEXT NOT NULL,
    updated_at INTEGER NOT NULL   -- Unix timestamp, seconds
);
```

## WebSocket protocol

Connect to `ws://<host>/ws/<code>` (or `wss://` behind HTTPS).

**Browser → server:** a text frame containing the note's **entire** new text. Frames over 512 KiB are rejected with an `error` message. Non-text frames are ignored.

**Server → browser:** JSON text frames, each with a `type`:

| Message | When |
|---|---|
| `{"type":"text","text":"..."}` | On connect (the current text), and whenever another client edits |
| `{"type":"viewers","count":2}` | Whenever someone joins or leaves, including yourself |
| `{"type":"error","message":"..."}` | Your last message was rejected |

A client never receives its own edits back. If a client falls too far behind, the server skips the backlog and sends the latest `text` and `viewers`.

## Tests

- Unit tests sit next to the code in `#[cfg(test)] mod tests` blocks.
- `state.rs` tests run against a real SQLite file in the system temp folder, so no setup is needed.
- New behavior should come with a test. Bug fixes should include a test that fails without the fix.

## Pull requests

- Keep each PR focused on one change, and describe what it does and why.
- Update `README.md` if you change anything users or self-hosters see, such as configuration, limits or behavior.
- Update the protocol section above if you change WebSocket messages.
- By contributing, you agree that your work is released under the project's [MIT license](LICENSE).

## Reporting bugs and ideas

Open an issue at https://github.com/JK-0/livepad/issues. For a bug, include the steps to reproduce it, what you expected, what happened, and your browser and OS.
