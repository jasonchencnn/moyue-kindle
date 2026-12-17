//! Local book library and per-field edit timestamps.

use std::{fs::File, path::Path};

use inkread_core::{hash::partial_md5, sync::DbBook};
use rusqlite::{params, Connection};

use crate::{db, lock, next_timestamp, timestamp_ms, Sdk, SdkError, SdkResult};

mod managed;
pub(crate) use managed::{book_extension, readable_book, verify_hash, ManagedLibrary};
pub use managed::{library_info, library_reconcile, LibraryDirectories, LibraryInfo};

/// A book available on the current profile's shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryBook {
    /// Readest and KOReader partial MD5.
    pub book_hash: String,
    /// Uppercase format identifier, such as EPUB.
    pub format: String,
    /// Display title.
    pub title: String,
    /// Display author.
    pub author: String,
    /// Local file location, when imported or downloaded.
    pub local_path: Option<String>,
    /// Exact key of the mapped cloud book object, if known.
    pub file_key: Option<String>,
    /// Grouped shelf identifier.
    pub group_id: Option<String>,
    /// Grouped shelf display name.
    pub group_name: Option<String>,
    /// Book tags.
    pub tags: Vec<String>,
    /// Last known reading state.
    pub reading_status: Option<String>,
    /// Cover hash.
    pub cover_hash: Option<String>,
    /// Additional metadata in JSON form.
    pub metadata_json: Option<String>,
    /// Current reading position in one-based pages, when known.
    pub current_page: Option<u32>,
    /// Total page count in the layout that wrote the progress.
    pub total_pages: Option<u32>,
    /// Last whole-record update in Unix milliseconds.
    pub updated_at_ms: Option<i64>,
}

/// Patch book fields. Omitted fields retain their current values.
#[derive(Debug, Default)]
pub struct BookPatch {
    /// Updated title.
    pub title: Option<String>,
    /// Updated author.
    pub author: Option<String>,
    /// Replacement tags.
    pub tags: Option<Vec<String>>,
    /// Updated extended metadata in JSON form.
    pub metadata_json: Option<String>,
    /// Replace both group fields when true. Two absent values remove the group.
    pub update_group: bool,
    /// Replacement group ID when `update_group` is true.
    pub group_id: Option<String>,
    /// Replacement group name when `update_group` is true.
    pub group_name: Option<String>,
    /// Updated reading status. An empty string clears it.
    pub reading_status: Option<String>,
    /// Updated cover hash. An empty string clears it.
    pub cover_hash: Option<String>,
}

fn public_book(
    connection: &Connection,
    book: DbBook,
    local_path: Option<String>,
) -> SdkResult<LibraryBook> {
    let updated_at = timestamp_ms(book.updated_at.as_deref());
    let progress = db::config(connection, &book.book_hash)?
        .and_then(|(config, _)| {
            (config.deleted_at.is_none()
                && timestamp_ms(config.updated_at.as_deref()) >= updated_at)
                .then(|| config.to_model().progress)
                .flatten()
        })
        .or(book.progress);
    let file_key = db::book_file_key(connection, &book.book_hash)?;
    Ok(LibraryBook {
        book_hash: book.book_hash,
        format: book.format,
        title: book.title,
        author: book.author,
        local_path: local_path.filter(|path| readable_book(Path::new(path))),
        file_key,
        group_id: book.group_id,
        group_name: book.group_name,
        tags: book.tags.unwrap_or_default(),
        reading_status: book.reading_status,
        cover_hash: book.cover_hash,
        metadata_json: book.metadata,
        current_page: progress.map(|(current, _)| current),
        total_pages: progress.map(|(_, total)| total),
        updated_at_ms: updated_at,
    })
}

pub(crate) fn live_book(connection: &Connection, hash: &str) -> SdkResult<DbBook> {
    db::book(connection, hash)?
        .map(|(book, _)| book)
        .filter(|book| book.deleted_at.is_none())
        .ok_or_else(|| SdkError::NotFound("book is absent from the library".into()))
}

pub(crate) fn validate_hash(hash: &str) -> SdkResult<()> {
    if hash.len() == 32
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        Ok(())
    } else {
        Err(SdkError::Invalid(
            "book hash must have 32 lowercase hexadecimal digits".into(),
        ))
    }
}

/// Copy a readable book into the managed library and register it by partial MD5.
pub fn library_import_file(sdk: &Sdk, path: String) -> SdkResult<LibraryBook> {
    let source = Path::new(&path);
    let extension = book_extension(source)?;
    if !source.is_file() {
        return Err(SdkError::Invalid("import needs a regular book file".into()));
    }
    let mut file = File::open(source)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() == 0 {
        return Err(SdkError::Invalid(
            "import needs a nonempty book file".into(),
        ));
    }
    let hash = partial_md5(&mut file)?;
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let local_path = sdk.library.copy_book(file, &hash, &extension)?;
    let book = record_import(&tx, source, &hash, &extension)?;
    db::set_book_path(&tx, &hash, &local_path)?;
    let result = public_book(&tx, book, Some(local_path))?;
    tx.commit()?;
    Ok(result)
}

