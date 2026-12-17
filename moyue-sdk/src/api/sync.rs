//! Incremental Readest sync. Wire JSON stays on the Rust side during normal sync.

use inkread_core::sync::{
    is_txt_format, merge_book_config, merge_book_rows, merge_notes, records::DUMMY_BOOK_HASH,
    DbBook, DbBookConfig, HttpRequest, SyncPullResponse, SyncPushRequest, SyncPushResponse,
    BATCH_SIZE,
};
use rusqlite::Connection;

use super::{auth::active_session, library::validate_hash};
use crate::http::{bearer, json_response};
use crate::{db, lock, next_timestamp, timestamp_ms, Sdk, SdkError, SdkResult};

const PULL_PAGE_SIZE: usize = 1000;
const STREAMS: [&str; 4] = ["books", "configs", "notes", "stats"];

/// Number of cloud records processed by a sync operation.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct SyncSummary {
    /// Book rows processed.
    pub books: u64,
    /// Reading config rows processed.
    pub configs: u64,
    /// Note rows processed.
    pub notes: u64,
    /// Page-stay rows processed.
    pub stat_pages: u64,
}

fn pending(connection: &Connection, hash: Option<&str>) -> SdkResult<SyncPushRequest> {
    let books = db::rows(
        connection,
        "SELECT record FROM books WHERE dirty=1 AND (?1 IS NULL OR book_hash=?1) ORDER BY book_hash",
        [hash],
    )?;
    let configs = db::rows(
        connection,
        "SELECT c.record FROM book_configs c LEFT JOIN books b USING (book_hash)
         WHERE c.dirty=1 AND (?1 IS NULL OR c.book_hash=?1)
           AND (
             upper(trim(coalesce(json_extract(b.record, '$.format'), ''))) <> 'TXT'
             OR trim(coalesce(json_extract(c.record, '$.xpointer'), '')) LIKE 'moyue:/%'
           )
         ORDER BY c.book_hash",
        [hash],
    )?;
    let notes = db::rows(
        connection,
        "SELECT n.record FROM book_notes n LEFT JOIN books b USING (book_hash)
         WHERE n.dirty=1 AND (?1 IS NULL OR n.book_hash=?1) AND upper(trim(coalesce(json_extract(b.record, '$.format'), ''))) <> 'TXT'
         ORDER BY n.book_hash, n.id",
        [hash],
    )?;
    let stat_pages = db::rows(
        connection,
        "SELECT record FROM stat_pages WHERE dirty=1 AND (?1 IS NULL OR book_hash=?1) ORDER BY book_hash, page, start_time",
        [hash],
    )?;
    Ok(SyncPushRequest {
        books,
        configs,
        notes,
        stat_pages,
        stat_books: Vec::new(),
    })
}

/// Build the exact JSON body for a Readest sync push from pending local changes.
pub fn sync_build_push_payload(sdk: &Sdk) -> SdkResult<String> {
    let connection = lock(&sdk.db)?;
    let bytes = pending(&connection, None)?.to_wire_bytes()?;
    String::from_utf8(bytes).map_err(|_| SdkError::Data("push JSON is not UTF-8".into()))
}

fn txt_book(connection: &Connection, hash: &str) -> SdkResult<bool> {
    Ok(db::book(connection, hash)?.is_some_and(|(book, _)| is_txt_format(&book.format)))
}

fn is_moyue_txt_anchor(xpointer: Option<&str>) -> bool {
    xpointer
        .map(str::trim)
        .and_then(|xp| xp.strip_prefix("moyue:"))
        .map(str::trim)
        .is_some_and(|body| body.starts_with('/') && body.len() > 1)
}

