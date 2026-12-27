//! syncpad: a real-time shared notepad.
//!
//! Open `/` to get a new note at `/<code>`. Everyone who opens the same
//! URL sees the same text, and edits sync live over a WebSocket.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use axum::{
    Router,
    extract::{
        Path, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use rand::distr::{Alphanumeric, SampleString};
use tokio::sync::broadcast;

/// The single HTML page, embedded into the binary at compile time.
const INDEX_HTML: &str = include_str!("../static/index.html");

/// One shared note: its current text plus a channel to notify every viewer.
struct Room {
    text: String,
    /// Each update is `(sender_id, text)` so a client can skip its own echo.
    tx: broadcast::Sender<(u64, String)>,
}

/// State shared by all requests. `Arc` lets many tasks own it;
/// `Mutex` lets one task at a time change it.
#[derive(Clone, Default)]
struct AppState {
    rooms: Arc<Mutex<HashMap<String, Room>>>,
    next_client_id: Arc<AtomicU64>,
}

#[tokio::main]
async fn main() {
    let state = AppState::default();

    let app = Router::new()
        .route("/", get(new_note))
        .route("/{code}", get(note_page))
        .route("/ws/{code}", get(ws_handler))
        .with_state(state);

    let addr = "0.0.0.0:3000";
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    println!("syncpad running on http://localhost:3000");
    axum::serve(listener, app).await.unwrap();
}

/// `GET /`: pick a random code and redirect to the new note.
async fn new_note() -> Redirect {
    let code = Alphanumeric.sample_string(&mut rand::rng(), 8);
    Redirect::to(&format!("/{code}"))
}

/// `GET /{code}`: serve the notepad page. The JS reads the code from the URL.
async fn note_page(Path(code): Path<String>) -> Response {
    if !is_valid_code(&code) {
        return (StatusCode::NOT_FOUND, "Invalid note code").into_response();
    }
    Html(INDEX_HTML).into_response()
}

/// `GET /ws/{code}`: upgrade the HTTP request to a WebSocket.
async fn ws_handler(
    ws: WebSocketUpgrade,
    Path(code): Path<String>,
    State(state): State<AppState>,
) -> Response {
    if !is_valid_code(&code) {
        return (StatusCode::NOT_FOUND, "Invalid note code").into_response();
    }
    ws.on_upgrade(move |socket| handle_socket(socket, code, state))
}

/// Runs for as long as one browser tab stays connected.
async fn handle_socket(mut socket: WebSocket, code: String, state: AppState) {
    let my_id = state.next_client_id.fetch_add(1, Ordering::Relaxed);

    // Join the room (creating it if needed) and grab the current text.
    // The lock is released at the end of this block, before any `.await`.
    let (current_text, tx, mut rx) = {
        let mut rooms = state.rooms.lock().unwrap();
        let room = rooms.entry(code.clone()).or_insert_with(|| Room {
            text: String::new(),
            tx: broadcast::channel(64).0,
        });
        (room.text.clone(), room.tx.clone(), room.tx.subscribe())
    };

    // New viewers immediately see what's already written.
    if socket.send(Message::Text(current_text.into())).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            // A message from this browser: store it and tell everyone else.
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let text = text.to_string();
                    if let Some(room) = state.rooms.lock().unwrap().get_mut(&code) {
                        room.text = text.clone();
                    }
                    let _ = tx.send((my_id, text));
                }
                Some(Ok(_)) => {} // ignore pings, binary data, etc.
                _ => break,       // closed or errored
            },

            // An update from another browser: forward it to this one.
            update = rx.recv() => match update {
                Ok((sender_id, text)) if sender_id != my_id => {
                    if socket.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Ok(_) => {} // our own edit, already on screen
                // We fell behind; skip the backlog and send the latest text.
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let latest = state.rooms.lock().unwrap().get(&code).map(|r| r.text.clone());
                    if let Some(text) = latest {
                        if socket.send(Message::Text(text.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }
}

/// Codes are 1–32 letters/digits, so URLs stay short and safe.
fn is_valid_code(code: &str) -> bool {
    (1..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric())
}
