//! LivePad: a real-time shared notepad on Cloudflare Workers.
//!
//! Everyone who opens the same `/<code>` URL sees the same text, and edits
//! sync live over a WebSocket.
//!
//! Request flow:
//! - Page loads (`/`, `/<code>`) are served straight from Cloudflare's static
//!   assets (`static/`) and never reach this code.
//! - `/ws/<code>` runs [`fetch`] below, which hands the connection to the
//!   note's Durable Object, [`room::NoteRoom`].
//!
//! Module map:
//! - `lib.rs`: the Worker entry point and routing
//! - `room.rs`: the `NoteRoom` Durable Object, one per note
//! - `protocol.rs`: message format and validation, shared by both

mod protocol;
mod room;

use worker::*;

/// Entry point for every request that isn't a static asset.
#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let path = req.path();
    let Some(code) = path.strip_prefix("/ws/") else {
        return Response::error("Not found", 404);
    };
    if !protocol::is_valid_code(code) {
        return Response::error("Invalid note code", 404);
    }
    if req.headers().get("Upgrade")?.as_deref() != Some("websocket") {
        return Response::error("Expected a WebSocket upgrade", 426);
    }

    // The same code always maps to the same Durable Object, worldwide.
    let room = env.durable_object("NOTES")?.get_by_name(code)?;
    room.fetch_with_request(req).await
}