fn record_import(
    connection: &Connection,
    source: &Path,
    hash: &str,
    extension: &str,
) -> SdkResult<DbBook> {
    let title = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| SdkError::Invalid("book filename must be valid UTF-8".into()))?;
    let source_title = source.file_name().and_then(|name| name.to_str());

    let (mut book, mut dirty) = match db::book(connection, hash)? {
        Some((mut book, dirty)) => {
            if book.deleted_at.is_some() {
                // The row must be newer than the old tombstone when restoring.
                book.updated_at = Some(next_timestamp(&[
                    book.updated_at.as_deref(),
                    book.deleted_at.as_deref(),
                ]));
                book.deleted_at = None;
                (book, true)
            } else {
                (book, dirty)
            }
        }
        None => {
            let timestamp = next_timestamp(&[]);
            (
                DbBook {
                    book_hash: hash.to_owned(),
                    format: extension.to_ascii_uppercase(),
                    title: title.to_string(),
                    source_title: source_title.map(str::to_owned),
                    created_at: Some(timestamp.clone()),
                    updated_at: Some(timestamp.clone()),
                    metadata_updated_at: Some(timestamp),
                    ..DbBook::default()
                },
                true,
            )
        }
    };
    if book.source_title.is_none() && title != hash {
        book.source_title = source_title.map(str::to_owned);
        book.metadata_updated_at = Some(next_timestamp(&[book.metadata_updated_at.as_deref()]));
        book.updated_at = Some(next_timestamp(&[book.updated_at.as_deref()]));
        dirty = true;
    }
    book.format.make_ascii_uppercase();
    db::put_book(connection, &book, dirty)?;
    Ok(book)
}

/// List active library entries, ordered by last whole-record update.
pub fn library_list(sdk: &Sdk) -> SdkResult<Vec<LibraryBook>> {
    let connection = lock(&sdk.db)?;
    let mut statement = connection.prepare(
        "SELECT record, local_path FROM books WHERE json_extract(record, '$.deleted_at') IS NULL
         ORDER BY json_extract(record, '$.updated_at') DESC, book_hash",
    )?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get(1)?)))?;
    rows.map(|row| {
        let (record, path) = row?;
        public_book(&connection, serde_json::from_str(&record)?, path)
    })
    .collect()
}

/// Update the field groups supplied by the host and mark the book for sync.
pub fn library_update_book(
    sdk: &Sdk,
    book_hash: String,
    patch: BookPatch,
) -> SdkResult<LibraryBook> {
    if let Some(metadata) = &patch.metadata_json {
        serde_json::from_str::<serde_json::Value>(metadata)
            .map_err(|_| SdkError::Invalid("book metadata must be valid JSON".into()))?;
    }
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let mut book = live_book(&tx, &book_hash)?;
    let original = book.clone();
    if patch.title.is_some()
        || patch.author.is_some()
        || patch.tags.is_some()
        || patch.metadata_json.is_some()
    {
        book.title = patch.title.unwrap_or(book.title);
        book.author = patch.author.unwrap_or(book.author);
        book.tags = patch.tags.or(book.tags);
        book.metadata = patch.metadata_json.or(book.metadata);
        book.metadata_updated_at = Some(next_timestamp(&[book.metadata_updated_at.as_deref()]));
    }
    if patch.update_group {
        book.group_id = patch.group_id;
        book.group_name = patch.group_name;
        book.group_updated_at = Some(next_timestamp(&[book.group_updated_at.as_deref()]));
    }
    if let Some(status) = patch.reading_status {
        book.reading_status = (!status.is_empty()).then_some(status);
        book.reading_status_updated_at =
            Some(next_timestamp(&[book.reading_status_updated_at.as_deref()]));
    }
    if let Some(cover) = patch.cover_hash {
        book.cover_hash = (!cover.is_empty()).then_some(cover);
        book.cover_updated_at = Some(next_timestamp(&[book.cover_updated_at.as_deref()]));
    }
    if book != original {
        db::put_book(&tx, &book, true)?;
    }
    let result = public_book(&tx, book, db::book_path(&tx, &book_hash)?)?;
    tx.commit()?;
    Ok(result)
}

/// Hide the book locally and queue a deletion tombstone for sync.
pub fn library_delete_book(sdk: &Sdk, book_hash: String) -> SdkResult<()> {
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let (mut book, _) = db::book(&tx, &book_hash)?
        .ok_or_else(|| SdkError::NotFound("book is absent from the library".into()))?;
    if book.deleted_at.is_none() {
        book.deleted_at = Some(next_timestamp(&[book.updated_at.as_deref()]));
        db::put_book(&tx, &book, true)?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn list_notes(
    connection: &Connection,
    book_hash: &str,
) -> SdkResult<Vec<inkread_core::sync::DbBookNote>> {
    db::rows(connection,
        "SELECT record FROM book_notes WHERE book_hash=?1 AND json_extract(record, '$.deleted_at') IS NULL
         ORDER BY json_extract(record, '$.created_at'), id", params![book_hash])
}
