//! The WebSocket connection for one browser tab.
//!
//! Protocol (see CONTRIBUTING.md for details):
//! - browser → server: a text frame holding the note's full new text
//! - server → browser: JSON [`ServerMsg`] frames

use axum::{
    extract::{
        Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    response::{IntoResponse, Response},
};
use tokio::sync::broadcast::{Receiver, error::RecvError};

use crate::{
    is_valid_code,
    state::{AppState, ServerMsg, Update},
};

/// Largest note we accept, in bytes (512 KiB).
pub const MAX_NOTE_BYTES: usize = 512 * 1024;

/// `GET /ws/{code}`: upgrades the HTTP request to a WebSocket.
pub async fn ws_handler(
    ws: WebSocketUpgrade,
    Path(code): Path<String>,
    State(state): State<AppState>,
) -> Response {
    if !is_valid_code(&code) {
        return crate::not_found();
    }
    ws.on_upgrade(move |socket| handle_socket(socket, code, state))
        .into_response()
}

/// Runs for as long as one browser tab stays connected.
async fn handle_socket(mut socket: WebSocket, code: String, state: AppState) {
    let my_id = state.new_client_id();

    let (text, mut rx) = match state.join(&code).await {
        Ok(joined) => joined,
        Err(err) => {
            eprintln!("could not open note {code}: {err}");
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    };

    // New viewers immediately see what's already written.
    if send(&mut socket, &ServerMsg::Text { text }).await.is_ok() {
        relay(&mut socket, &code, my_id, &state, &mut rx).await;
    }

    // Always runs after a successful join, however the connection ended.
    state.leave(&code);
}

/// Passes messages both ways until the connection closes.
async fn relay(
    socket: &mut WebSocket,
    code: &str,
    my_id: u64,
    state: &AppState,
    rx: &mut Receiver<Update>,
) {
    loop {
        tokio::select! {
            // A message from this browser: store it and tell everyone else.
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if text.len() > MAX_NOTE_BYTES {
                        let message = format!("Note is too large (max {} KiB).", MAX_NOTE_BYTES / 1024);
                        if send(socket, &ServerMsg::Error { message }).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    state.edit(code, my_id, text.to_string());
                }
                Some(Ok(_)) => {} // ignore pings, binary data, etc.
                _ => return,      // closed or errored
            },

            // An update for this room: forward it unless we caused it.
            update = rx.recv() => match update {
                Ok(Update { from: Some(id), .. }) if id == my_id => {}
                Ok(update) => {
                    if send(socket, &update.msg).await.is_err() {
                        return;
                    }
                }
                // We fell behind and missed updates; send the latest state instead.
                Err(RecvError::Lagged(_)) => {
                    let Some((text, count)) = state.snapshot(code) else { return };
                    if send(socket, &ServerMsg::Text { text }).await.is_err()
                        || send(socket, &ServerMsg::Viewers { count }).await.is_err()
                    {
                        return;
                    }
                }
                Err(RecvError::Closed) => return,
            },
        }
    }
}

/// Sends one message to the browser as JSON.
async fn send(socket: &mut WebSocket, msg: &ServerMsg) -> Result<(), axum::Error> {
    let json = serde_json::to_string(msg).expect("ServerMsg always serializes");
    socket.send(Message::Text(json.into())).await
}