fn apply_pull(connection: &Connection, mut response: SyncPullResponse) -> SdkResult<SyncSummary> {
    // Compute cursors using server timestamps before dropping non-user rows.
    let cursors = [
        response.books_cursor(),
        response.configs_cursor(),
        response.notes_cursor(),
        response
            .stat_pages
            .iter()
            .filter_map(|row| timestamp_ms(row.updated_at.as_deref()))
            .max(),
    ];
    response
        .books
        .retain(|row| row.book_hash != DUMMY_BOOK_HASH);
    let mut summary = SyncSummary::default();
    for remote in response.books {
        let (record, dirty) = match db::book(connection, &remote.book_hash)? {
            Some((local, dirty)) => {
                let (_, mut merged) = merge_book_rows(&local, &remote);
                // A clean cache follows the server on field-clock ties. Pending edits
                // keep the client-wins rule used by the server when they are pushed.
                if !dirty {
                    let field_ms = |value: Option<&str>| timestamp_ms(value).unwrap_or(0);
                    if field_ms(local.reading_status_updated_at.as_deref())
                        == field_ms(remote.reading_status_updated_at.as_deref())
                    {
                        merged.reading_status.clone_from(&remote.reading_status);
                        merged
                            .reading_status_updated_at
                            .clone_from(&remote.reading_status_updated_at);
                    }
                    if field_ms(local.cover_updated_at.as_deref())
                        == field_ms(remote.cover_updated_at.as_deref())
                    {
                        merged.cover_hash.clone_from(&remote.cover_hash);
                        merged.cover_updated_at.clone_from(&remote.cover_updated_at);
                    }
                }
                let pending = dirty && merged != remote;
                (merged, pending)
            }
            None => (remote, false),
        };
        db::put_book(connection, &record, dirty)?;
        summary.books += 1;
    }
    for remote in response.configs {
        if txt_book(connection, &remote.book_hash)?
            && !is_moyue_txt_anchor(remote.xpointer.as_deref())
        {
            continue;
        }
        let (record, dirty) = match db::config(connection, &remote.book_hash)? {
            Some((local, dirty)) => {
                let (_, merged) = merge_book_config(&local, &remote);
                let pending = dirty && merged != remote;
                (merged, pending)
            }
            None => (remote, false),
        };
        db::put_config(connection, &record, dirty)?;
        summary.configs += 1;
    }
    for remote in response.notes {
        if txt_book(connection, &remote.book_hash)? {
            continue;
        }
        let (record, dirty) = match db::note(connection, &remote.book_hash, &remote.id)? {
            Some((local, dirty)) => {
                let merged = merge_notes(&[local], std::slice::from_ref(&remote))
                    .pop()
                    .ok_or_else(|| SdkError::Data("note merge returned no record".into()))?;
                let pending = dirty && merged != remote;
                (merged, pending)
            }
            None => (remote, false),
        };
        db::put_note(connection, &record, dirty)?;
        summary.notes += 1;
    }
    for remote in response.stat_pages {
        match db::stat(connection, &remote)? {
            Some((local, _)) if local.duration > remote.duration => {}
            Some((local, dirty)) if local.duration == remote.duration => {
                if dirty {
                    db::put_stat(connection, &local, false)?;
                }
            }
            _ => db::put_stat(connection, &remote, false)?,
        }
        summary.stat_pages += 1;
    }
    for (stream, since) in STREAMS.into_iter().zip(cursors) {
        db::advance_cursor(connection, stream, since)?;
    }
    Ok(summary)
}

/// Merge a Readest pull JSON response and commit its cursors atomically.
pub fn sync_apply_pull_response(sdk: &Sdk, response_json: String) -> SdkResult<SyncSummary> {
    let response: SyncPullResponse = serde_json::from_str(&response_json)?;
    let _cloud = lock(&sdk.cloud)?;
    persist_pull(sdk, response)
}

fn persist_pull(sdk: &Sdk, response: SyncPullResponse) -> SdkResult<SyncSummary> {
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let result = apply_pull(&tx, response)?;
    tx.commit()?;
    Ok(result)
}

impl SyncSummary {
    fn add(&mut self, other: Self) {
        self.books += other.books;
        self.configs += other.configs;
        self.notes += other.notes;
        self.stat_pages += other.stat_pages;
    }
}

/// Pull incremental changes and push pending edits in batches of at most 100 rows per record type.
pub fn sync_now(sdk: &Sdk) -> SdkResult<SyncSummary> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let token = &session.token.access_token;
    let endpoint = format!("{}/sync", sdk.config.api_base);
    let mut summary = pull_incremental(sdk, token, &endpoint)?;
    summary.add(push_pending(sdk, token, &endpoint, None, false)?);
    Ok(summary)
}

/// Pull incremental cloud records without uploading local changes.
pub fn sync_pull(sdk: &Sdk) -> SdkResult<SyncSummary> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    pull_incremental(
        sdk,
        &session.token.access_token,
        &format!("{}/sync", sdk.config.api_base),
    )
}

fn pull_incremental(sdk: &Sdk, token: &str, endpoint: &str) -> SdkResult<SyncSummary> {
    let mut summary = SyncSummary::default();
    for stream in STREAMS {
        loop {
            let since = load_cursor(sdk, stream)?;
            let mut url = format!("{endpoint}?since={since}&type={stream}");
            if matches!(stream, "books" | "stats") {
                url.push_str(&format!("&limit={PULL_PAGE_SIZE}"));
            }
            let response: SyncPullResponse =
                json_response(sdk.http.send(bearer(HttpRequest::new("GET", url), token))?)?;
            let count = match stream {
                "books" => response.books.len(),
                "stats" => response.stat_pages.len(),
                _ => 0,
            };
            summary.add(persist_pull(sdk, response)?);
            if count < PULL_PAGE_SIZE {
                break;
            }
            if load_cursor(sdk, stream)? <= since {
                return Err(SdkError::Data(format!(
                    "server returned a full {stream} page without advancing its cursor"
                )));
            }
        }
    }

    Ok(summary)
}

