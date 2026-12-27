# LivePad

[![CI/CD](https://github.com/JK-0/livepad/actions/workflows/ci.yml/badge.svg)](https://github.com/JK-0/livepad/actions/workflows/ci.yml)
[![Live: livepad.dev](https://img.shields.io/badge/live-livepad.dev-2a9d4b)](https://livepad.dev)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-WebAssembly-orange?logo=rust)](https://www.rust-lang.org)
[![Cloudflare Workers](https://img.shields.io/badge/Cloudflare-Workers%20%2B%20Durable%20Objects-f38020?logo=cloudflare&logoColor=white)](https://developers.cloudflare.com/durable-objects/)
[![Sponsor](https://img.shields.io/badge/%E2%99%A5-Sponsor-db61a2?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/JK-0)

**A real-time shared notepad.** Open a link, start typing, and everyone who has the same link sees your text appear live, on any device, anywhere.

No accounts, no installs, no setup: just share the URL.

**Try it: [livepad.dev](https://livepad.dev)** · **[Product manual](docs/MANUAL.md)**: architecture, flows, services, limits and tech stack · **[☁️ $0/month cloud architecture](#cloud-cost)**

## Using LivePad

1. Open the site's home page. You're taken to a brand-new note with its own address, such as `https://livepad.dev/x8C6ybPO`.
2. Type anything.
3. Click **Copy link** and send it to someone, or open it on your phone. Everyone with the link sees changes as they happen.

Other things to know:

- **Notes are saved automatically.** Close the tab, come back later with the same link, and your text is still there.
- **Unused notes expire.** A note that nobody opens for **7 days** is deleted for good. Opening it resets the 7 days.
- **The header shows who's there.** "live" means you're connected, and "2 viewers" means two tabs have the note open.
- **If your connection drops,** the note shows "reconnecting…" and resumes on its own.
- **To start fresh,** click **New note**.

> **Privacy:** anyone who has a note's link can read and edit it. There are no passwords. Don't store passwords, keys, or other secrets in LivePad.

### Limits

- A note can hold up to 512 KiB of text, which is roughly 500,000 characters.
- Notes are deleted after 7 days without anyone opening them.
- If two people type at exactly the same moment, the most recent change wins. This is rarely noticeable in normal use. See the [roadmap](#roadmap).

## How it works

LivePad runs entirely on [Cloudflare Workers](https://developers.cloudflare.com/workers/), written in Rust and compiled to WebAssembly:

```
                         Cloudflare's global network
Browser A ─┐    ┌───────────────────────────────────────────────┐
           │    │  Static assets: index.html (any path)         │
Browser B ─┼───▶│  Worker: /ws/<code>  ──▶  NoteRoom "<code>"   │
           │    │                           (Durable Object)    │
Browser C ─┘    │                           ├─ WebSockets       │
                │                           └─ SQLite: the note │
                └───────────────────────────────────────────────┘
```

- Each note is a **Durable Object**: a single instance, somewhere in the world, that every viewer of that note connects to. It relays edits between them and stores the text in its own SQLite database.
- Edits reach other viewers immediately, and are saved within 2 seconds, or right away when the last viewer leaves.
- Idle notes **hibernate**, so they use no resources until someone opens them again.

<a id="cloud-cost"></a>

## ☁️ Cloud architecture and cost: $0 a month

> **LivePad runs entirely on free plans.** The only recurring cost is the yearly domain. Free plans have hard limits, so there's no surprise bill.

```mermaid
flowchart LR
    U["Users<br/>worldwide"] -- "HTTPS / WSS" --> CF
    subgraph CF["Cloudflare edge (free plan)"]
        direction TB
        D["DNS + automatic HTTPS"] --> A["Static pages<br/>(free, unmetered)"]
        D --> W["Worker<br/>Rust → WebAssembly"]
        W --> O["Durable Object per note<br/>WebSockets + SQLite + alarms"]
    end
    G["GitHub<br/>repo + Actions CI/CD<br/>(free for public repos)"] -- "deploy" --> CF
```

| Item | Monthly cost |
|---|---|
| Cloudflare Workers, Durable Objects, static assets, DNS, HTTPS, bandwidth | **$0** |
| GitHub repo, Actions CI/CD, Dependabot | **$0** |
| **Total** | **$0 + yearly domain** |

**Why it's this cheap:**
- **Nothing to rent:** no servers, containers or database servers.
- **Scales to zero:** WebSocket hibernation means idle notes use no compute.
- **Free page loads:** pages are static assets, so they never run code.
- **No egress fees:** Cloudflare doesn't charge for bandwidth.
- **Code that respects the quotas:** keystrokes and saves are batched, reconnects back off, and unused notes are deleted after 7 days.

If it ever outgrows the free plan, the paid plan starts at $5 a month with no code changes. See the full breakdown, capacity estimates and a comparison with VPS, AWS Lambda and container hosting in **[the manual: Cloud architecture and cost](docs/MANUAL.md#11-cloud-architecture-and-cost)**.

## Running it yourself

LivePad fits within Cloudflare's **free Workers plan**. Over a free limit, requests fail until the daily reset; you're never billed.

### Requirements

- [Rust](https://www.rust-lang.org/tools/install) 1.94 or newer, with the WebAssembly target: `rustup target add wasm32-unknown-unknown`
- [`worker-build`](https://crates.io/crates/worker-build): `cargo install worker-build`
- [Node.js](https://nodejs.org) 20 or newer, which runs Cloudflare's `wrangler` CLI through `npx`

### Run locally

```bash
git clone https://github.com/JK-0/livepad.git
cd livepad
npx wrangler dev
```

Open http://localhost:8787 in two browser windows. This runs Cloudflare's local simulator, so no account is needed. Local notes are stored in `.wrangler/state/`.

### Deploy to Cloudflare

1. Create a free Cloudflare account, and add your domain to it.
2. In `wrangler.toml`, replace `livepad.dev` and `www.livepad.dev` under `routes` with your own domain names.
3. Run `npx wrangler login`, or set `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID`. The token needs the **Edit Cloudflare Workers** template permissions.
4. Run `npx wrangler deploy`.

Your notepad is now live on your domain. The config turns off the `*.workers.dev` URL and preview URLs, so the site is only reachable there.

**Automatic deploys:** the repository's GitHub Actions pipeline (`.github/workflows/ci.yml`) deploys every push to `main` once the checks pass. For your own fork, add `CLOUDFLARE_API_TOKEN` and `CLOUDFLARE_ACCOUNT_ID` as repository secrets.

**No custom domain?** Remove the `routes` block, and set `workers_dev = true` in `wrangler.toml`. Your notepad is then served at `https://livepad.<your-subdomain>.workers.dev`.

## Contributing

Contributions are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) covers the code layout, the WebSocket protocol, and how to test changes.

## Roadmap

- [x] **v1:** live sync across devices
- [x] **v2:** notes saved to SQLite, live viewer count, size limit
- [x] **v3:** moved to Cloudflare Workers + Durable Objects: global, serverless, and free to host
- [ ] **v4:** conflict-free simultaneous editing with a CRDT (such as [`yrs`](https://github.com/y-crdt/y-crdt))

v1 and v2 were a standalone Axum + Tokio server. That version is kept in the [`v0.2.0` tag](https://github.com/JK-0/livepad/tree/v0.2.0).

## Support the project

LivePad is free and open source. If it's useful to you, you can support its development through [GitHub Sponsors](https://github.com/sponsors/JK-0). Sponsorship is optional, and LivePad stays free for everyone.

## Maintainer

LivePad is created and maintained by **Jignesh Kotadiya** ([@JK-0](https://github.com/JK-0)).

## License

The code is released under the [MIT License](LICENSE). Use of the hosted service at livepad.dev is covered by its [Terms of Use](https://livepad.dev/terms) and [Privacy Policy](https://livepad.dev/privacy).
