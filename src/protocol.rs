//! What the browser and the server say to each other.
//!
//! - browser → server: a text frame holding the note's full new text
//! - server → browser: JSON [`ServerMsg`] frames
//!
//! This module has no Cloudflare dependencies, so its tests run with plain `cargo test`.

use serde::Serialize;

/// Largest note we accept, in bytes (512 KiB).
pub const MAX_NOTE_BYTES: usize = 512 * 1024;

/// A message the server sends to browsers, serialized as JSON such as
/// `{"type":"text","text":"hello"}` or `{"type":"viewers","count":2}`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMsg {
    /// The full, current text of the note.
    Text { text: String },
    /// How many browser tabs have this note open.
    Viewers { count: usize },
    /// Something went wrong with the client's last message.
    Error { message: String },
}

impl ServerMsg {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("ServerMsg always serializes")
    }
}

/// Codes are 1–32 ASCII letters or digits, so URLs stay short and safe.
/// The browser checks the same rule in `static/index.html`.
pub fn is_valid_code(code: &str) -> bool {
    (1..=32).contains(&code.len()) && code.chars().all(|c| c.is_ascii_alphanumeric())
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

    #[test]
    fn messages_serialize_as_tagged_json() {
        let text = ServerMsg::Text { text: "hi".into() };
        assert_eq!(text.to_json(), r#"{"type":"text","text":"hi"}"#);
        let viewers = ServerMsg::Viewers { count: 2 };
        assert_eq!(viewers.to_json(), r#"{"type":"viewers","count":2}"#);
        let error = ServerMsg::Error {
            message: "no".into(),
        };
        assert_eq!(error.to_json(), r#"{"type":"error","message":"no"}"#);
    }
}
