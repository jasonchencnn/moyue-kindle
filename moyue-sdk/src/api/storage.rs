//! Presigned file transfer and quota queries.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::path::Path;

use inkread_core::cloud::{derive_file_key_s3, select_book_file, url_encode, StorageFileRecord};
use inkread_core::{
    hash::partial_md5,
    sync::{DbBook, HttpRequest},
};
use serde::{Deserialize, Serialize};

use super::{
    auth::active_session,
    library::{book_extension, live_book, validate_hash, verify_hash},
};
use crate::http::{bearer, check_status, json_post, json_response};
use crate::{db, lock, Sdk, SdkError, SdkResult};

/// Current quota and usage in bytes.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StorageQuota {
    /// Bytes currently stored in the account.
    #[serde(alias = "usedBytes", alias = "used_bytes")]
    pub usage: u64,
    /// Account quota in bytes.
    #[serde(alias = "quotaBytes", alias = "quota_bytes")]
    pub quota: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UploadRequest<'a> {
    file_name: &'a str,
    file_size: u64,
    book_hash: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadTicket {
    upload_url: String,
    file_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadTicket {
    download_url: String,
}

const MAX_COVER_BYTES: u64 = 8 * 1024 * 1024;

/// Primary book and optional original cover on the account's cloud shelf.
#[derive(Debug, Serialize)]
pub struct CloudBookFiles {
    /// Key of the actual stored book, including legacy filename variants.
    pub file_key: String,
    /// Key of the cover sidecar, if present.
    pub cover_key: Option<String>,
    /// Keys of primary book binaries and cover sidecars associated with this book.
    pub keys: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilePage {
    files: Vec<StorageFileRecord>,
    total_pages: usize,
}

/// List the account's downloadable books by hash using the authoritative storage index.
pub fn storage_list_books(sdk: &Sdk) -> SdkResult<BTreeMap<String, CloudBookFiles>> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let token = &session.token.access_token;
    let mut grouped = BTreeMap::<String, Vec<StorageFileRecord>>::new();
    let mut page = 1;
    loop {
        let request = HttpRequest::new(
            "GET",
            format!(
                "{}/storage/list?page={page}&pageSize=1000",
                sdk.config.api_base
            ),
        );
        let result: FilePage = json_response(sdk.http.send(bearer(request, token))?)?;
        for file in result.files {
            let hash = file.book_hash.as_deref().or_else(|| {
                let (_, relative) = file.file_key.split_once('/')?;
                relative
                    .strip_prefix("Readest/Books/")?
                    .split_once('/')
                    .map(|(hash, _)| hash)
            });
            if let Some(hash) = hash.filter(|hash| validate_hash(hash).is_ok()) {
                grouped.entry(hash.to_owned()).or_default().push(file);
            }
        }
        if page >= result.total_pages {
            break;
        }
        page += 1;
    }
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    tx.execute("DELETE FROM book_cloud_files", [])?;
    let mut books = BTreeMap::new();
    for (hash, files) in grouped {
        let book = db::book(&tx, &hash)?.map(|(book, _)| book);
        if book.as_ref().is_some_and(|book| book.deleted_at.is_some()) {
            continue;
        }
        let format = book.as_ref().map(|book| book.format.as_str());
        if let Some(primary) = select_book_file(&files, format) {
            if book.is_none() {
                let name = primary.file_key.rsplit('/').next().unwrap_or(&hash);
                if let Some((title, extension)) = name.rsplit_once('.') {
                    // Older clients can upload the object before creating its metadata row.
                    db::put_book(
                        &tx,
                        &DbBook {
                            book_hash: hash.clone(),
                            title: title.to_owned(),
                            source_title: Some(name.to_owned()),
                            format: extension.to_ascii_uppercase(),
                            ..DbBook::default()
                        },
                        false,
                    )?;
                }
            }
            db::set_book_file_key(&tx, &hash, &primary.file_key)?;
            let mut candidates = files.iter().filter(|file| is_cover(file));
            let cover_key = candidates
                .find(|file| file.file_key.ends_with("/cover.png"))
                .or_else(|| files.iter().find(|file| is_cover(file)))
                .map(|file| file.file_key.clone());
            books.insert(
                hash,
                CloudBookFiles {
                    file_key: primary.file_key.clone(),
                    cover_key,
                    keys: files
                        .iter()
                        .filter(|file| {
                            is_cover(file)
                                || select_book_file(std::slice::from_ref(file), None).is_some()
                        })
                        .map(|file| file.file_key.clone())
                        .collect(),
                },
            );
        }
    }
    tx.commit()?;
    Ok(books)
}

fn is_cover(file: &StorageFileRecord) -> bool {
    file.replica_kind.is_none()
        && file.replica_id.is_none()
        && file.file_key.rsplit('/').next().is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                "cover.png" | "cover.jpg" | "cover.jpeg" | "cover.gif" | "cover.webp"
            )
        })
}

