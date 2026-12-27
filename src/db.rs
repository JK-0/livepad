//! SQLite storage for notes.
//!
//! The database holds a single table, `notes`, with one row per note code.
//! Only `state.rs` calls into this module.

use std::str::FromStr;

use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};

/// Opens (or creates) the database at `url` and makes sure the table exists.
pub async fn connect(url: &str) -> Result<SqlitePool, sqlx::Error> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        // WAL lets reads continue while a save is in progress.
        .journal_mode(SqliteJournalMode::Wal);

    let pool = SqlitePoolOptions::new().connect_with(options).await?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS notes (
            code       TEXT PRIMARY KEY,
            text       TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        )",
    )
    .execute(&pool)
    .await?;

    Ok(pool)
}

/// Returns the saved text for `code`, or `None` if the note was never saved.
pub async fn load_note(pool: &SqlitePool, code: &str) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar("SELECT text FROM notes WHERE code = ?")
        .bind(code)
        .fetch_optional(pool)
        .await
}

/// Saves many `(code, text)` pairs in one transaction: all succeed or none do.
pub async fn save_notes(pool: &SqlitePool, notes: &[(String, String)]) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    for (code, text) in notes {
        sqlx::query(
            "INSERT INTO notes (code, text, updated_at) VALUES (?, ?, unixepoch())
             ON CONFLICT(code) DO UPDATE SET text = excluded.text, updated_at = excluded.updated_at",
        )
        .bind(code)
        .bind(text)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}
