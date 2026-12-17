use std::{
    collections::{BTreeMap, HashMap},
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use axum::{
    body::Body,
    extract::{Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Any, AnyConnection, Row, Transaction};
use tokio::{
    fs,
    io::AsyncWriteExt,
    time::{timeout_at, Instant},
};
use tokio_util::io::ReaderStream;
use url::Url;
use uuid::Uuid;

use crate::{
    auth::Access,
    db::{iso_now, lock_user, now_ms, write_clock},
    error::{Error, Result},
    signing::{decode, encode, Signer},
    sync, App,
};

const TTL: i64 = 1800;
const MAX_UPLOADS_PER_ACCOUNT: usize = 2;
const MAX_UPLOADS_TOTAL: usize = 4;

/// Deadlines for reading the streamed body of a direct upload.
#[derive(Clone, Copy)]
pub struct UploadTimeouts {
    /// Maximum wait for the next data chunk.
    pub idle: Duration,
    /// Maximum elapsed time to receive the full body.
    pub total: Duration,
}

impl Default for UploadTimeouts {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(30),
            total: Duration::from_secs(600),
        }
    }
}

impl UploadTimeouts {
    pub(crate) fn validate(self) -> io::Result<()> {
        let now = Instant::now();
        if [self.idle, self.total]
            .into_iter()
            .any(|duration| duration.is_zero() || now.checked_add(duration).is_none())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "upload timeouts must be positive and representable",
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct UploadSlots(Mutex<HashMap<String, usize>>);

impl UploadSlots {
    fn try_acquire(self: &Arc<Self>, user: &str) -> Result<UploadPermit> {
        let mut active = self.0.lock().expect("upload slots lock");
        if active.values().sum::<usize>() >= MAX_UPLOADS_TOTAL
            || active.get(user).copied().unwrap_or(0) >= MAX_UPLOADS_PER_ACCOUNT
        {
            return Err(Error(StatusCode::TOO_MANY_REQUESTS, "Try again later"));
        }
        *active.entry(user.to_owned()).or_default() += 1;
        Ok(UploadPermit {
            slots: self.clone(),
            user: user.to_owned(),
        })
    }
}

struct UploadPermit {
    slots: Arc<UploadSlots>,
    user: String,
}

impl Drop for UploadPermit {
    fn drop(&mut self) {
        let mut active = self.slots.0.lock().expect("upload slots lock");
        let count = active.get_mut(&self.user).expect("active upload account");
        *count -= 1;
        if *count == 0 {
            active.remove(&self.user);
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Upload {
    file_name: String,
    file_size: i64,
    book_hash: Option<String>,
    replica_kind: Option<String>,
    replica_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
enum Transfer {
    Upload(Upload),
    Download,
}

/// Signed capability for one account, object key, operation and expiration.
#[derive(Deserialize, Serialize)]
pub struct TransferTicket {
    user: String,
    key: String,
    expires_at: i64,
    transfer: Transfer,
}

impl TransferTicket {
    fn new(user: &str, key: String, transfer: Transfer) -> Self {
        Self {
            user: user.to_owned(),
            key,
            expires_at: now_ms() / 1000 + TTL,
            transfer,
        }
    }

    /// Name of the direct transfer route for this ticket.
    pub fn route(&self) -> &'static str {
        match self.transfer {
            Transfer::Upload(_) => "upload",
            Transfer::Download => "download",
        }
    }
}

/// Signs transfer capabilities and reads/writes immutable object generations.
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Issue an absolute URL for a transfer ticket.
    fn signed_url(&self, ticket: &TransferTicket) -> String;
    /// Authenticate a ticket and enforce its operation and expiration.
    fn verify_ticket(&self, encoded: &str, signature: &str, route: &str) -> Option<TransferTicket>;
    /// Stream exactly the declared byte count to a fresh object.
    async fn store(&self, id: Uuid, size: i64, body: Body) -> io::Result<()>;
    /// Open a committed object for streaming.
    async fn open(&self, id: Uuid) -> io::Result<Body>;
    /// Remove an object generation.
    async fn remove(&self, id: Uuid) -> io::Result<()>;
}

/// Local disk storage with HMAC-SHA256 capabilities for direct transfers.
pub struct LocalSignedStorage {
    root: PathBuf,
    origin: String,
    signer: Signer,
}

impl LocalSignedStorage {
    /// Prepare an object directory and fixed public HTTP(S) origin.
    pub async fn new(root: PathBuf, origin: &str, secret: Vec<u8>) -> io::Result<Self> {
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidInput, message);
        let url = Url::parse(origin).map_err(|_| invalid("invalid public origin"))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || url.path() != "/"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || secret.len() < 32
        {
            return Err(invalid(
                "expected an HTTP(S) origin and a 32-byte signing key",
            ));
        }
        fs::create_dir_all(&root).await?;
        Ok(Self {
            root,
            origin: url.origin().ascii_serialization(),
            signer: Signer::new(secret),
        })
    }

    async fn store_limited(
        &self,
        id: Uuid,
        size: i64,
        limit: i64,
        body: Body,
        timeouts: UploadTimeouts,
        drain_oversize: bool,
    ) -> io::Result<()> {
        let staged = tempfile::NamedTempFile::new_in(&self.root)?;
        let (file, path) = staged.into_parts();
        let mut staged = Some((fs::File::from_std(file), path));
        let mut stream = body.into_data_stream();
        let deadline = Instant::now() + timeouts.total;
        let mut received = 0_i64;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let next = timeout_at(deadline.min(now + timeouts.idle), stream.next())
                .await
                .map_err(|_| io::ErrorKind::TimedOut)?;
            let Some(chunk) = next else { break };
            let bytes = chunk.map_err(|_| invalid_length())?;
            received = i64::try_from(bytes.len())
                .ok()
                .and_then(|count| received.checked_add(count))
                .filter(|count| *count <= limit)
                .ok_or(io::ErrorKind::FileTooLarge)?;
            if received > size {
                if !drain_oversize {
                    return Err(invalid_length());
                }
                // Discard the staged file, then count up to the quota boundary.
                drop(staged.take());
            } else if let Some((file, _)) = &mut staged {
                timeout_at(deadline, file.write_all(&bytes))
                    .await
                    .map_err(|_| io::ErrorKind::TimedOut)??;
            }
        }
        let Some((file, path)) = staged.filter(|_| received == size) else {
            return Err(invalid_length());
        };
        file.sync_all().await?;
        drop(file);
        path.persist_noclobber(self.root.join(id.to_string()))
            .map_err(|error| error.error)?;
        Ok(())
    }
}

#[async_trait]
impl StorageBackend for LocalSignedStorage {
    fn signed_url(&self, ticket: &TransferTicket) -> String {
        let payload = encode(serde_json::to_vec(ticket).expect("serializable ticket"));
        let signature = self.signer.sign(&payload);
        format!(
            "{}/api/storage/direct/{}?ticket={payload}&signature={signature}",
            self.origin,
            ticket.route()
        )
    }

    fn verify_ticket(&self, encoded: &str, signature: &str, route: &str) -> Option<TransferTicket> {
        if !self.signer.verify(encoded, signature) {
            return None;
        }
        let ticket: TransferTicket = serde_json::from_slice(&decode(encoded)?).ok()?;
        (ticket.route() == route && ticket.expires_at > now_ms() / 1000).then_some(ticket)
    }

    async fn store(&self, id: Uuid, size: i64, body: Body) -> io::Result<()> {
        self.store_limited(id, size, i64::MAX, body, UploadTimeouts::default(), false)
            .await
    }

    async fn open(&self, id: Uuid) -> io::Result<Body> {
        Ok(Body::from_stream(ReaderStream::new(
            fs::File::open(self.root.join(id.to_string())).await?,
        )))
    }

    async fn remove(&self, id: Uuid) -> io::Result<()> {
        match fs::remove_file(self.root.join(id.to_string())).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

fn invalid_length() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Upload length differs from signed file size",
    )
}

fn safe_name(name: &str) -> bool {
    name.len() <= 1024
        && !name.contains(['\\', '%'])
        && !name.chars().any(char::is_control)
        && name.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn book_extension(extension: &str) -> bool {
    matches!(
        extension,
        "epub"
            | "pdf"
            | "mobi"
            | "azw"
            | "azw3"
            | "cbz"
            | "fb2"
            | "fbz"
            | "txt"
            | "md"
            | "zip"
            | "djvu"
    )
}

fn owns(user: &str, key: &str) -> bool {
    key.split_once('/')
        .is_some_and(|(owner, name)| user == owner && safe_name(name))
}

async fn check_quota(
    conn: &mut AnyConnection,
    user: &str,
    key: &str,
    size: i64,
) -> Result<(i64, i64)> {
    let (quota, used): (i64, i64) = sqlx::query_as(
        "SELECT quota_bytes, (SELECT CAST(COALESCE(SUM(file_size), 0) AS BIGINT)
         FROM files WHERE user_id = users.id AND file_key <> $2)
         FROM users WHERE id = $1",
    )
    .bind(user)
    .bind(key)
    .fetch_one(conn)
    .await?;
    let available = quota - used;
    if size > available {
        return Err(quota_exceeded());
    }
    Ok((available, quota))
}

fn quota_exceeded() -> Error {
    Error::forbidden("Insufficient storage quota")
}

pub(crate) async fn upload(
    State(app): State<App>,
    access: Access,
    Json(upload): Json<Upload>,
) -> Result<Json<Value>> {
    if !safe_name(&upload.file_name) || upload.file_size <= 0 {
        return Err(Error::bad("Invalid fileName or fileSize"));
    }
    if ![&upload.book_hash, &upload.replica_kind, &upload.replica_id]
        .into_iter()
        .flatten()
        .all(|value| value.len() <= 255 && !value.contains('\0'))
    {
        return Err(Error::bad("Invalid file info"));
    }
    let mut object_key = upload.file_name.clone();
    // Readest supplies a full relative cloud path. A bare book filename uses
    // the contract's hash-based key, which Kindle can also derive offline.
    if upload.replica_kind.is_none() && !object_key.contains('/') {
        if let (Some(hash), Some((_, extension))) = (&upload.book_hash, object_key.rsplit_once('.'))
        {
            let extension = extension.to_ascii_lowercase();
            if book_extension(&extension) {
                if !safe_name(hash) || hash.contains('/') {
                    return Err(Error::bad("Invalid bookHash"));
                }
                object_key = format!("Readest/Books/{hash}/{hash}.{extension}");
            }
        }
    }
    let key = format!("{}/{}", access.user_id, object_key);
    let (available, quota) = check_quota(
        &mut *app.db.acquire().await?,
        &access.user_id,
        &key,
        upload.file_size,
    )
    .await?;
    let usage = quota - available + upload.file_size;
    let ticket = TransferTicket::new(&access.user_id, key, Transfer::Upload(upload));
    Ok(Json(json!({
        "uploadUrl": app.storage.signed_url(&ticket),
        "fileKey": ticket.key,
        "usage": usage,
        "quota": quota
    })))
}

#[derive(Deserialize)]
pub(crate) struct FileKey {
    #[serde(rename = "fileKey")]
    file_key: String,
}

#[derive(Deserialize)]
pub(crate) struct FileKeys {
    #[serde(rename = "fileKeys")]
    file_keys: Vec<String>,
}

async fn download_url(app: &App, user: &str, key: &str) -> Result<Option<String>> {
    if !owns(user, key) {
        return Ok(None);
    }
    let exists = sqlx::query_scalar::<_, String>(
        "SELECT object_id FROM files WHERE user_id = $1 AND file_key = $2",
    )
    .bind(user)
    .bind(key)
    .fetch_optional(&app.db)
    .await?;
    Ok(exists.map(|_| {
        app.storage
            .signed_url(&TransferTicket::new(user, key.into(), Transfer::Download))
    }))
}

pub(crate) async fn download(
    State(app): State<App>,
    access: Access,
    Query(query): Query<FileKey>,
) -> Result<Json<Value>> {
    let url = download_url(&app, &access.user_id, &query.file_key)
        .await?
        .ok_or_else(missing)?;
    Ok(Json(json!({ "downloadUrl": url })))
}

pub(crate) async fn download_batch(
    State(app): State<App>,
    access: Access,
    Json(body): Json<FileKeys>,
) -> Result<Json<Value>> {
    if body.file_keys.is_empty() || body.file_keys.len() > 1000 {
        return Err(Error::bad("Invalid fileKeys array"));
    }
    let mut urls = BTreeMap::new();
    for key in body.file_keys {
        if let Some(url) = download_url(&app, &access.user_id, &key).await? {
            urls.insert(key, url);
        }
    }
    Ok(Json(json!({ "downloadUrls": urls })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Listing {
    book_hash: Option<String>,
    page: Option<i64>,
    page_size: Option<i64>,
    sort_by: Option<String>,
    sort_order: Option<String>,
    search: Option<String>,
}

pub(crate) async fn list(
    State(app): State<App>,
    access: Access,
    Query(query): Query<Listing>,
) -> Result<Json<Value>> {
    let page = query.page.unwrap_or(1).max(1);
    let size = query.page_size.unwrap_or(50).clamp(1, 1000);
    let sort = match query.sort_by.as_deref() {
        Some("file_key") => "file_key",
        Some("file_size") => "file_size",
        Some("updated_at") => "updated_at",
        _ => "created_at",
    };
    let order = if query.sort_order.as_deref() == Some("asc") {
        "ASC"
    } else {
        "DESC"
    };
    let offset = (page - 1)
        .checked_mul(size)
        .ok_or_else(|| Error::bad("Invalid page"))?;
    let search = query
        .search
        .map(|text| format!("%{}%", text.to_lowercase()));
    let filter = "WHERE user_id = $1 AND (CAST($2 AS TEXT) IS NULL OR book_hash = $2)
                  AND (CAST($3 AS TEXT) IS NULL OR LOWER(file_key) LIKE $3)";
    let total = sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM files {filter}"))
        .bind(&access.user_id)
        .bind(&query.book_hash)
        .bind(&search)
        .fetch_one(&app.db)
        .await?;
    let sql = format!(
        "SELECT file_key, file_size, book_hash, replica_kind, replica_id, created_at, updated_at
         FROM files {filter} ORDER BY {sort} {order}, file_key LIMIT $4 OFFSET $5"
    );
    let rows = sqlx::query(&sql)
        .bind(&access.user_id)
        .bind(&query.book_hash)
        .bind(&search)
        .bind(size)
        .bind(offset)
        .fetch_all(&app.db)
        .await?;
    let files = rows
        .iter()
        .map(|row| {
            Ok::<_, sqlx::Error>(json!({
                "file_key": row.try_get::<String, _>("file_key")?,
                "file_size": row.try_get::<i64, _>("file_size")?,
                "book_hash": row.try_get::<Option<String>, _>("book_hash")?,
                "replica_kind": row.try_get::<Option<String>, _>("replica_kind")?,
                "replica_id": row.try_get::<Option<String>, _>("replica_id")?,
                "created_at": iso_now(row.try_get("created_at")?),
                "updated_at": iso_now(row.try_get("updated_at")?),
            }))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(Json(json!({
        "files": files, "total": total, "page": page,
        "pageSize": size, "totalPages": (total + size - 1) / size,
    })))
}

pub(crate) async fn stats(State(app): State<App>, access: Access) -> Result<Json<Value>> {
    let (used_bytes, file_count, quota): (i64, i64, i64) = sqlx::query_as(
        "SELECT CAST(COALESCE(SUM(files.file_size), 0) AS BIGINT), COUNT(files.file_key),
                users.quota_bytes
         FROM users LEFT JOIN files ON files.user_id = users.id
         WHERE users.id = $1 GROUP BY users.quota_bytes",
    )
    .bind(&access.user_id)
    .fetch_one(&app.db)
    .await?;
    Ok(Json(json!({
        "usedBytes": used_bytes,
        "quotaBytes": quota,
        "fileCount": file_count,
    })))
}

pub(crate) async fn delete(
    State(app): State<App>,
    access: Access,
    Query(query): Query<FileKey>,
) -> Result<Json<Value>> {
    if !owns(&access.user_id, &query.file_key) {
        return Err(missing());
    }
    tokio::spawn(delete_file(app, access.user_id, query.file_key))
        .await
        .map_err(Error::internal)??;
    Ok(Json(json!({ "message": "File deleted successfully" })))
}

async fn delete_file(app: App, user: String, key: String) -> Result<()> {
    let mut conn = app.db.begin().await?;
    lock_user(&mut conn, &user).await?;
    let object_id: String = sqlx::query_scalar(
        "DELETE FROM files WHERE user_id = $1 AND file_key = $2 RETURNING object_id",
    )
    .bind(user)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(missing)?;
    conn.commit().await?;
    remove_object(&app, &object_id).await;
    Ok(())
}

#[derive(Deserialize)]
pub(crate) struct Signed {
    ticket: String,
    signature: String,
}

fn verify(app: &App, query: &Signed, route: &str) -> Result<TransferTicket> {
    app.storage
        .verify_ticket(&query.ticket, &query.signature, route)
        .ok_or_else(|| Error::forbidden("Invalid or expired transfer ticket"))
}

pub(crate) async fn direct_upload(
    State(app): State<App>,
    Query(query): Query<Signed>,
    headers: HeaderMap,
    body: Body,
) -> Result<StatusCode> {
    let ticket = verify(&app, &query, "upload")?;
    let Transfer::Upload(upload) = ticket.transfer else {
        return Err(Error::forbidden("Invalid transfer operation"));
    };
    let permit = app.uploads.try_acquire(&ticket.user)?;
    let (available, _) = check_quota(
        &mut *app.db.acquire().await?,
        &ticket.user,
        &ticket.key,
        upload.file_size,
    )
    .await?;
    let content_length = headers.get(header::CONTENT_LENGTH);
    if let Some(length) = content_length {
        let length: u64 = length
            .to_str()
            .ok()
            .and_then(|value| value.parse().ok())
            .ok_or_else(|| Error::bad("Invalid Content-Length"))?;
        if length > available as u64 {
            return Err(quota_exceeded());
        }
        if length != upload.file_size as u64 {
            return Err(Error::bad("Upload length differs from signed file size"));
        }
    }
    let id = Uuid::new_v4();
    app.storage
        .store_limited(
            id,
            upload.file_size,
            available,
            body,
            app.upload_timeouts,
            content_length.is_none(),
        )
        .await
        .map_err(|error| match error.kind() {
            io::ErrorKind::FileTooLarge => quota_exceeded(),
            io::ErrorKind::InvalidData => Error::bad("Upload length differs from signed file size"),
            io::ErrorKind::TimedOut => Error(StatusCode::REQUEST_TIMEOUT, "Upload body timed out"),
            _ => error.into(),
        })?;
    // Finish publication and cleanup even if the request is cancelled after staging.
    tokio::spawn(async move {
        let _permit = permit;
        finish_upload(&app, &ticket.user, &ticket.key, id, &upload).await
    })
    .await
    .map_err(Error::internal)?
}

async fn finish_upload(
    app: &App,
    user: &str,
    key: &str,
    id: Uuid,
    upload: &Upload,
) -> Result<StatusCode> {
    let object_id = id.to_string();
    let result = prepare_upload(app, user, key, &object_id, upload).await;
    match result {
        Ok((conn, previous)) => {
            // On an ambiguous commit error keep the object: the DB might already
            // point at it. Old generations are removed once the commit succeeds.
            conn.commit().await?;
            if let Some(previous) = previous {
                remove_object(app, &previous).await;
            }
            Ok(StatusCode::OK)
        }
        Err(error) => {
            remove_object(app, &object_id).await;
            Err(error)
        }
    }
}

async fn prepare_upload(
    app: &App,
    user: &str,
    key: &str,
    id: &str,
    upload: &Upload,
) -> Result<(Transaction<'static, Any>, Option<String>)> {
    let mut conn = app.db.begin().await?;
    let clock = write_clock(&mut conn, user).await?;
    // Recheck after transfer under the account lock so parallel tickets cannot
    // commit more bytes than the account can store.
    check_quota(&mut conn, user, key, upload.file_size).await?;
    let book_content = upload.book_hash.is_some()
        && upload.replica_kind.is_none()
        && key
            .rsplit_once('.')
            .is_some_and(|(_, extension)| book_extension(&extension.to_ascii_lowercase()));
    let previous =
        sqlx::query_scalar("SELECT object_id FROM files WHERE user_id = $1 AND file_key = $2")
            .bind(user)
            .bind(key)
            .fetch_optional(&mut *conn)
            .await?;
    sqlx::query(
        "INSERT INTO files (user_id, file_key, object_id, book_hash, replica_kind, replica_id,
                            is_book, file_size, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (user_id, file_key) DO UPDATE SET object_id = excluded.object_id,
             book_hash = excluded.book_hash, replica_kind = excluded.replica_kind,
             replica_id = excluded.replica_id, is_book = excluded.is_book, file_size = excluded.file_size,
             updated_at = excluded.updated_at",
    )
    .bind(user)
    .bind(key)
    .bind(id)
    .bind(&upload.book_hash)
    .bind(&upload.replica_kind)
    .bind(&upload.replica_id)
    .bind(i64::from(book_content))
    .bind(upload.file_size)
    .bind(clock)
    .bind(clock)
    .execute(&mut *conn)
    .await?;
    if let Some(book_hash) = upload.book_hash.as_deref().filter(|_| book_content) {
        sync::mark_uploaded(&mut conn, user, book_hash, clock).await?;
    }
    Ok((conn, previous))
}

pub(crate) async fn direct_download(
    State(app): State<App>,
    Query(query): Query<Signed>,
) -> Result<Response> {
    let ticket = verify(&app, &query, "download")?;
    let mut conn = app.db.begin().await?;
    // Keep this generation available until we have opened its file descriptor.
    lock_user(&mut conn, &ticket.user).await?;
    let row =
        sqlx::query("SELECT object_id, file_size FROM files WHERE user_id = $1 AND file_key = $2")
            .bind(ticket.user)
            .bind(ticket.key)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(missing)?;
    let id = Uuid::parse_str(row.try_get("object_id")?).map_err(Error::internal)?;
    let size: i64 = row.try_get("file_size")?;
    let body = app.storage.open(id).await.map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            missing()
        } else {
            error.into()
        }
    })?;
    conn.commit().await?;
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, "attachment".to_owned()),
            (header::CACHE_CONTROL, "private, no-store".to_owned()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        body,
    )
        .into_response())
}

async fn remove_object(app: &App, id: &str) {
    match Uuid::parse_str(id) {
        Ok(id) => {
            if let Err(error) = app.storage.remove(id).await {
                Error::internal(error);
            }
        }
        Err(error) => {
            Error::internal(error);
        }
    }
}

fn missing() -> Error {
    Error(StatusCode::NOT_FOUND, "File not found")
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    #[tokio::test]
    async fn signed_ticket_binds_the_operation_and_expires() {
        let directory = tempfile::tempdir().unwrap();
        let storage =
            LocalSignedStorage::new(directory.path().into(), "https://cloud.test", vec![1; 32])
                .await
                .unwrap();
        let mut ticket = TransferTicket::new(
            "user",
            "user/Readest/Books/hash/hash.epub".into(),
            Transfer::Download,
        );
        let now = now_ms() / 1000;
        assert!((now + 1799..=now + 1800).contains(&ticket.expires_at));
        let resolve = |ticket: &TransferTicket| {
            let url = Url::parse(&storage.signed_url(ticket)).unwrap();
            url.query_pairs().into_owned().collect::<BTreeMap<_, _>>()
        };
        let valid = resolve(&ticket);
        assert!(storage
            .verify_ticket(&valid["ticket"], &valid["signature"], "download")
            .is_some());
        assert!(storage
            .verify_ticket(&valid["ticket"], &valid["signature"], "upload")
            .is_none());
        ticket.expires_at = now;
        let expired = resolve(&ticket);
        assert!(storage
            .verify_ticket(&expired["ticket"], &expired["signature"], "download")
            .is_none());
    }
}
