# LivePad Product Manual

A complete guide to what LivePad is, how it works, what it runs on, and how to build, deploy and operate it.

| | |
|---|---|
| **Product** | LivePad, a real-time shared notepad |
| **Live site** | https://livepad.dev |
| **Source** | https://github.com/JK-0/livepad |
| **Version** | 0.3.0 (Cloudflare Workers + Durable Objects) |
| **Maintainer** | Jignesh Kotadiya ([@JK-0](https://github.com/JK-0)) |
| **License** | MIT (code). The hosted service is covered by its [Terms](https://livepad.dev/terms) and [Privacy Policy](https://livepad.dev/privacy). |
| **Last updated** | 27 December 2026 (cloud architecture and cost section added) |

The diagrams below use [Mermaid](https://mermaid.js.org), which GitHub renders automatically.

---

## Index

1. [Product overview](#1-product-overview)
2. [User workflow](#2-user-workflow)
3. [System architecture](#3-system-architecture)
4. [Request flows](#4-request-flows)
   - 4.1 [Opening the site and creating a note](#42-opening-the-site-and-creating-a-note)
   - 4.2 [Joining a note](#43-joining-a-note)
   - 4.3 [Editing and live sync](#44-editing-and-live-sync)
   - 4.4 [Leaving a note](#45-leaving-a-note)
   - 4.5 [Reconnecting](#46-reconnecting)
5. [Note lifecycle: saving and 7-day cleanup](#5-note-lifecycle-saving-and-7-day-cleanup)
6. [Code structure](#6-code-structure)
7. [WebSocket protocol](#7-websocket-protocol)
8. [Data model and storage](#8-data-model-and-storage)
9. [Cloudflare services used](#9-cloudflare-services-used)
10. [Resources and free-plan limits](#10-resources-and-free-plan-limits)
11. [**Cloud architecture and cost**](#11-cloud-architecture-and-cost)
12. [Tech stack and versions](#12-tech-stack-and-versions)
13. [Build and deployment pipeline](#13-build-and-deployment-pipeline)
    - [CI/CD with GitHub Actions](#cicd-with-github-actions)
14. [Configuration reference](#14-configuration-reference)
15. [Operations](#15-operations)
16. [Security and privacy](#16-security-and-privacy)
17. [Limitations and roadmap](#17-limitations-and-roadmap)
18. [Version history](#18-version-history)
19. [Glossary](#19-glossary)

---

## 1. Product overview

**LivePad is a notepad you share with a link.** Open the site, type, and send the link to anyone. Everyone with that link sees the same text, and every edit appears on every device within a fraction of a second.

### Key features

| Feature | Details |
|---|---|
| Instant notes | No sign-up. Visiting the home page creates a new note with a random 8-character link. |
| Live sync | Edits reach every open copy of the note in real time over WebSockets. |
| Viewer count | The header shows how many tabs have the note open. |
| Auto-save | Notes are saved within 2 seconds of an edit, and immediately when the last viewer leaves. |
| Auto-cleanup | Notes nobody opens for 7 days are permanently deleted. |
| Global | Runs on Cloudflare's worldwide network, close to every user. |
| Free to host | Runs entirely within Cloudflare's free plan. |
| Open source | MIT-licensed Rust code. |
| Sponsorship | Optional support through [GitHub Sponsors](https://github.com/sponsors/JK-0). Payments are handled entirely by GitHub. |

### Who it's for

- **People** who need to move text between devices quickly, or write something together.
- **Developers** who want a compact, real-world example of Rust on Cloudflare Workers and Durable Objects.

### Design principles

1. **Zero friction:** no accounts, no installs. The link is the only key.
2. **Small and readable:** about 400 lines of Rust and one HTML page with no build step.
3. **Free to run:** every design choice respects the free-plan limits (see [section 10](#10-resources-and-free-plan-limits)).

---

## 2. User workflow

```mermaid
flowchart TD
    A([Open livepad.dev]) --> B[Page creates a random code<br/>and moves to livepad.dev/CODE]
    B --> C[Connected: status shows 'live']
    C --> D[Type in the note]
    D --> E{Share?}
    E -- "Copy link" --> F[Send link to another person or device]
    F --> G[They open the link and see the same text]
    G --> H[Both edit; changes appear live for everyone]
    E -- No --> I[Close the tab]
    H --> I
    I --> J{Opened again within 7 days?}
    J -- Yes --> C
    J -- No --> K([Note is deleted permanently])
```

**Screen layout**

```
┌──────────────────────────────────────────────────────────────────────┐
│ LivePad  /x8C6ybPO  ● live  2 viewers           [Copy link] New note │  header
├──────────────────────────────────────────────────────────────────────┤
│ (error banner, only when something goes wrong)                       │
├──────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  Start typing… anyone with this link sees it live.                   │  the note
│                                                                      │
├──────────────────────────────────────────────────────────────────────┤
│ © 2026 Jignesh Kotadiya · Maintained by …     Terms Privacy Source   │  footer
└──────────────────────────────────────────────────────────────────────┘
```

**Status indicator**

| Status | Meaning |
|---|---|
| ● live (green) | Connected; edits are syncing. |
| ● reconnecting… (red) | Connection lost; retrying automatically. The note is read-only until it reconnects. |
| invalid link | The URL isn't a valid note code (1–32 letters or digits). |

---

## 3. System architecture

### 3.1 System context

```mermaid
flowchart LR
    U1["Browser A<br/>(laptop)"]
    U2["Browser B<br/>(phone)"]
    U3["Browser C<br/>(anywhere)"]

    subgraph CF["Cloudflare global network"]
        direction TB
        DNS["DNS + Universal SSL<br/>livepad.dev, www.livepad.dev"]
        ASSETS["Workers Static Assets<br/>index.html, terms.html, privacy.html"]
        WORKER["Worker<br/>Rust → WebAssembly<br/>(lib.rs)"]
        subgraph DO["Durable Objects: NoteRoom class"]
            R1["NoteRoom 'x8C6ybPO'<br/>WebSockets + SQLite + Alarm"]
            R2["NoteRoom 'abc123'<br/>WebSockets + SQLite + Alarm"]
        end
    end

    U1 & U2 & U3 -->|HTTPS| DNS
    DNS -->|"/, /CODE, /terms, /privacy"| ASSETS
    DNS -->|"/ws/CODE"| WORKER
    WORKER -->|"get_by_name(CODE)"| R1
    WORKER -.-> R2
```

### 3.2 Components

| Component | Where | Responsibility |
|---|---|---|
| **Frontend** | `static/index.html` | Notepad UI. Creates note codes, opens the WebSocket, batches keystrokes, applies remote edits, shows status and viewer count, reconnects with backoff. |
| **Legal pages** | `static/terms.html`, `static/privacy.html` | Terms of Use and Privacy Policy. |
| **Worker** | `src/lib.rs` | Entry point for `/ws/*`. Validates the code and the WebSocket upgrade, then forwards the request to the note's Durable Object. Holds no state. |
| **NoteRoom** (Durable Object) | `src/room.rs` | One instance per note. Holds all WebSockets for that note, relays edits, broadcasts viewer counts, saves to SQLite, and cleans up after 7 idle days. |
| **Protocol** | `src/protocol.rs` | Message types, size limit and code validation. No Cloudflare dependencies, so it's unit-tested natively. |

### 3.3 Why this architecture

- **One Durable Object per note** gives each note a single, globally unique "meeting point." All viewers of a note connect to the same instance, so there's one source of truth with no locks or shared database.
- **Static assets for pages** means page loads never run code, and are free and unmetered.
- **WebSocket Hibernation** lets idle rooms leave memory without disconnecting anyone, so an idle note costs nothing.

---

## 4. Request flows

### 4.1 Opening the site and creating a note

```mermaid
sequenceDiagram
    actor User
    participant B as Browser
    participant A as Static Assets
    User->>B: Visit https://livepad.dev/
    B->>A: GET /
    A-->>B: index.html
    Note over B: Path is "/": generate an 8-char code<br/>with crypto.getRandomValues
    B->>B: location.replace("/x8C6ybPO")
    B->>A: GET /x8C6ybPO
    Note over A: No file with that name:<br/>single-page-app fallback
    A-->>B: index.html
    Note over B: Valid code → connect WebSocket (4.2)
```

Note codes are made **in the browser**, so creating a note never calls the Worker. The Durable Object only comes into existence when the first WebSocket connects.

### 4.2 Joining a note

```mermaid
sequenceDiagram
    participant B as Browser
    participant W as Worker (lib.rs)
    participant R as NoteRoom "x8C6ybPO"
    participant S as SQLite (in the room)
    B->>W: GET /ws/x8C6ybPO (Upgrade: websocket)
    W->>W: Code valid? Upgrade header present?
    alt invalid code
        W-->>B: 404 Invalid note code
    else no upgrade header
        W-->>B: 426 Expected a WebSocket upgrade
    else ok
        W->>R: forward request (get_by_name)
        R->>R: accept_web_socket (hibernatable)<br/>attach a random client ID
        R->>S: load text (first use only)
        S-->>R: text, or nothing for a new note
        R-->>B: {"type":"text","text":"…"}
        R-->>B: {"type":"viewers","count":N} (to everyone)
        R-->>W: 101 Switching Protocols
    end
```

### 4.3 Editing and live sync

```mermaid
sequenceDiagram
    actor U as User A
    participant A as Browser A
    participant R as NoteRoom
    participant Bb as Browser B
    participant S as SQLite
    U->>A: types "hello"
    Note over A: Keystrokes batched:<br/>at most 1 send per 150 ms
    A->>R: "hello" (full text)
    alt text > 512 KiB
        R-->>A: {"type":"error","message":"Note is too large…"}
    else ok
        R-->>Bb: {"type":"text","text":"hello"}
        Note over R: Sender A is skipped.<br/>Mark dirty. Set alarm in 2 s<br/>(if none pending).
        Note over Bb: Replace text, keep cursor position
        R->>S: (2 s later, alarm) save text
    end
```

### 4.4 Leaving a note

```mermaid
sequenceDiagram
    participant A as Browser A
    participant R as NoteRoom
    participant Bb as Browser B
    participant S as Storage
    A->>R: WebSocket closes
    R-->>Bb: {"type":"viewers","count":1}
    alt A was the last viewer
        R->>S: save text (if changed)
        R->>S: put last_seen = now
        R->>S: set alarm = now + 7 days
    end
```

### 4.5 Reconnecting

```mermaid
flowchart TD
    A[WebSocket closed] --> B["Status: reconnecting…<br/>note becomes read-only"]
    B --> C["Wait retry × random 0.5–1.5<br/>(retry starts at 1 s)"]
    C --> D[Try to connect]
    D --> E{Connected?}
    E -- Yes --> F["retry = 1 s, status: live,<br/>receive current text"]
    E -- No --> G["retry = min(retry × 2, 30 s)"]
    G --> C
```

Exponential backoff with jitter stops thousands of tabs from reconnecting at the same moment after an outage, which would use up the daily free quota.

---

## 5. Note lifecycle: saving and 7-day cleanup

A Durable Object has **one alarm**. LivePad uses it for two jobs, the 2-second save and the 7-day cleanup, and the handler works out which job is due.

### 5.1 States

```mermaid
stateDiagram-v2
    [*] --> Empty: link opened
    Empty --> Active: first viewer joins
    Active --> Active: edits relayed, saved every ≤2 s
    Active --> Idle: last viewer leaves<br/>(save, last_seen = now, alarm in 7 days)
    Idle --> Active: someone opens the link
    Idle --> Deleted: alarm fires and<br/>7 days passed since last_seen
    Deleted --> Empty: same link opened again later
    Deleted --> [*]
```

### 5.2 Alarm handler

```mermaid
flowchart TD
    A([Alarm fires]) --> B[Save text if dirty]
    B --> C{Any WebSocket<br/>connected?}
    C -- Yes --> D(["Done: someone is here.<br/>Cleanup timer starts when they leave."])
    C -- No --> E{last_seen stored?}
    E -- No --> F["Store last_seen = now,<br/>set alarm in 7 days"]
    E -- Yes --> G{"now ≥ last_seen + 7 days?"}
    G -- Yes --> H["delete_all(): remove the note,<br/>last_seen and all storage"]
    G -- No --> I["Set alarm for the remaining time"]
```

### 5.3 Rules

| Event | Effect |
|---|---|
| Edit | Text relayed immediately. Save alarm set for 2 s (if none pending), which replaces any pending cleanup alarm. |
| Save alarm fires, viewers present | Text saved. No cleanup. |
| Last viewer leaves | Text saved immediately, `last_seen` recorded, alarm set for 7 days. |
| Note opened again within 7 days | Clock effectively restarts when they leave. |
| 7 days pass with no viewers | All storage deleted. |
| Open note left open for a long time | Never deleted while connected. |

The 7 days comes from `DEFAULT_NOTE_TTL` in `src/room.rs`, and can be overridden with the `NOTE_TTL_SECONDS` variable.

---

## 6. Code structure

```
livepad/
├── src/
│   ├── lib.rs          Worker entry point and routing (/ws/<code> → NoteRoom)
│   ├── room.rs         NoteRoom Durable Object: sockets, relay, viewers, save, cleanup
│   └── protocol.rs     ServerMsg, MAX_NOTE_BYTES, is_valid_code + unit tests
├── static/
│   ├── index.html      Notepad UI (HTML + CSS + JS, no build step)
│   ├── terms.html      Terms of Use
│   └── privacy.html    Privacy Policy
├── scripts/
│   └── smoke-test.mjs  Post-deploy check of pages and WebSocket sync
├── .github/
│   ├── workflows/ci.yml  CI/CD pipeline (check, build, deploy, smoke test)
│   ├── dependabot.yml  Weekly dependency update PRs
│   └── FUNDING.yml     GitHub Sponsor button
├── docs/
│   └── MANUAL.md       This manual
├── wrangler.toml       Cloudflare config: routes, assets, Durable Object binding, migrations
├── Cargo.toml          Rust package and dependencies
├── README.md           Users and self-hosters
├── CONTRIBUTING.md     Contributors
└── LICENSE             MIT
```

### Key types and functions

```mermaid
classDiagram
    class NoteRoom {
        state: State
        text: RefCell~Option~String~~
        dirty: Cell~bool~
        alarm_pending: Cell~bool~
        ttl: Duration
        new(state, env)
        fetch(req) Response
        websocket_message(ws, msg)
        websocket_close(ws, …)
        websocket_error(ws, err)
        alarm() Response
        text() String
        save()
        leave(ws)
        start_idle_timer()
        broadcast_viewers(leaving) usize
        broadcast(skip, msg)
    }
    class ServerMsg {
        <<enum>>
        Text(text)
        Viewers(count)
        Error(message)
        to_json() String
    }
    class protocol {
        MAX_NOTE_BYTES = 512 KiB
        is_valid_code(code) bool
    }
    NoteRoom ..> ServerMsg : sends
    NoteRoom ..> protocol : uses
```

| Constant | File | Value | Purpose |
|---|---|---|---|
| `MAX_NOTE_BYTES` | `protocol.rs` | 512 KiB | Largest accepted note |
| `SAVE_DELAY` | `room.rs` | 2 s | Delay between an edit and its save |
| `DEFAULT_NOTE_TTL` | `room.rs` | 7 days | Idle time before cleanup |
| `CODE_LEN` | `index.html` | 8 | Length of generated note codes |
| `SEND_INTERVAL_MS` | `index.html` | 150 ms | Keystroke batching interval |
| `MAX_RETRY_MS` | `index.html` | 30 s | Longest reconnect wait |

---

## 7. WebSocket protocol

**Endpoint:** `wss://livepad.dev/ws/<code>`. The code is 1–32 ASCII letters or digits.

**Browser → server:** a text frame holding the note's **entire** new text. Binary frames are ignored.

**Server → browser:** JSON text frames:

| Message | Sent when |
|---|---|
| `{"type":"text","text":"…"}` | On connect (the current text), and when another client edits |
| `{"type":"viewers","count":2}` | Someone joins or leaves (sent to everyone, including the joiner) |
| `{"type":"error","message":"…"}` | The client's last message was rejected (for example, too large) |

A client never receives its own edits back. Each socket carries a random 32-bit client ID (stored with `serialize_attachment`, so it survives hibernation), which the room uses to skip the sender.

**HTTP responses from `/ws/*`:**

| Status | When |
|---|---|
| 101 | Upgrade accepted |
| 404 | Missing or invalid code |
| 426 | Not a WebSocket upgrade request |

---

## 8. Data model and storage

Each NoteRoom has its own private SQLite database. Nothing is shared between notes.

```mermaid
erDiagram
    NOTE {
        INTEGER id PK "always 1"
        TEXT text "full note text, ≤512 KiB"
    }
    KV_STORAGE {
        TEXT key "last_seen"
        INTEGER value "Unix ms when the last viewer left"
    }
    ALARM {
        TIMESTAMP scheduled "save in 2 s, or cleanup in 7 days"
    }
```

| Item | Storage | Created | Removed |
|---|---|---|---|
| `note` table, one row | Durable Object SQLite | First save | `delete_all` after 7 idle days |
| `last_seen` | Durable Object key-value API (stored in the same SQLite database) | Last viewer leaves | `delete_all` |
| Alarm | Durable Object alarm | Edit, or last viewer leaves | Fires, or is replaced |

A note that was opened but never written has no `note` table at all. After cleanup, the room has no storage.

---

## 9. Cloudflare services used

| Service | Used for | Configured in |
|---|---|---|
| **Workers** | Running the Rust/WebAssembly code for `/ws/*` | `wrangler.toml` (`main`, `[build]`) |
| **Workers Static Assets** | Serving the three HTML pages, with single-page-app fallback | `[assets]` |
| **Durable Objects** (SQLite backend) | One stateful instance per note | `[[durable_objects.bindings]]`, `[[migrations]]` |
| ├ WebSocket Hibernation API | Holding connections without paying for idle time | `room.rs` (`accept_web_socket`) |
| ├ SQLite storage API | Note text | `room.rs` (`storage().sql()`) |
| ├ Key-value storage API | `last_seen` | `room.rs` (`storage().put/get`) |
| └ Alarms | 2-second saves and 7-day cleanup | `room.rs` (`set_alarm`, `alarm`) |
| **Workers Custom Domains** | `livepad.dev`, `www.livepad.dev` | `routes` in `wrangler.toml` |
| **DNS** | The `livepad.dev` zone (registrar: Namecheap; nameservers: Cloudflare) | Cloudflare dashboard |
| **SSL/TLS** (Universal SSL) | Automatic HTTPS certificates | Automatic |

**Turned off on purpose:** the `*.workers.dev` URL and preview URLs (`workers_dev = false`, `preview_urls = false`), so the site is only reachable on its own domain.

**Not used:** KV, D1, R2, Pages, Queues, Cron Triggers.

**Outside Cloudflare:** [GitHub Actions](https://github.com/JK-0/livepad/actions) builds, tests and deploys every push to `main` (see [CI/CD](#cicd-with-github-actions)). [GitHub Sponsors](https://github.com/sponsors/JK-0) for optional donations, linked from the footer and from `.github/FUNDING.yml` (the repository's Sponsor button). LivePad has no payment code of its own.

---

## 10. Resources and free-plan limits

LivePad runs on Cloudflare's **free Workers plan**. Going over a limit makes requests fail until the daily reset at 00:00 UTC; **free accounts are never billed**.

### 10.1 Free-plan quotas (per day unless noted)

| Resource | Free quota | How LivePad uses it |
|---|---|---|
| Worker requests | 100,000 | One per WebSocket connection. Page loads are static assets and don't count. |
| Worker CPU time | 10 ms per request | Validation and forwarding only, well under 1 ms. |
| Durable Object requests | 100,000 | One per connection, plus incoming WebSocket messages (Cloudflare bills these at 20 messages = 1 request; whether that applies to the free quota isn't documented, so plan for 1:1). |
| Durable Object duration | 13,000 GB-s | Near zero thanks to hibernation; only active work counts. |
| SQLite rows written | 100,000 | Saves, `last_seen`, alarms (each `set_alarm` = 1 row), and cleanup deletes. **The tightest limit.** |
| SQLite rows read | 5,000,000 | Loading a note: about 2 rows. |
| SQLite storage | 5 GB total | Note text. Expired notes are deleted. |
| Outgoing WebSocket messages | Unlimited, free | Relaying edits and viewer counts to everyone. |
| Static asset requests | Unlimited, free | All page loads. |

Quotas are from Cloudflare's pricing pages as of December 2026; check the [Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/) page for current numbers.

### 10.2 Cost of each action

| Action | Worker requests | DO requests | Rows written | Rows read |
|---|---|---|---|---|
| Load any page | 0 | 0 | 0 | 0 |
| Open a note | 1 | 1 | 0 | ~2 |
| A burst of typing (one 150 ms batch) | 0 | 1 (or 1/20) | 0 | 0 |
| Save after edits (per 2 s window) | 0 | 0 | ~2 (row + alarm) | 0 |
| Last viewer leaves | 0 | 0 | ~3 (save + last_seen + alarm) | 0 |
| Cleanup after 7 days | 0 | 0 | ~2–3 (deletes) | ~1 |

**Worked example:** one person typing non-stop for an hour sends at most 24,000 messages (one per 150 ms) and causes at most about 3,600 row writes (2 per 2 s). Normal typing has pauses, so real use is far lower. A portfolio demo with dozens of visitors a day uses a small fraction of every quota.

### 10.3 Design choices that protect the quota

| Choice | Protects |
|---|---|
| Pages served as static assets | Worker requests |
| Keystrokes batched every 150 ms | DO requests |
| Saves batched behind a 2 s alarm | Rows written |
| WebSocket Hibernation | Duration |
| Reconnect backoff with jitter | Requests during outages |
| 7-day cleanup | Storage |
| 512 KiB note limit | Storage and bandwidth |

---

## 11. Cloud architecture and cost

> **LivePad runs for $0 a month.** The only recurring cost is the yearly `livepad.dev` domain registration. Everything else is on free plans with hard limits, so there's no way to get a surprise bill.

### 11.1 Cloud architecture

```mermaid
flowchart TB
    subgraph USERS["Users worldwide"]
        U1["Browser<br/>(India)"]
        U2["Browser<br/>(Europe)"]
        U3["Browser<br/>(US)"]
    end

    subgraph REG["Domain"]
        NC["Namecheap<br/>registrar: livepad.dev"]
    end

    subgraph CF["Cloudflare: free plan, 300+ cities"]
        direction TB
        DNS["DNS<br/>nameservers for livepad.dev"]
        TLS["Universal SSL<br/>automatic HTTPS certificate"]
        subgraph EDGE["Nearest Cloudflare data center"]
            AS["Workers Static Assets<br/>index.html, terms.html, privacy.html<br/>free, unmetered"]
            WK["Worker (Rust → WebAssembly)<br/>/ws/&lt;code&gt; only"]
        end
        subgraph DOS["Durable Objects (SQLite backend)"]
            DO1["NoteRoom 'abc123'<br/>WebSockets (hibernating)<br/>SQLite: the note<br/>Alarm: save / 7-day cleanup"]
            DO2["NoteRoom 'x8C6yb…'"]
        end
    end

    subgraph GH["GitHub: free for public repos"]
        REPO["JK-0/livepad<br/>source code"]
        ACT["GitHub Actions<br/>check → build → deploy → smoke test"]
        DEP["Dependabot<br/>weekly updates"]
        SP["GitHub Sponsors"]
    end

    NC -- "nameservers" --> DNS
    U1 & U2 & U3 -- "HTTPS / WSS" --> DNS --> TLS --> EDGE
    AS -. "page loads never run code" .- WK
    WK -- "get_by_name(code)" --> DO1 & DO2
    REPO --> ACT -- "wrangler deploy<br/>(scoped API token)" --> CF
    DEP --> REPO
```

Every request is served from the Cloudflare data center closest to the visitor. Each note's Durable Object is created near the first person who opens it, and everyone else editing that note connects to it over Cloudflare's network.

### 11.2 What it costs each month

| Item | Provider | Plan | Monthly cost |
|---|---|---|---|
| Compute (Worker) | Cloudflare | Workers Free: 100,000 requests a day | **$0** |
| Stateful rooms and storage | Cloudflare | Durable Objects on the Free plan (SQLite): 100,000 requests a day, 5 GB storage | **$0** |
| Web pages | Cloudflare | Workers Static Assets: free and unmetered | **$0** |
| DNS and HTTPS certificate | Cloudflare | Free plan, Universal SSL | **$0** |
| Bandwidth (egress) | Cloudflare | No data-transfer charges | **$0** |
| Source code, CI/CD, dependency updates | GitHub | Public repo: Actions and Dependabot are free | **$0** |
| Donations | GitHub Sponsors | No platform fee for personal accounts | **$0** |
| Domain `livepad.dev` | Namecheap | Yearly registration | The only cost |
| **Total** | | | **$0 a month + domain** |

### 11.3 Why this design is cost-effective

| Design choice | What it saves |
|---|---|
| **Serverless, no machines** | No VM, container or database server to rent, patch, monitor or keep running around the clock |
| **Scale to zero** with WebSocket Hibernation | An idle note uses no compute, even with browsers still connected. You only pay (on paid plans) while code actually runs. |
| **Pages are static assets** | Page loads never run the Worker, so they're free and don't count toward any quota |
| **Storage built into the compute** | Each Durable Object has its own SQLite, so there's no separate database service to pay for or connect to |
| **Edge network included** | Global delivery, DNS and HTTPS come with Cloudflare. No CDN, load balancer or certificate costs. |
| **No egress fees** | Cloudflare doesn't charge for data transfer, which is often the largest hidden cloud cost |
| **Quota-aware code** | Keystrokes batched (150 ms), saves batched (2 s alarm), reconnect backoff with jitter. Each saves 10–100× the requests a naive version would use. |
| **Automatic cleanup** | Notes unused for 7 days are deleted, so storage never grows without limit |
| **Hard limits on the free plan** | Going over a limit makes requests fail until the daily reset. **You can't be billed.** |
| **Free CI/CD** | A public repo gets unlimited standard GitHub Actions minutes |

### 11.4 Compared with other ways to host it

Rough monthly cost for a small app like this, at hobby traffic:

| Architecture | Monthly cost | Trade-offs |
|---|---|---|
| **Cloudflare Workers + Durable Objects (this)** | **$0** | Global, no servers, built-in storage, hard free limits |
| Always-on VPS (smallest paid plans) | About $4–6 | One region; you manage the OS, TLS, updates, backups and uptime |
| Free-tier VM (e.g. GCP e2-micro) | $0 | One small VM in one US region; you manage everything; one machine is a single point of failure |
| AWS Lambda + API Gateway WebSockets + DynamoDB | Low, but metered per message and connection-minute | Stateless functions need a database for rooms; more moving parts; the free tier for new accounts is limited |
| Managed container platforms | Often $5+, or sleep when idle on free plans | Sleeping instances drop WebSocket connections; persistent storage usually costs extra |

### 11.5 How much traffic the free plan handles

The tightest daily limits are **Durable Object requests (100,000)** and **SQLite rows written (100,000)**. Rough capacity per day, counting each incoming WebSocket message as one request (the conservative case):

| Usage pattern | Requests per visit | Free capacity per day |
|---|---|---|
| Open a note, read, a few edits (≈ 10 batched messages) | ≈ 12 | **≈ 8,000 visits** |
| 5 minutes of steady typing (≈ 300 batched messages) | ≈ 300 | **≈ 300 sessions** |
| Saves while typing (2 rows per 2-second window) | ≈ 300 rows per 5 min | ≈ 300 sessions (rows written) |

If Cloudflare applies its 20:1 billing ratio for incoming WebSocket messages to the free quota, as it does for paid billing, typing capacity is up to **20× higher**. Page loads are unlimited in every case. For a portfolio project and everyday use, that's plenty.

### 11.6 If it outgrows the free plan

The **Workers Paid plan** has a **$5 monthly minimum**, which includes:

| Included per month | Amount | Beyond that |
|---|---|---|
| Worker requests | 10 million | $0.30 per million |
| Durable Object requests | 1 million | $0.15 per million |
| SQLite rows written | 50 million | $1.00 per million |
| SQLite rows read | 25 billion | $0.001 per million |
| SQLite storage | 5 GB-month | $0.20 per GB-month |
| Egress | No charge | No charge |

**Example:** at 3 million Durable Object requests a month, about the free plan's daily limit used every day, the bill would be $5 + 2 million × $0.15 per million ≈ **$5.30 a month**. Moving to the paid plan needs no code changes.

*Prices are from Cloudflare's and GitHub's pricing pages as of December 2026; check them for current numbers.*

---

## 12. Tech stack and versions

### 12.1 Languages and runtime

| Layer | Technology | Version |
|---|---|---|
| Server language | Rust (edition 2024) | Built with **1.101.0**; minimum **1.94** |
| Compile target | WebAssembly | `wasm32-unknown-unknown` |
| Runtime | Cloudflare Workers (V8 isolates, `workerd`) | Compatibility date **2026-12-01** |
| Frontend | HTML, CSS, plain JavaScript | No framework, no build step |
| Storage | SQLite inside Durable Objects | Managed by Cloudflare |

### 12.2 Rust crates (from `Cargo.lock`)

| Crate | Version | Role |
|---|---|---|
| `worker` | 0.10.0 | Cloudflare Workers SDK for Rust (`#[event]`, `#[durable_object]`, storage, WebSockets) |
| `worker-macros` | 0.10.0 | The `#[event(fetch)]` and `#[durable_object]` macros |
| `worker-sys` | 0.10.0 | Low-level bindings to the Workers runtime |
| `wasm-bindgen` | 0.2.131 | Rust ↔ JavaScript interop |
| `wasm-bindgen-futures` | 0.4.81 | Rust `async` ↔ JavaScript promises |
| `js-sys` | 0.3.108 | JavaScript built-ins (`Math.random`) |
| `web-sys` | 0.3.108 | Web APIs |
| `serde` | 1.0.230 | Serialization (with `derive`) |
| `serde_json` | 1.0.157 | JSON for protocol messages |
| `serde-wasm-bindgen` | 0.6.5 | Serde ↔ JavaScript values (socket attachments, SQL rows) |

### 12.3 Build and deploy tools

| Tool | Version | Role |
|---|---|---|
| Cargo | 1.101.0 | Rust build tool |
| `worker-build` | 0.10.0 | Builds the Rust crate into a Worker (runs cargo, `wasm-bindgen` and `wasm-opt`) |
| `wasm-opt` (Binaryen) | Downloaded automatically by `worker-build` | Shrinks and optimizes the `.wasm` file |
| Wrangler | 4.172.1 | Cloudflare CLI: local dev, deploy, logs, rollback |
| Node.js | 22.14.0 (20+ required) | Runs Wrangler through `npx` |
| Git / GitHub | — | Source control and hosting |
| GitHub Actions | `ubuntu-latest` runners | CI/CD: checks, build, deploy, smoke test |
| `actions/checkout`, `actions/setup-node` | v4 | Check out code, install Node |
| `dtolnay/rust-toolchain` | stable | Install Rust, the wasm32 target, rustfmt and clippy |
| `Swatinem/rust-cache` | v2 | Cache the Rust build and `worker-build` |
| Dependabot | — | Weekly dependency update PRs |

### 12.4 Release build settings (`Cargo.toml`)

| Setting | Value | Why |
|---|---|---|
| `crate-type` | `cdylib` | Produce a WebAssembly library for the Worker |
| `opt-level` | `"s"` | Optimize for size |
| `lto` | `true` | Link-time optimization across crates |
| `codegen-units` | `1` | Better optimization, smaller output |

Output: about **255 KB** of WebAssembly, **302 KB** total upload (**81 KB** gzipped).

---

## 13. Build and deployment pipeline

Every deploy, whether GitHub Actions runs it (the normal way, see [CI/CD](#cicd-with-github-actions)) or you run it by hand, goes through these steps:

```mermaid
flowchart TD
    A([npx wrangler deploy]) --> B[Read wrangler.toml]
    B --> C["[build] worker-build --release"]
    subgraph BUILD["Local build"]
        C --> D["cargo build --release<br/>--target wasm32-unknown-unknown"]
        D --> E["wasm-bindgen: generate JS glue<br/>(index.js, index_bg.js)"]
        E --> F["wasm-opt: optimize index_bg.wasm"]
    end
    F --> G[Hash static/ files, upload only changed ones]
    G --> H[Upload Worker: JS glue + .wasm]
    subgraph CFD["On Cloudflare"]
        H --> I[Create new version with ID]
        I --> J["Apply migrations once<br/>(v1: NoteRoom with SQLite)"]
        J --> K[Bind NOTES → NoteRoom]
        K --> L["Attach custom domains<br/>livepad.dev, www.livepad.dev"]
        L --> M[workers.dev and previews: off]
    end
    M --> N([Live worldwide in seconds])
```

### CI/CD with GitHub Actions

Deploys normally happen automatically from GitHub, defined in `.github/workflows/ci.yml`:

```mermaid
flowchart TD
    A([Push or pull request]) --> B[Job: Check and build]
    subgraph CHECK["Check and build: every push and PR"]
        B --> C[cargo fmt --check]
        C --> D["cargo clippy --target wasm32<br/>warnings are errors"]
        D --> E[cargo test]
        E --> F["wrangler deploy --dry-run<br/>full Worker build, no credentials"]
    end
    F --> G{Push to main?}
    G -- "No: pull request" --> H([Done: checks reported on the PR])
    G -- Yes --> I[Job: Deploy to Cloudflare]
    subgraph DEPLOY["Deploy: main only, environment 'production'"]
        I --> J["wrangler deploy<br/>CLOUDFLARE_API_TOKEN + ACCOUNT_ID secrets"]
        J --> K["Smoke test livepad.dev<br/>pages + two-client WebSocket sync"]
    end
    K --> L([Live])
```

| Piece | Details |
|---|---|
| Triggers | Push to `main`, any pull request, or manual run ("Run workflow") |
| Deploy credentials | GitHub secrets `CLOUDFLARE_API_TOKEN` (scoped: Workers Scripts Edit, Account Settings Read; Workers Routes Edit, DNS Edit and Zone Read on `livepad.dev` only) and `CLOUDFLARE_ACCOUNT_ID` |
| Safety | Pull requests never receive secrets. Deploys never run in parallel and are never cancelled halfway. |
| Pinned versions | worker-build 0.10.0, Wrangler 4.172.1, Node 22, stable Rust |
| Skipped for docs | Pushes and PRs that only change Markdown, `docs/`, `LICENSE`, `FUNDING.yml` or `dependabot.yml` don't run the pipeline, so docs edits don't redeploy |
| Caching | `Swatinem/rust-cache` caches the Rust build and the installed `worker-build` |
| Smoke test | `scripts/smoke-test.mjs`: checks `/`, `/<code>`, `/terms`, `/privacy`, the 426 and 404 responses, and that two WebSocket clients sync |
| Dependency updates | Dependabot opens weekly grouped PRs for Rust crates and GitHub Actions |
| Where to watch | https://github.com/JK-0/livepad/actions, and the CI/CD badge in the README |

**Releasing a change:**

1. Work on a branch and open a pull request. The checks run and report on the PR.
2. Merge to `main`. The pipeline deploys and smoke-tests livepad.dev, usually within about 6 minutes.
3. If the smoke test fails, the workflow run turns red. Roll back with `npx wrangler rollback` (see [Operations](#15-operations)), then fix forward.

**Rotating the deploy token:** create a new token with the same permissions, update the `CLOUDFLARE_API_TOKEN` secret under the repo's **Settings → Secrets and variables → Actions**, then delete the old token in Cloudflare.

### Why the dashboard shows JavaScript

Cloudflare's runtime always starts from a JavaScript module. `wasm-bindgen` generates a thin JS layer that receives each event (request, WebSocket message, alarm), converts the data, and calls your compiled Rust in `index_bg.wasm`. All the logic is in the `.wasm` file; the JS is regenerated on every build and is never edited by hand.

```
Cloudflare event ──▶ JS glue (generated) ──▶ index_bg.wasm (your Rust)
```

### Local development

```mermaid
flowchart LR
    A[Edit src/*.rs or static/*] --> B["npx wrangler dev<br/>(auto-rebuilds on save)"]
    B --> C["Local workerd + Durable Objects<br/>http://localhost:8787"]
    C --> D[".wrangler/state/<br/>local SQLite data"]
```

---

## 14. Configuration reference

### `wrangler.toml`

| Key | Value | Meaning |
|---|---|---|
| `name` | `livepad` | Worker name |
| `main` | `build/worker/shim.mjs` | Entry module produced by `worker-build` |
| `compatibility_date` | `2026-12-01` | Runtime behavior version |
| `routes` | `livepad.dev`, `www.livepad.dev` (`custom_domain = true`) | Where the site is served |
| `workers_dev` | `false` | No `*.workers.dev` URL |
| `preview_urls` | `false` | No per-version preview URLs |
| `[build] command` | `worker-build --release` | How to build |
| `[assets] directory` | `./static` | Static files |
| `[assets] not_found_handling` | `single-page-application` | Unknown paths get `index.html` |
| `[assets] run_worker_first` | `["/ws/*"]` | Only WebSocket paths run the Worker |
| `[[durable_objects.bindings]]` | `NOTES` → `NoteRoom` | Name used in Rust |
| `[[migrations]]` | `v1`: `new_sqlite_classes = ["NoteRoom"]` | SQLite backend (required on free plan) |

### Variables

| Variable | Default | Purpose |
|---|---|---|
| `NOTE_TTL_SECONDS` | 604800 (7 days) | Idle time before a note is deleted. Example: `npx wrangler dev --var NOTE_TTL_SECONDS:10` |

### Deploy credentials (environment, never committed)

| Variable | Purpose |
|---|---|
| `CLOUDFLARE_API_TOKEN` | Scoped API token: Workers Scripts Edit + Account Settings Read (account); Workers Routes Edit + DNS Edit + Zone Read (`livepad.dev`). Stored as a GitHub Actions secret for CI/CD. |
| `CLOUDFLARE_ACCOUNT_ID` | Account to deploy to. Also a GitHub Actions secret. |

`secrets.txt`, `.env`, `.dev.vars`, `/build`, `.wrangler/` and `*.db` are in `.gitignore`.

---

## 15. Operations

| Task | Command or place |
|---|---|
| Run locally | `npx wrangler dev` → http://localhost:8787 |
| Deploy | Merge or push to `main` (GitHub Actions), or `npx wrangler deploy` by hand |
| Pipeline runs | https://github.com/JK-0/livepad/actions |
| Smoke test | `node scripts/smoke-test.mjs https://livepad.dev` |
| Live logs | `npx wrangler tail` |
| List versions | `npx wrangler deployments list` |
| Roll back | `npx wrangler rollback` |
| Usage against free limits | Cloudflare dashboard → Workers & Pages → `livepad` → Metrics |
| Unit tests | `cargo test` |
| Lint | `cargo clippy --target wasm32-unknown-unknown -- -D warnings` |
| Format | `cargo fmt` |

### Health checks after a deploy

The pipeline's smoke test checks most of these automatically after every deploy. Run it by hand with `node scripts/smoke-test.mjs https://livepad.dev`.

| Check | Expected |
|---|---|
| `https://livepad.dev/` | 200, notepad page |
| `https://livepad.dev/terms`, `/privacy` | 200, legal pages |
| `https://livepad.dev/ws/abc123` without upgrade | 426 |
| `https://livepad.j-kotadiya-96.workers.dev/` | 404 (turned off) |
| Two tabs on the same note | Edits sync; viewer count is 2 |

### Troubleshooting

| Symptom | Likely cause | Fix |
|---|---|---|
| "reconnecting…" everywhere | Daily free quota used up, or an outage | Wait for 00:00 UTC reset; check Metrics |
| Error 1027 | Worker daily request limit reached | Same as above |
| Error 1102 | CPU limit exceeded | Check recent code changes |
| Note empty unexpectedly | Unused for 7+ days and cleaned up, or someone cleared it | Expected behavior |
| Deploy fails: "externally managed DNS records" | Old A/CNAME records on the domain | Delete them in Cloudflare DNS |
| Pipeline fails at Format or Lint | Code not formatted, or a clippy warning | Run `cargo fmt` and `cargo clippy --target wasm32-unknown-unknown -- -D warnings` locally, fix, push |
| Pipeline fails at Deploy with an authentication error | `CLOUDFLARE_API_TOKEN` secret expired, revoked or missing a permission | Create a new scoped token and update the secret (see [CI/CD](#cicd-with-github-actions)) |
| Pipeline fails at Smoke test | The new version is broken, or a daily limit was reached | Check the step's log; if the site is broken, `npx wrangler rollback`, then fix |
| Docs change didn't trigger the pipeline | Expected: docs-only changes are skipped | Use **Run workflow** on the Actions tab to force a run |

---

## 16. Security and privacy

| Topic | How LivePad handles it |
|---|---|
| Access control | **None by design.** The link is the key: anyone with it can read and edit. |
| Link guessing | Codes are 8 characters from 62 symbols, created with `crypto.getRandomValues`: about 2 × 10¹⁴ combinations. |
| Input validation | Codes checked on the server (`is_valid_code`) and in the browser; notes capped at 512 KiB. |
| Rendering | Note text is set as `textarea.value`, never as HTML, so it can't inject scripts. |
| Personal data | No accounts, cookies, analytics or tracking. LivePad's code stores no IP addresses. |
| Hosting data | Cloudflare processes IPs and request metadata under its own privacy policy. |
| Retention | Notes are deleted after 7 days without use. |
| Transport | HTTPS and WSS only; `.dev` domains are HSTS-preloaded in browsers. |
| Secrets | Deploy credentials live outside the repo and are git-ignored. CI/CD uses a scoped Cloudflare token stored as an encrypted GitHub secret. It can only deploy Workers and manage `livepad.dev`, and pull requests never receive it. |
| Abuse | Free-plan limits cap the impact; the Terms allow removing abusive content. |

---

## 17. Limitations and roadmap

### Known limitations

| Limitation | Impact |
|---|---|
| Last write wins | If two people type at the same instant, one edit can overwrite the other. |
| No access control | Anyone with the link can edit or erase. |
| Free-plan daily caps | Heavy use can make the site unavailable until the daily reset. |
| Edits in the last ~2 s | If a room is unloaded before its save alarm, the very latest edit could be lost (rare). |
| Notes created before v0.3 cleanup | Start their 7-day clock only after their next visit. |

### Roadmap

- [x] **v1:** live sync across devices
- [x] **v2:** SQLite persistence, viewer count, size limit
- [x] **v3:** Cloudflare Workers + Durable Objects; custom domain; legal pages; 7-day cleanup
- [ ] **v4:** conflict-free simultaneous editing with a CRDT (such as `yrs`)
- [ ] Optional: read-only share links, note passwords, Markdown preview

---

## 18. Version history

| Version | Git | Highlights |
|---|---|---|
| 0.1.0 | `5beab0f` | Axum + Tokio server; live sync over WebSockets; notes in memory |
| 0.2.0 | tag `v0.2.0` | SQLite persistence, viewer count, 512 KiB limit, graceful shutdown, modules and tests |
| 0.3.0 | `main` | Rewritten for Cloudflare Workers + Durable Objects; livepad.dev; Terms and Privacy; 7-day cleanup; workers.dev disabled; GitHub Sponsors; CI/CD with GitHub Actions and a post-deploy smoke test |

---

## 19. Glossary

| Term | Meaning |
|---|---|
| **Alarm** | A timer a Durable Object sets for itself; runs `alarm()` when it fires. One per object. |
| **Binding** | A name in `wrangler.toml` (like `NOTES`) that gives code access to a Cloudflare resource. |
| **Compatibility date** | Pins the Workers runtime behavior to a date, so updates don't change your app unexpectedly. |
| **CRDT** | Conflict-free Replicated Data Type: a way to merge simultaneous edits without losing any. |
| **Durable Object** | A single, globally unique instance with its own storage. Every request for the same name reaches the same instance. |
| **Hibernation** | A Durable Object leaving memory while its WebSockets stay open; it wakes when a message arrives. |
| **Migration** | A one-time change to Durable Object classes, declared in `wrangler.toml`. |
| **Note code** | The 1–32 letters or digits after the slash in a note's URL. |
| **Static assets** | Files served directly by Cloudflare without running the Worker. |
| **TTL** | Time to live: how long an idle note is kept (7 days). |
| **WebAssembly (WASM)** | A compact binary format that browsers and Workers run at near-native speed. Rust compiles to it. |
| **Worker** | Code that runs on Cloudflare's network in response to requests. |
| **Wrangler** | Cloudflare's command-line tool for Workers. |
| **CI/CD** | Continuous integration and deployment: every change is checked automatically, and changes merged to `main` are deployed automatically. |
| **Smoke test** | A quick check after a deploy that the main features still work. |