fn cover_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [137, b'P', b'N', b'G', ..] => Some("png"),
        [255, 216, 255, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

/// Upload the original cover as a standard cover sidecar when available.
pub fn storage_upload_cover(sdk: &Sdk, book_hash: String) -> SdkResult<()> {
    validate_hash(&book_hash)?;
    let Some(bytes) = local_cover(sdk, &book_hash)? else {
        return Ok(());
    };
    let Some(ext) = cover_extension(&bytes) else {
        return Ok(());
    };
    if bytes.len() as u64 > MAX_COVER_BYTES {
        return Ok(());
    }
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let name = format!("Readest/Books/{book_hash}/cover.{ext}");
    let mut file = tempfile::tempfile()?;
    file.write_all(&bytes)?;
    file.rewind()?;
    upload_file(
        sdk,
        &session.token.access_token,
        &name,
        &book_hash,
        file,
        bytes.len() as u64,
    )?;
    Ok(())
}

fn local_cover(sdk: &Sdk, book_hash: &str) -> SdkResult<Option<Vec<u8>>> {
    let path = {
        let connection = lock(&sdk.db)?;
        db::book_path(&connection, book_hash)?
    };
    Ok(path
        .as_deref()
        .and_then(|path| crate::extract_book_cover(Path::new(path))))
}

/// Return the original local cover, or read a cloud cover sidecar when available.
pub fn storage_book_cover(
    sdk: &Sdk,
    book_hash: String,
    cover_key: Option<String>,
) -> SdkResult<Option<Vec<u8>>> {
    validate_hash(&book_hash)?;
    if let Some(cover) = local_cover(sdk, &book_hash)? {
        return Ok(Some(cover));
    }
    let Some(key) = cover_key else {
        return Ok(None);
    };
    let ticket = {
        let _cloud = lock(&sdk.cloud)?;
        let session = active_session(sdk)?;
        download_ticket(sdk, &session.token.access_token, &key)?
    };
    let mut response = sdk.http.download(&ticket.download_url)?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(MAX_COVER_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(
        (bytes.len() as u64 <= MAX_COVER_BYTES && cover_extension(&bytes).is_some())
            .then_some(bytes),
    )
}

/// Remove one stored book object or cover sidecar from the current account.
pub fn storage_delete_file(sdk: &Sdk, file_key: String) -> SdkResult<()> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let request = HttpRequest::new(
        "DELETE",
        format!(
            "{}/storage/delete?fileKey={}",
            sdk.config.api_base,
            url_encode(&file_key)
        ),
    );
    let response = sdk
        .http
        .send(bearer(request, &session.token.access_token))?;
    if response.status != 404 {
        check_status(response.status)?;
    }
    let connection = lock(&sdk.db)?;
    connection.execute(
        "DELETE FROM book_cloud_files WHERE file_key=?1",
        [&file_key],
    )?;
    Ok(())
}

fn download_ticket(sdk: &Sdk, token: &str, key: &str) -> SdkResult<DownloadTicket> {
    let request = HttpRequest::new(
        "GET",
        format!(
            "{}/storage/download?fileKey={}",
            sdk.config.api_base,
            url_encode(key)
        ),
    );
    json_response(sdk.http.send(bearer(request, token))?)
}

/// Upload an imported book and return the cloud file key.
pub fn storage_upload_book(sdk: &Sdk, book_hash: String) -> SdkResult<String> {
    validate_hash(&book_hash)?;
    let _cloud = lock(&sdk.cloud)?;
    let (book, path) = {
        let connection = lock(&sdk.db)?;
        (
            live_book(&connection, &book_hash)?,
            db::book_path(&connection, &book_hash)?
                .ok_or_else(|| SdkError::NotFound("book has no local file".into()))?,
        )
    };
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size == 0 || partial_md5(&mut file)? != book_hash {
        return Err(SdkError::Data(
            "local book file does not match its registered hash".into(),
        ));
    }
    file.rewind()?;
    let session = active_session(sdk)?;
    let name = derive_file_key_s3("", &book_hash, &book.format);
    let key = upload_file(
        sdk,
        &session.token.access_token,
        &name,
        &book_hash,
        file,
        size,
    )?;
    let connection = lock(&sdk.db)?;
    db::set_book_file_key(&connection, &book_hash, &key)?;
    Ok(key)
}

fn upload_file(
    sdk: &Sdk,
    token: &str,
    name: &str,
    book_hash: &str,
    file: File,
    size: u64,
) -> SdkResult<String> {
    let request = json_post(
        format!("{}/storage/upload", sdk.config.api_base),
        &UploadRequest {
            file_name: name,
            file_size: size,
            book_hash,
        },
    )?;
    let ticket: UploadTicket = json_response(sdk.http.send(bearer(request, token))?)?;
    sdk.http.upload(&ticket.upload_url, file, size)?;
    Ok(ticket.file_key)
}

/// Download and verify a cloud book into the managed library, then attach it to its entry.
/// Supply the exact key for files stored under a nonstandard name.
pub fn storage_download_book(
    sdk: &Sdk,
    book_hash: String,
    file_key: Option<String>,
) -> SdkResult<String> {
    validate_hash(&book_hash)?;
    let _cloud = lock(&sdk.cloud)?;
    let (book, mut key) = {
        let connection = lock(&sdk.db)?;
        (
            live_book(&connection, &book_hash)?,
            file_key.or(db::book_file_key(&connection, &book_hash)?),
        )
    };
    let extension = key
        .as_deref()
        .and_then(|key| key.rsplit('/').next())
        .and_then(|name| book_extension(Path::new(name)).ok())
        .unwrap_or_else(|| book.format.to_ascii_lowercase());
    let temporary = if sdk.library.verified_copy(&book_hash, &extension)?.is_some() {
        None
    } else {
        let session = active_session(sdk)?;
        let key = key
            .get_or_insert_with(|| derive_file_key_s3(&session.user_id, &book_hash, &book.format));
        let ticket = download_ticket(sdk, &session.token.access_token, key)?;
        let mut response = sdk.http.download(&ticket.download_url)?;
        let mut temporary = sdk.library.temporary()?;
        io::copy(
            &mut response.body_mut().as_reader(),
            temporary.as_file_mut(),
        )?;
        verify_hash(temporary.as_file_mut(), &book_hash)?;
        Some(temporary)
    };
    let mut connection = lock(&sdk.db)?;
    let tx = db::write(&mut connection)?;
    live_book(&tx, &book_hash)?;
    let destination = match sdk.library.verified_copy(&book_hash, &extension)? {
        Some(path) => path,
        None => sdk.library.publish(
            temporary.ok_or_else(|| SdkError::NotFound("managed book file disappeared".into()))?,
            &book_hash,
            &extension,
        )?,
    };
    db::set_book_path(&tx, &book_hash, &destination)?;
    if let Some(key) = key {
        db::set_book_file_key(&tx, &book_hash, &key)?;
    }
    tx.commit()?;
    Ok(destination)
}

/// Query the cloud storage statistics endpoint for the account's live usage and quota.
pub fn storage_quota(sdk: &Sdk) -> SdkResult<StorageQuota> {
    let _cloud = lock(&sdk.cloud)?;
    let session = active_session(sdk)?;
    let request = HttpRequest::new("GET", format!("{}/storage/stats", sdk.config.api_base));
    json_response(
        sdk.http
            .send(bearer(request, &session.token.access_token))?,
    )
}
