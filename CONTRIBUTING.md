# Contributing to LivePad

Thanks for your interest! This guide explains how the code is organized and what a pull request should include. For diagrams of every flow, the Cloudflare services used and the full tech stack, see the [product manual](docs/MANUAL.md).

## Development setup

You need Rust 1.94+, the WebAssembly target, `worker-build`, and Node.js 20+:

```bash
rustup target add wasm32-unknown-unknown
cargo install worker-build

git clone https://github.com/JK-0/livepad.git
cd livepad
npx wrangler dev     # builds, then serves on http://localhost:8787
```

`wrangler dev` runs Cloudflare's runtime locally, including Durable Objects and their SQLite storage, so you don't need an account. It rebuilds automatically when you save a file. Open the same note in two browser windows to see syncing.

Before opening a pull request, run:

```bash
cargo fmt                                                      # format
cargo clippy --target wasm32-unknown-unknown -- -D warnings    # lint
cargo test                                                     # unit tests
```

Then try your change in `wrangler dev`.

## Continuous integration and deployment

GitHub Actions runs [`.github/workflows/ci.yml`](.github/workflows/ci.yml):

| When | What runs |
|---|---|
| Every push and pull request | `cargo fmt --check`, `cargo clippy` (WebAssembly target, warnings are errors), `cargo test`, and a full Worker build with `wrangler deploy --dry-run` |
| Push to `main`, after the checks pass | `wrangler deploy` to Cloudflare, then `scripts/smoke-test.mjs` against https://livepad.dev |

Changes that only touch Markdown files, `docs/`, `LICENSE`, `FUNDING.yml` or `dependabot.yml` skip the pipeline, so they don't redeploy. Use **Run workflow** on the Actions tab if you need a run anyway.

So **merging to `main` deploys to production.** Pull requests, including ones from forks, only run the checks and never see the deploy credentials.

To run the smoke test yourself, against production or `wrangler dev`:

```bash
node scripts/smoke-test.mjs https://livepad.dev
node scripts/smoke-test.mjs http://localhost:8787
```

Dependabot opens weekly pull requests for outdated Rust crates and GitHub Actions ([`.github/dependabot.yml`](.github/dependabot.yml)).

## Project layout

```
src/
├── lib.rs        Worker entry point: validates /ws/<code> and forwards it to the note's Durable Object
├── room.rs       NoteRoom, the Durable Object: WebSockets, relaying edits, viewer counts, saving
└── protocol.rs   Message format and code validation (no Cloudflare dependencies, so it's unit-tested)
static/
├── index.html    The notepad: HTML, CSS and plain JavaScript, with no build step
├── terms.html    Terms of Use for the hosted service
└── privacy.html  Privacy Policy for the hosted service
scripts/
└── smoke-test.mjs  Post-deploy check: pages respond, two WebSocket clients stay in sync
.github/
├── workflows/ci.yml  CI/CD pipeline
└── dependabot.yml    Weekly dependency updates
wrangler.toml     Cloudflare configuration: assets, Durable Object binding, migrations
```

## Architecture

### Requests

| Path | Handled by | Purpose |
|---|---|---|
| `/terms`, `/privacy` | Static assets | The legal pages (`terms.html`, `privacy.html`) |
| `/`, `/<code>`, anything else | Static assets | Serves `index.html`. On `/`, the page picks a random 8-character code and redirects to it. |
| `/ws/<code>` | `lib.rs` → `NoteRoom` | WebSocket for that note |

A code must be 1–32 ASCII letters or digits. The server checks this in `protocol::is_valid_code`, and the page checks the same rule in JavaScript.

Page loads never run the Worker (see `run_worker_first` in `wrangler.toml`). Static assets are free and unmetered on Cloudflare, so only WebSocket traffic counts toward Worker limits.

### `NoteRoom`, one Durable Object per note

`env.durable_object("NOTES").get_by_name(code)` always returns the same object for the same code, worldwide. That object is the single source of truth for the note.

