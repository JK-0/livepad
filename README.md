# syncpad

A real-time shared notepad written in Rust. Open a link, start typing, and everyone with the same link sees the text update live, on any device.

## Features

- Visit `/` to get a new note with a unique code (for example `/x8C6ybPO`)
- Share the URL: every open tab or device stays in sync over WebSockets
- People who join later see the current text
- Reconnects automatically if the connection drops

## Run locally

```bash
cargo run
```

Then open http://localhost:3000 in two browser windows.

## How it works

- **Axum** serves the page and upgrades `/ws/{code}` to a WebSocket.
- Each note is a "room" holding the latest text and a `tokio::sync::broadcast` channel.
- When a client sends an edit, the server stores it and broadcasts it to the other clients in the room.

## Roadmap

- [x] v1: live sync, notes kept in memory
- [ ] v2: save notes to SQLite, show how many people are viewing
- [ ] v3: deploy online
- [ ] v4: conflict-free simultaneous editing with a CRDT
