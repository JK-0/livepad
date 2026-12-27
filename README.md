# LivePad

**A real-time shared notepad.** Open a link, start typing, and everyone who has the same link sees your text appear live, on any device, anywhere.

No accounts, no installs, no setup: just share the URL.

## Using LivePad

1. Open the site's home page. You're taken to a brand-new note with its own address, such as `https://your-livepad-site/x8C6ybPO`.
2. Type anything.
3. Click **Copy link** and send it to someone, or open it on your phone. Everyone with the link sees changes as they happen.

Other things to know:

- **Notes are saved automatically.** Close the tab, come back later with the same link, and your text is still there.
- **The header shows who's there.** "live" means you're connected, and "2 viewers" means two tabs have the note open.
- **If your connection drops,** the note shows "reconnecting…" and resumes on its own.
- **To start fresh,** click **New note**.

> **Privacy:** anyone who has a note's link can read and edit it. There are no passwords. Don't store passwords, keys, or other secrets in LivePad.

### Limits

- A note can hold up to 512 KiB of text, which is roughly 500,000 characters.
- If two people type at exactly the same moment, the most recent change wins. This is rarely noticeable in normal use. See the [roadmap](#roadmap).

## Running your own server

### Requirements

- [Rust](https://www.rust-lang.org/tools/install) 1.94 or newer.

No separate database server is needed. LivePad stores notes in a single SQLite file that it creates for you.

### Start it

```bash
git clone https://github.com/JK-0/livepad.git
cd livepad
cargo run --release
```

Open http://localhost:3000.

### Configuration

LivePad is configured with environment variables:

| Variable | Default | Description |
|---|---|---|
| `PORT` | `3000` | Port to listen on (all network interfaces). |
| `DATABASE_URL` | `sqlite://livepad.db` | Where notes are stored. The file is created if it doesn't exist. |

Example:

```bash
PORT=8080 DATABASE_URL=sqlite:///var/lib/livepad/notes.db cargo run --release
```

### Deploying

`cargo build --release` produces a single binary at `target/release/livepad`. The web page is built into it, so that file is all you need to copy to a server.

- **Save on shutdown:** on `Ctrl+C` or `SIGTERM`, LivePad saves all open notes before exiting. While running, it saves changes every 2 seconds.
- **HTTPS:** put LivePad behind a reverse proxy such as Caddy or nginx for HTTPS. The proxy must allow WebSocket upgrades on `/ws/*`.
- **Backups:** copy the database file. While the server is running, also copy the `-wal` file next to it, or use `sqlite3 livepad.db ".backup backup.db"`.

## How it works

```
Browser A ─┐                                  ┌─ Browser C
           ├── WebSocket ──  livepad server  ──┤
Browser B ─┘             (one "room" per note) └─ ...
                                  │
                         SQLite (every 2 s)
```

Each open note is a room in memory. When someone types, their browser sends the new text, and the server shares it with everyone else in the room. A background task writes changed notes to SQLite. Notes nobody is viewing are removed from memory but stay saved on disk.

Built with [Axum](https://github.com/tokio-rs/axum), [Tokio](https://tokio.rs) and [SQLx](https://github.com/launchbadge/sqlx).

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the code layout, the WebSocket protocol, and how to run the tests.

## Roadmap

- [x] **v1:** live sync across devices
- [x] **v2:** notes saved to SQLite, live viewer count, size limit, save on shutdown
- [ ] **v3:** public deployment guide
- [ ] **v4:** conflict-free simultaneous editing with a CRDT (such as [`yrs`](https://github.com/y-crdt/y-crdt))

## License

[MIT](LICENSE)