- **WebSockets use the Hibernation API** (`state.accept_web_socket`). The runtime owns the sockets and calls `websocket_message` and `websocket_close` on the object, which lets an idle room be unloaded from memory without disconnecting anyone.
- **The fields on the struct can reset at any time.** When a room wakes from hibernation, `new` runs again, so `text`, `dirty` and `alarm_pending` start over. Anything that must survive goes in SQLite or in a socket's attachment. Each socket stores its client ID with `serialize_attachment`, which is how a room skips the sender when relaying an edit.
- **Saving:** an edit marks the room dirty and schedules an alarm 2 seconds later, if one isn't already pending. `alarm` writes the text. When the last viewer leaves, the text is written immediately.
- **Cleanup after 7 days idle:** when the last viewer leaves, `start_idle_timer` stores the time as `last_seen` and moves the alarm to 7 days later. A Durable Object has only one alarm, so `alarm` handles both jobs: it saves first, then does nothing if anyone is connected, deletes all storage with `delete_all` if `last_seen` is at least 7 days old, and otherwise reschedules for the remaining time. The `note` table is created on first save, so a deleted or never-written note has no storage at all.
- **Changing the expiry:** the 7 days is `DEFAULT_NOTE_TTL` in `room.rs`. Set the `NOTE_TTL_SECONDS` variable to override it, which is handy for testing: `npx wrangler dev --var NOTE_TTL_SECONDS:10`. If you change the expiry for livepad.dev, update `static/privacy.html` and `static/terms.html` too.
- **Storage:** each room's SQLite database has a single table holding one row:

  ```sql
  CREATE TABLE note (id INTEGER PRIMARY KEY CHECK (id = 1), text TEXT NOT NULL);
  ```

### Staying within the free plan

The free plan has daily caps on Durable Object requests and SQLite row writes. Keep these in mind:

- **Writes are the tightest limit.** Never write to SQLite on every message; keep saves batched behind the alarm.
- **Incoming WebSocket messages count as requests.** Outgoing ones are free. The page batches keystrokes so it sends at most one message per 150 ms.
- **Reconnects use exponential backoff with jitter,** so an outage doesn't turn into a reconnect storm.
- **Don't use paid-only features,** such as key-value-backed Durable Objects or Cron Triggers beyond free limits.

## WebSocket protocol

Connect to `wss://<host>/ws/<code>`, or `ws://localhost:8787/ws/<code>` locally.

**Browser → server:** a text frame containing the note's **entire** new text. Frames over 512 KiB are rejected with an `error` message. Binary frames are ignored.

**Server → browser:** JSON text frames, each with a `type`:

| Message | When |
|---|---|
| `{"type":"text","text":"..."}` | On connect (the current text), and whenever another client edits |
| `{"type":"viewers","count":2}` | Whenever someone joins or leaves, including yourself |
| `{"type":"error","message":"..."}` | Your last message was rejected |

A client never receives its own edits back.

## Tests

- `cargo test` runs the unit tests in `protocol.rs` natively.
- Durable Object behavior is tested end to end against `wrangler dev`: connect two WebSocket clients and check syncing, viewer counts, the size limit, and that text survives a restart of `wrangler dev`.
- New pure logic belongs in `protocol.rs` or another Cloudflare-free module, so it can be unit-tested.

## Pull requests

- Keep each PR focused on one change, and describe what it does and why.
- Update `README.md` if you change anything users or self-hosters see.
- Update the protocol section above if you change WebSocket messages.
- If you change what data LivePad stores or who can see it, update `static/privacy.html` too.
- If you change the Durable Object class name or add a new class, add a new `[[migrations]]` entry in `wrangler.toml`. Never edit an existing one.
- By contributing, you agree that your work is released under the project's [MIT license](LICENSE).

## Reporting bugs and ideas

Open an issue at https://github.com/JK-0/livepad/issues. For a bug, include the steps to reproduce it, what you expected, what happened, and your browser and OS.
