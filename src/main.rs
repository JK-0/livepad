//! LivePad: a real-time shared notepad.
//!
//! Open `/` to get a new note at `/<code>`. Everyone who opens the same
//! URL sees the same text, and edits sync live over a WebSocket.
//!
//! Module map:
//! - `main.rs`: configuration, HTTP routes, startup and shutdown
//! - `ws.rs`: the WebSocket connection for one browser tab
//! - `state.rs`: open notes in memory, viewer counts, periodic saving
//! - `db.rs`: SQLite storage

mod db;
mod state;
mod ws;

use std::{env, time::Duration};

use axum::{
    Router,
    extract::Path,
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
};
use rand::distr::{Alphanumeric, SampleString};

use state::AppState;

/// The single HTML page, embedded into the binary at compile time.
const INDEX_HTML: &str = include_str!("../static/index.html");

/// How often changed notes are written to the database.
const SAVE_INTERVAL: Duration = Duration::from_secs(2);

/// Length of newly generated note codes.
const CODE_LEN: usize = 8;

#[tokio::main]
async fn main() {
    // Configuration comes from environment variables, with local defaults.
    let port = env::var("PORT").unwrap_or_else(|_| "3000".into());
    let db_url = env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite://livepad.db".into());

    let pool = db::connect(&db_url)
        .await
        .unwrap_or_else(|err| panic!("could not open database {db_url}: {err}"));
    let state = AppState::new(pool);

    // Save changed notes in the background.
    let saver = state.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(SAVE_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(err) = saver.flush().await {
                eprintln!("saving notes failed, will retry: {err}");
            }
        }
    });

    let app = Router::new()
        .route("/", get(new_note))
        .route("/{code}", get(note_page))
        .route("/ws/{code}", get(ws::ws_handler))
        .with_state(state.clone());

    let addr = format!("0.0.0.0:{port}");
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|err| panic!("could not listen on {addr}: {err}"));
    println!("livepad running on http://localhost:{port} (database: {db_url})");

    // Serve until Ctrl+C / SIGTERM, then save everything before exiting.
    tokio::select! {
        result = axum::serve(listener, app) => {
            if let Err(err) = result {
                eprintln!("server error: {err}");
            }
        }
        _ = shutdown_signal() => println!("shutting down, saving notes..."),
    }
    if let Err(err) = state.flush().await {
        eprintln!("final save failed: {err}");
    }
}

/// `GET /`: picks a random code and redirects to the new note.
async fn new_note() -> Redirect {
    let code = Alphanumeric.sample_string(&mut rand::rng(), CODE_LEN);
    Redirect::to(&format!("/{code}"))
}

/// `GET /{code}`: serves the notepad page. The page's JS reads the code from the URL.
async fn note_page(Path(code): Path<String>) -> Response {
    if !is_valid_code(&code) {
        return not_found();
    }
    Html(INDEX_HTML).into_response()
}

/// Codes are 1–32 ASCII letters or digits, so URLs stay short and safe.
fn is_valid_code(code: &str) -> bool {
    (1..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric())
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "Invalid note code").into_response()
}

/// Resolves when the process is asked to stop (Ctrl+C, or SIGTERM on Unix).
async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();

    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("could not listen for SIGTERM");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }

    #[cfg(not(unix))]
    let _ = ctrl_c.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_codes() {
        assert!(is_valid_code("abc123"));
        assert!(is_valid_code("A"));
        assert!(is_valid_code(&"x".repeat(32)));
    }

    #[test]
    fn invalid_codes() {
        assert!(!is_valid_code(""));
        assert!(!is_valid_code(&"x".repeat(33)));
        assert!(!is_valid_code("has-dash"));
        assert!(!is_valid_code("../etc"));
        assert!(!is_valid_code("émoji"));
    }
}