/// Push pending records for just one book, without pulling other books.
pub fn sync_push_book(sdk: &Sdk, hash: String, progress_only: bool) -> SdkResult<SyncSummary> {
    validate_hash(&hash)?;
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    push_pending(
        sdk,
        &session.token.access_token,
        &format!("{}/sync", sdk.config.api_base),
        Some(&hash),
        progress_only,
    )
}

pub(crate) fn fetch_book_progress(sdk: &Sdk, hash: &str, txt: bool) -> SdkResult<DbBookConfig> {
    validate_hash(hash)?;
    let session = active_session(sdk)?;
    let token = &session.token.access_token;
    let endpoint = &sdk.config.api_base;
    let request = HttpRequest::new(
        "GET",
        format!("{endpoint}/sync?since=0&type=configs&book={hash}"),
    );
    let response: SyncPullResponse = json_response(sdk.http.send(bearer(request, token))?)?;
    if let Some(config) = response.configs.into_iter().find(|row| {
        row.book_hash == hash
            && row.deleted_at.is_none()
            && if txt {
                is_moyue_txt_anchor(row.xpointer.as_deref())
            } else {
                row.xpointer
                    .as_deref()
                    .is_some_and(|pointer| !pointer.is_empty())
                    || row.to_model().progress.is_some()
            }
    }) {
        return Ok(config);
    }
    let request = HttpRequest::new(
        "GET",
        format!("{endpoint}/sync?since=0&type=books&book={hash}"),
    );
    let response: SyncPullResponse = json_response(sdk.http.send(bearer(request, token))?)?;
    let book = response
        .books
        .into_iter()
        .find(|row| row.book_hash == hash && row.deleted_at.is_none() && row.progress.is_some())
        .ok_or_else(|| SdkError::NotFound("墨阅云暂无这本书的阅读进度".into()))?;
    Ok(DbBookConfig {
        book_hash: book.book_hash,
        progress: inkread_core::sync::records::format_progress_pair(book.progress),
        updated_at: book.updated_at,
        ..DbBookConfig::default()
    })
}

fn push_pending(
    sdk: &Sdk,
    token: &str,
    endpoint: &str,
    hash: Option<&str>,
    progress_only: bool,
) -> SdkResult<SyncSummary> {
    let mut payload = {
        let connection = lock(&sdk.db)?;
        pending(&connection, hash)?
    };
    if progress_only {
        payload.notes.clear();
        payload.stat_pages.clear();
    }
    let mut summary = SyncSummary::default();
    let batches = payload
        .books
        .len()
        .max(payload.configs.len())
        .max(payload.notes.len())
        .max(payload.stat_pages.len())
        .div_ceil(BATCH_SIZE);
    for batch in 0..batches {
        let request = SyncPushRequest {
            books: chunk(&payload.books, batch),
            configs: chunk(&payload.configs, batch),
            notes: chunk(&payload.notes, batch),
            stat_pages: chunk(&payload.stat_pages, batch),
            stat_books: Vec::new(),
        };
        let http_request = HttpRequest::new("POST", endpoint)
            .with_header("Content-Type", "application/json")
            .with_body(request.to_wire_bytes()?);
        let response: SyncPushResponse =
            json_response(sdk.http.send(bearer(http_request, token))?)?;
        summary.add(acknowledge(sdk, &request, response)?);
    }
    Ok(summary)
}

fn load_cursor(sdk: &Sdk, stream: &str) -> SdkResult<i64> {
    let connection = lock(&sdk.db)?;
    db::cursor(&connection, stream)
}

fn chunk<T: Clone>(records: &[T], batch: usize) -> Vec<T> {
    let start = batch * BATCH_SIZE;
    if start >= records.len() {
        return Vec::new();
    }
    records[start..(start + BATCH_SIZE).min(records.len())].to_vec()
}

