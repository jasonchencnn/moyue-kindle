//! SQLite persistence for wire records and local-only state.

use std::path::Path;
use std::time::Duration;

use inkread_core::sync::{DbBook, DbBookConfig, DbBookNote, StatPageRecord};
use rusqlite::{params, Connection, OptionalExtension, Params, Transaction, TransactionBehavior};
use serde::{de::DeserializeOwned, Serialize};

use crate::SdkResult;

pub(crate) mod identity;

pub(crate) fn open(path: &Path) -> SdkResult<Connection> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)?;
        let permissions = file.metadata()?.permissions();
        if permissions.mode() & 0o077 != 0 {
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
    }
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.execute_batch(include_str!("schema.sql"))?;
    Ok(connection)
}

pub(crate) fn write(connection: &mut Connection) -> SdkResult<Transaction<'_>> {
    Ok(connection.transaction_with_behavior(TransactionBehavior::Immediate)?)
}

pub(crate) fn row<T: DeserializeOwned>(
    connection: &Connection,
    sql: &str,
    key: impl Params,
) -> SdkResult<Option<(T, bool)>> {
    let stored: Option<(String, bool)> = connection
        .query_row(sql, key, |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?;
    stored
        .map(|(json, dirty)| Ok((serde_json::from_str(&json)?, dirty)))
        .transpose()
}

pub(crate) fn rows<T: DeserializeOwned>(
    connection: &Connection,
    sql: &str,
    key: impl Params,
) -> SdkResult<Vec<T>> {
    let mut statement = connection.prepare(sql)?;
    let rows = statement.query_map(key, |row| row.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str(&row?)?)).collect()
}

pub(crate) fn book(connection: &Connection, hash: &str) -> SdkResult<Option<(DbBook, bool)>> {
    row(
        connection,
        "SELECT record, dirty FROM books WHERE book_hash=?1",
        [hash],
    )
}

pub(crate) fn config(
    connection: &Connection,
    hash: &str,
) -> SdkResult<Option<(DbBookConfig, bool)>> {
    row(
        connection,
        "SELECT record, dirty FROM book_configs WHERE book_hash=?1",
        [hash],
    )
}

pub(crate) fn note(
    connection: &Connection,
    hash: &str,
    id: &str,
) -> SdkResult<Option<(DbBookNote, bool)>> {
    row(
        connection,
        "SELECT record, dirty FROM book_notes WHERE book_hash=?1 AND id=?2",
        [hash, id],
    )
}

pub(crate) fn stat(
    connection: &Connection,
    record: &StatPageRecord,
) -> SdkResult<Option<(StatPageRecord, bool)>> {
    row(
        connection,
        "SELECT record, dirty FROM stat_pages WHERE book_hash=?1 AND page=?2 AND start_time=?3",
        params![record.book_hash, record.page, record.start_time],
    )
}

pub(crate) fn put_book(connection: &Connection, record: &DbBook, dirty: bool) -> SdkResult<()> {
    put(record, |json| {
        connection.execute(
            "INSERT INTO books (book_hash, record, dirty) VALUES (?1, ?2, ?3)
         ON CONFLICT (book_hash) DO UPDATE SET record=excluded.record, dirty=excluded.dirty",
            params![record.book_hash, json, dirty],
        )
    })
}

pub(crate) fn put_config(
    connection: &Connection,
    record: &DbBookConfig,
    dirty: bool,
) -> SdkResult<()> {
    put(record, |json| {
        connection.execute(
            "INSERT INTO book_configs VALUES (?1, ?2, ?3)
         ON CONFLICT (book_hash) DO UPDATE SET record=excluded.record, dirty=excluded.dirty",
            params![record.book_hash, json, dirty],
        )
    })
}

pub(crate) fn put_note(connection: &Connection, record: &DbBookNote, dirty: bool) -> SdkResult<()> {
    put(record, |json| {
        connection.execute(
            "INSERT INTO book_notes VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (book_hash, id) DO UPDATE SET record=excluded.record, dirty=excluded.dirty",
            params![record.book_hash, record.id, json, dirty],
        )
    })
}

pub(crate) fn put_stat(
    connection: &Connection,
    record: &StatPageRecord,
    dirty: bool,
) -> SdkResult<()> {
    put(record, |json| {
        connection.execute(
            "INSERT INTO stat_pages VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (book_hash, page, start_time)
         DO UPDATE SET record=excluded.record, dirty=excluded.dirty",
            params![
                record.book_hash,
                record.page,
                record.start_time,
                json,
                dirty
            ],
        )
    })
}

fn put<T: Serialize>(
    record: &T,
    execute: impl FnOnce(String) -> rusqlite::Result<usize>,
) -> SdkResult<()> {
    execute(serde_json::to_string(record)?)?;
    Ok(())
}

pub(crate) fn book_path(connection: &Connection, hash: &str) -> SdkResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT local_path FROM books WHERE book_hash=?1",
            [hash],
            |row| row.get(0),
        )
        .optional()?
        .flatten())
}

pub(crate) fn set_book_path(connection: &Connection, hash: &str, path: &str) -> SdkResult<()> {
    connection.execute(
        "UPDATE books SET local_path=?1 WHERE book_hash=?2",
        [path, hash],
    )?;
    Ok(())
}

pub(crate) fn book_file_key(connection: &Connection, hash: &str) -> SdkResult<Option<String>> {
    Ok(connection
        .query_row(
            "SELECT file_key FROM book_cloud_files WHERE book_hash=?1",
            [hash],
            |row| row.get(0),
        )
        .optional()?)
}

pub(crate) fn set_book_file_key(connection: &Connection, hash: &str, key: &str) -> SdkResult<()> {
    connection.execute(
        "INSERT INTO book_cloud_files (book_hash, file_key) VALUES (?1, ?2)
         ON CONFLICT (book_hash) DO UPDATE SET file_key=excluded.file_key",
        params![hash, key],
    )?;
    Ok(())
}

pub(crate) fn cursor(connection: &Connection, stream: &str) -> SdkResult<i64> {
    Ok(connection
        .query_row(
            "SELECT since_ms FROM sync_cursors WHERE stream=?1",
            [stream],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

pub(crate) fn advance_cursor(
    connection: &Connection,
    stream: &str,
    since: Option<i64>,
) -> SdkResult<()> {
    if let Some(since) = since.filter(|time| *time > 0) {
        connection.execute(
            "INSERT INTO sync_cursors VALUES (?1, ?2)
             ON CONFLICT (stream) DO UPDATE SET since_ms=max(since_ms, excluded.since_ms)",
            params![stream, since],
        )?;
    }
    Ok(())
}