fn acknowledge(
    sdk: &Sdk,
    sent: &SyncPushRequest,
    response: SyncPushResponse,
) -> SdkResult<SyncSummary> {
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    let mut summary = SyncSummary::default();
    for remote in response.books {
        let Some(snapshot) = sent
            .books
            .iter()
            .find(|row| row.book_hash == remote.book_hash)
        else {
            continue;
        };
        if let Some((local, _)) = db::book(&tx, &remote.book_hash)? {
            if &local == snapshot {
                db::put_book(&tx, &remote, false)?;
            } else {
                let rebased = rebase_book(local, snapshot, remote);
                db::put_book(&tx, &rebased, true)?;
            }
            summary.books += 1;
        }
    }
    for remote in response.configs {
        let Some(snapshot) = sent
            .configs
            .iter()
            .find(|row| row.book_hash == remote.book_hash)
        else {
            continue;
        };
        if let Some((mut local, _)) = db::config(&tx, &remote.book_hash)? {
            if &local == snapshot {
                db::put_config(&tx, &remote, false)?;
            } else {
                rebase_row(
                    &mut local.updated_at,
                    &mut local.deleted_at,
                    remote.updated_at.as_deref(),
                    remote.deleted_at.as_deref(),
                );
                db::put_config(&tx, &local, true)?;
            }
            summary.configs += 1;
        }
    }
    for remote in response.notes {
        let Some(snapshot) = sent
            .notes
            .iter()
            .find(|note| note.book_hash == remote.book_hash && note.id == remote.id)
        else {
            continue;
        };
        if let Some((mut local, _)) = db::note(&tx, &remote.book_hash, &remote.id)? {
            if &local == snapshot {
                db::put_note(&tx, &remote, false)?;
            } else {
                rebase_row(
                    &mut local.updated_at,
                    &mut local.deleted_at,
                    remote.updated_at.as_deref(),
                    remote.deleted_at.as_deref(),
                );
                db::put_note(&tx, &local, true)?;
            }
            summary.notes += 1;
        }
    }
    for snapshot in &sent.stat_pages {
        if db::stat(&tx, snapshot)?.is_some_and(|(current, _)| &current == snapshot) {
            db::put_stat(&tx, snapshot, false)?;
            summary.stat_pages += 1;
        }
    }
    tx.commit()?;
    Ok(summary)
}

fn rebase_row(
    updated: &mut Option<String>,
    deleted: &mut Option<String>,
    remote_updated: Option<&str>,
    remote_deleted: Option<&str>,
) {
    if deleted.is_some() {
        rebase_timestamp(deleted, &[remote_updated, remote_deleted]);
    } else {
        rebase_timestamp(updated, &[remote_updated, remote_deleted]);
    }
}

fn rebase_timestamp(local: &mut Option<String>, remote: &[Option<&str>]) {
    let remote_latest = remote.iter().filter_map(|field| timestamp_ms(*field)).max();
    if timestamp_ms(local.as_deref()) <= remote_latest {
        *local = Some(next_timestamp(remote));
    }
}

// Acknowledge the sent revision while preserving field groups edited in flight.
fn rebase_book(mut local: DbBook, sent: &DbBook, mut remote: DbBook) -> DbBook {
    if local.deleted_at != sent.deleted_at || local.updated_at != sent.updated_at {
        rebase_row(
            &mut local.updated_at,
            &mut local.deleted_at,
            remote.updated_at.as_deref(),
            remote.deleted_at.as_deref(),
        );
        remote.deleted_at = local.deleted_at;
        remote.updated_at = local.updated_at;
    }
    if local.metadata_updated_at != sent.metadata_updated_at {
        rebase_timestamp(
            &mut local.metadata_updated_at,
            &[remote.metadata_updated_at.as_deref()],
        );
        remote.metadata_updated_at = local.metadata_updated_at;
        remote.title = local.title;
        remote.author = local.author;
        remote.tags = local.tags;
        remote.metadata = local.metadata.or(remote.metadata);
    }
    if local.reading_status_updated_at != sent.reading_status_updated_at {
        rebase_timestamp(
            &mut local.reading_status_updated_at,
            &[remote.reading_status_updated_at.as_deref()],
        );
        remote.reading_status_updated_at = local.reading_status_updated_at;
        remote.reading_status = local.reading_status;
    }
    if local.cover_updated_at != sent.cover_updated_at {
        rebase_timestamp(
            &mut local.cover_updated_at,
            &[remote.cover_updated_at.as_deref()],
        );
        remote.cover_updated_at = local.cover_updated_at;
        remote.cover_hash = local.cover_hash;
    }
    if local.group_updated_at != sent.group_updated_at {
        rebase_timestamp(
            &mut local.group_updated_at,
            &[remote.group_updated_at.as_deref()],
        );
        remote.group_updated_at = local.group_updated_at;
        remote.group_id = local.group_id;
        remote.group_name = local.group_name;
    }
    remote
}
