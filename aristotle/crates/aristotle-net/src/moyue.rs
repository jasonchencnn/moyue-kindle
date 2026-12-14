// SPDX-License-Identifier: AGPL-3.0-or-later
//! Account and file transport for the primary Moyue Cloud library.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{self, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use inkread_core::cloud::{derive_file_key_s3, filter_and_sort_cloud_books, CloudBook, CloudError};
use inkread_core::sync::{
    build_password_login_request, parse_token_response, refresh, DbBook, DbBookConfig, HttpRequest,
    HttpResponse, HttpTransport, Session, SessionStore, SyncClient, SyncConfig, SyncError,
    SyncPushRequest, TokenError, DEFAULT_EXPIRY_MARGIN_MS,
};
use serde::{Deserialize, Serialize};

use crate::cloud::{download_book, DownloadError};
use crate::http::{Client, Error, Timeouts};
use crate::{endpoint, Policy, ReadestTransport, Url};

/// The account service's default origin.
pub const ORIGIN: &str = match option_env!("MOYUE_CLOUD_ORIGIN") {
    Some(origin) => origin,
    None => "https://me.chen-cn.top",
};

/// The configured origin, with a runtime override for device launches.
pub fn origin() -> String {
    std::env::var("MOYUE_CLOUD_ORIGIN")
        .unwrap_or_else(|_| ORIGIN.to_owned())
        .trim_end_matches('/')
        .to_owned()
}

/// Connection settings for the Moyue account, independent of Readest.
pub fn config() -> SyncConfig {
    let origin = origin();
    SyncConfig {
        api_base: format!("{origin}/api"),
        supabase_url: origin,
        supabase_anon_key: String::new(),
    }
}

/// A user-facing class of failure, without credentials or signed URLs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// No account is signed in.
    NotSignedIn,
    /// Credentials or the stored session are invalid.
    Auth,
    /// The email address is already registered.
    AlreadyRegistered,
    /// The email address or password failed validation.
    InvalidCredentials,
    /// The device code expired or was already used.
    PairExpired,
    /// The storage quota was exceeded.
    Quota,
    /// The indexed file is missing or no longer matches its hash.
    File,
    /// The service could not complete the request.
    Network,
}

impl From<inkread_core::sync::SyncError> for Failure {
    fn from(error: inkread_core::sync::SyncError) -> Self {
        use inkread_core::sync::SyncErrorKind::*;
        if matches!(error, SyncError::NotAuthenticated) {
            return Self::NotSignedIn;
        }
        match error.kind() {
            AuthExpired | AuthFailed => Self::Auth,
            _ => Self::Network,
        }
    }
}

/// Storage reported by Moyue Cloud, in bytes.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub used_bytes: u64,
    pub quota_bytes: u64,
    #[serde(default)]
    pub file_count: u64,
}

/// Persisted `book_hash <-> local_path` mapping for on-demand Moyue Cloud downloads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookPathMap {
    entries: BTreeMap<String, PathBuf>,
}

impl BookPathMap {
    /// Load the mapping from `path`, returning an empty map when absent or corrupt.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Persist the mapping atomically to `path`.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, path)
    }

    /// Record a verified `book_hash -> local_path` entry.
    pub fn record(&mut self, book_hash: impl Into<String>, path: impl Into<PathBuf>) {
        self.entries.insert(book_hash.into(), path.into());
    }

    /// Every recorded book hash.
    pub fn hashes(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Look up the local file path recorded for `book_hash`.
    pub fn path_of(&self, book_hash: &str) -> Option<&Path> {
        self.entries.get(book_hash).map(PathBuf::as_path)
    }

    /// Reverse-lookup the `book_hash` recorded for `path`.
    pub fn hash_of(&self, path: &Path) -> Option<&str> {
        self.entries
            .iter()
            .find_map(|(hash, stored)| (stored == path).then_some(hash.as_str()))
    }

    /// Remove a mapping entry when a local copy is deleted.
    pub fn remove(&mut self, book_hash: &str) -> Option<PathBuf> {
        self.entries.remove(book_hash)
    }

    /// All hashes whose mapped file currently exists on disk.
    pub fn existing_hashes(&self) -> HashSet<String> {
        self.entries
            .iter()
            .filter(|(_, path)| path.is_file())
            .map(|(hash, _)| hash.clone())
            .collect()
    }
}

/// An eight-character device code and its private polling credential.
#[derive(Clone, Deserialize)]
pub struct Pairing {
    pub pair_code: String,
    pub expires_in: u32,
    poll_token: String,
}

impl std::fmt::Debug for Pairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pairing")
            .field("pair_code", &self.pair_code)
            .field("expires_in", &self.expires_in)
            .field("poll_token", &"[REDACTED]")
            .finish()
    }
}

/// An account authenticated by a paired device.
pub struct PairedAccount {
    pub email: String,
    pub session: Session,
}

/// One account's book and progress operations.
pub struct MoyueClient {
    sync: SyncClient<ReadestTransport>,
    config: SyncConfig,
    policy: Policy,
}

impl MoyueClient {
    /// Use the same rotating session for API and storage requests.
    pub fn new(config: SyncConfig, policy: Policy, session: SessionStore) -> Self {
        let sync = SyncClient::with_session_store(
            ReadestTransport::new(policy.clone()),
            config.clone(),
            session,
        );
        Self {
            sync,
            config,
            policy,
        }
    }

    /// Sign in with email and password and install the resulting session.
    pub fn login(&self, email: &str, password: &str) -> Result<Session, Failure> {
        let request = build_password_login_request(&self.config, email, password)
            .map_err(|_| Failure::Network)?;
        let response = self.send(request)?;
        let session = self.parse_session(&response)?;
        self.sync.set_session(Some(session.clone()));
        Ok(session)
    }

    /// Create a new Moyue Cloud account and install the resulting session.
    pub fn register(&self, email: &str, password: &str) -> Result<Session, Failure> {
        let url = format!("{}/auth/v1/signup", self.config.supabase_url);
        let mut request = Self::json_post(
            url,
            serde_json::json!({
                "email": email.trim(),
                "password": password,
            }),
        );
        if !self.config.supabase_anon_key.is_empty() {
            request = request.with_header("apikey", &self.config.supabase_anon_key);
        }
        let response = self.send(request)?;
        match response.status {
            200 | 201 => {
                let normalized = HttpResponse {
                    status: 200,
                    headers: response.headers,
                    body: response.body,
                };
                let session = self.parse_session(&normalized)?;
                self.sync.set_session(Some(session.clone()));
                Ok(session)
            }
            409 => Err(Failure::AlreadyRegistered),
            400 | 422 => Err(Failure::InvalidCredentials),
            401 | 403 => Err(Failure::Auth),
            _ => Err(Failure::Network),
        }
    }

    /// Rotate the current refresh token and persist the updated session in the store.
    pub fn refresh(&self) -> Result<Session, Failure> {
        let store = self.sync.session_store();
        let generation = store.generation();
        if store.current().is_none() {
            return Err(Failure::NotSignedIn);
        }
        let transport = ReadestTransport::new(self.policy.clone());
        let mut rotate = |token: &str| refresh(&transport, &self.config, token, self.sync.now_ms());
        store
            .refreshed_token(generation, &mut rotate)
            .map_err(Self::token_failure)?;
        store.current().ok_or(Failure::Auth)
    }

    /// Clear the local session and revoke this device's refresh session.
    pub fn logout(&self) -> Result<(), Failure> {
        let session = self.sync.session();
        self.sync.set_session(None);
        let Some(session) = session else {
            return Ok(());
        };
        let url = format!("{}/auth/v1/logout?scope=local", self.config.supabase_url);
        let response = self.send(
            Self::json_post(
                url,
                serde_json::json!({ "refresh_token": session.refresh_token }),
            )
            .with_header("Authorization", format!("Bearer {}", session.access_token)),
        )?;
        match response.status {
            200..=299 => Ok(()),
            // The server accepts revocation using the refresh token alone when
            // the saved access token has already expired.
            401 | 403 => {
                let response = self.send(Self::json_post(
                    format!("{}/auth/v1/logout?scope=local", self.config.supabase_url),
                    serde_json::json!({ "refresh_token": session.refresh_token }),
                ))?;
                match response.status {
                    200..=299 | 401 | 403 => Ok(()),
                    _ => Err(Failure::Network),
                }
            }
            _ => Err(Failure::Network),
        }
    }

    /// Start device pairing. The user confirms this code from a signed-in client.
    pub fn start_pairing(&self) -> Result<Pairing, Failure> {
        let response = self.send(Self::json_post(
            format!("{}/device/pair/start", self.config.api_base),
            serde_json::json!({ "device_name": "Kindle", "device_model": "Oasis 2" }),
        ))?;
        let pairing: Pairing = Self::json(&response)?;
        let valid_code = pairing.pair_code.as_bytes();
        if valid_code.len() != 9
            || valid_code[4] != b'-'
            || !valid_code
                .iter()
                .enumerate()
                .all(|(i, b)| i == 4 || b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(b))
            || pairing.poll_token.is_empty()
            || pairing.expires_in == 0
        {
            return Err(Failure::Network);
        }
        Ok(pairing)
    }

    /// Return the paired account once confirmed, or `None` while awaiting confirmation.
    pub fn poll_pairing(&self, pairing: &Pairing) -> Result<Option<PairedAccount>, Failure> {
        let response = self.send(Self::json_post(
            format!("{}/device/pair/poll", self.config.api_base),
            serde_json::json!({ "poll_token": pairing.poll_token }),
        ))?;
        match response.status {
            202 => Ok(None),
            410 => Err(Failure::PairExpired),
            _ => {
                #[derive(Deserialize)]
                struct Identity {
                    user: User,
                }
                #[derive(Deserialize)]
                struct User {
                    email: String,
                }
                let session = self.parse_session(&response)?;
                let identity: Identity = Self::json(&response)?;
                if identity.user.email.trim().is_empty() {
                    return Err(Failure::Network);
                }
                self.sync.set_session(Some(session.clone()));
                Ok(Some(PairedAccount {
                    email: identity.user.email,
                    session,
                }))
            }
        }
    }

    /// Fetch the uploaded books and identify files already in the local index.
    pub fn list(
        &self,
        local: &HashSet<String>,
    ) -> Result<(Vec<CloudBook>, Option<String>), Failure> {
        let books = self.sync.pull_all_books(0, 100)?;
        let user = books
            .iter()
            .find_map(|row| row.user_id.as_deref().filter(|id| !id.trim().is_empty()));
        let shelf =
            filter_and_sort_cloud_books(&books, user, local).map_err(|_| Failure::Network)?;
        Ok((shelf, user.map(str::to_owned)))
    }

    /// Read current storage usage and its server-defined limit.
    pub fn quota(&self) -> Result<Quota, Failure> {
        let response = self.authorized(HttpRequest::new(
            "GET",
            format!("{}/storage/quota", self.config.api_base),
        ))?;
        Self::json(&response)
    }

    /// Stream an exact-hash book to the library. The caller admits the returned
    /// path to its persisted library index, keyed by the verified book hash.
    #[allow(clippy::too_many_arguments)]
    pub fn download(
        &self,
        user: &str,
        book: &CloudBook,
        dir: &Path,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<PathBuf, DownloadError> {
        let token = self.sync.ensure_token().map_err(CloudError::Sync)?;
        download_book(
            self.policy.clone(),
            &self.config.api_base,
            &token,
            user,
            book,
            dir,
            limit,
            cancel,
            progress,
        )
    }

    /// Download `book` on demand into `dir` and record its `book_hash <-> local_path` mapping.
    #[allow(clippy::too_many_arguments)]
    pub fn download_and_map(
        &self,
        user: &str,
        book: &CloudBook,
        dir: &Path,
        map: &mut BookPathMap,
        limit: u64,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<PathBuf, DownloadError> {
        if let Some(existing) = map.path_of(&book.book_hash) {
            if existing.is_file() {
                return Ok(existing.to_path_buf());
            }
        }
        let path = self.download(user, book, dir, limit, cancel, progress)?;
        map.record(book.book_hash.clone(), path.clone());
        Ok(path)
    }

    fn json_post(url: String, data: serde_json::Value) -> HttpRequest {
        HttpRequest::new("POST", url)
            .with_header("Content-Type", "application/json")
            .with_body(data.to_string().into_bytes())
    }

    fn is_quota_error(response: &HttpResponse) -> bool {
        response.status == 507
            || (response.status == 403
                && std::str::from_utf8(&response.body)
                    .is_ok_and(|body| body.to_ascii_lowercase().contains("quota")))
    }

    fn send(&self, request: HttpRequest) -> Result<HttpResponse, Failure> {
        if !Url::parse(&request.url).is_ok_and(|url| endpoint::is_allowed(&url)) {
            return Err(Failure::Network);
        }
        ReadestTransport::with_timeout_and_limit(self.policy.clone(), 15, 8192)
            .send(request)
            .map_err(|_| Failure::Network)
    }

    fn authorized(&self, request: HttpRequest) -> Result<HttpResponse, Failure> {
        let store = self.sync.session_store();
        let transport = ReadestTransport::new(self.policy.clone());
        let mut rotate = |token: &str| refresh(&transport, &self.config, token, self.sync.now_ms());
        let (token, generation) = store
            .access_token_with_generation(self.sync.now_ms(), DEFAULT_EXPIRY_MARGIN_MS, &mut rotate)
            .map_err(Self::token_failure)?;
        let response = self.send(
            request
                .clone()
                .with_header("Authorization", format!("Bearer {token}")),
        )?;
        let auth_rejected =
            response.status == 401 || (response.status == 403 && !Self::is_quota_error(&response));
        if !auth_rejected {
            return Ok(response);
        }
        let token = store
            .refreshed_token(generation, &mut rotate)
            .map_err(Self::token_failure)?;
        self.send(request.with_header("Authorization", format!("Bearer {token}")))
    }

    fn token_failure(error: TokenError) -> Failure {
        match error {
            TokenError::NotAuthenticated => Failure::NotSignedIn,
            TokenError::Auth(error) => SyncError::from(error).into(),
        }
    }

    fn json<T: serde::de::DeserializeOwned>(response: &HttpResponse) -> Result<T, Failure> {
        match response.status {
            200 => serde_json::from_slice(&response.body).map_err(|_| Failure::Network),
            401 | 403 => Err(Failure::Auth),
            _ => Err(Failure::Network),
        }
    }

    fn parse_session(&self, response: &HttpResponse) -> Result<Session, Failure> {
        let session = parse_token_response(response, self.sync.now_ms())
            .map_err(|e| Failure::from(SyncError::from(e)))?;
        if session.access_token.is_empty() || session.refresh_token.is_empty() {
            return Err(Failure::Network);
        }
        Ok(session)
    }

    /// Upload the exact indexed bytes, then publish metadata, then progress.
    /// A retry uses the same file key. Missing local progress leaves remote progress intact.
    pub fn push(
        &self,
        book: DbBook,
        path: Option<&Path>,
        progress: Option<DbBookConfig>,
    ) -> Result<(), Failure> {
        if let Some(path) = path {
            self.upload(&book, path)?;
            self.sync.push(
                SyncPushRequest {
                    books: vec![book],
                    ..SyncPushRequest::default()
                },
                None,
            )?;
        }
        if let Some(progress) = progress {
            // A standalone config also carries the fraction for an exact-hash TXT replica.
            self.sync.push(
                SyncPushRequest {
                    configs: vec![progress],
                    ..SyncPushRequest::default()
                },
                None,
            )?;
        }
        Ok(())
    }

    /// Pull progress for the exact file hash.
    pub fn pull(&self, hash: &str) -> Result<Option<DbBookConfig>, Failure> {
        let response = self
            .sync
            .pull_internal(Some("configs"), 0, Some(1), Some(hash))?;
        Ok(response
            .configs
            .into_iter()
            .find(|cfg| cfg.book_hash == hash && cfg.deleted_at.is_none()))
    }

    fn upload(&self, book: &DbBook, path: &Path) -> Result<(), Failure> {
        let mut file = File::open(path).map_err(|_| Failure::File)?;
        let size = file.metadata().map_err(|_| Failure::File)?.len();
        if size == 0
            || inkread_core::hash::partial_md5(&mut file).map_err(|_| Failure::File)?
                != book.book_hash
        {
            return Err(Failure::File);
        }
        file.rewind().map_err(|_| Failure::File)?;
        let url = format!("{}/storage/upload", self.config.api_base);
        let payload = serde_json::json!({
            "fileName": derive_file_key_s3("", &book.book_hash, &book.format),
            "fileSize": size,
            "bookHash": book.book_hash,
        });
        let response = self.authorized(Self::json_post(url.clone(), payload))?;
        if Self::is_quota_error(&response) {
            return Err(Failure::Quota);
        }
        #[derive(Deserialize)]
        struct Ticket {
            #[serde(rename = "uploadUrl")]
            upload_url: String,
        }
        let ticket: Ticket = Self::json(&response)?;
        let ticket_url = Url::parse(&url).map_err(|_| Failure::Network)?;
        let signed = Url::parse(&ticket.upload_url)
            .ok()
            .filter(|url| endpoint::is_allowed(url) && url.same_origin(&ticket_url))
            .ok_or(Failure::Network)?;
        let upload = Client::shared(
            self.policy.clone(),
            Timeouts {
                connect: Duration::from_secs(15),
                response: Duration::from_secs(300),
                body: Duration::from_secs(15),
            },
        );
        upload
            .put_file(&signed, file, size)
            .map_err(|error| match error {
                Error::Status(403, _) => Failure::Quota,
                _ => Failure::Network,
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testserver::{Reply, Server};
    use inkread_core::sync::Session;
    use std::io::Cursor;

    fn test_client(server: &Server) -> MoyueClient {
        let config = SyncConfig {
            api_base: server.url("/api").to_string(),
            supabase_url: server.url("/").to_string().trim_end_matches('/').into(),
            supabase_anon_key: String::new(),
        };
        let session =
            SessionStore::with_session(Some(Session::new("moyue-token", "refresh", i64::MAX)));
        MoyueClient::new(config, Policy::open(), session)
    }

    #[test]
    fn quota_is_read_from_the_authenticated_storage_endpoint() {
        let server = Server::start(|req| {
            assert_eq!(req.path, "/api/storage/quota");
            assert_eq!(req.header("authorization"), Some("Bearer moyue-token"));
            Reply::text(
                200,
                r#"{"usedBytes":1024,"quotaBytes":104857600,"fileCount":1}"#,
            )
        });
        let quota = test_client(&server).quota().unwrap();
        assert_eq!((quota.used_bytes, quota.quota_bytes), (1024, 104857600));
    }

    fn fixture() -> (std::path::PathBuf, DbBook, Vec<u8>) {
        let bytes = b"Exact original file from a different bookshelf.\n".repeat(2048);
        let seq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("aristotle-moyue-{seq}.txt"));
        std::fs::write(&path, &bytes).unwrap();
        let book = DbBook {
            book_hash: inkread_core::hash::partial_md5(&mut Cursor::new(&bytes)).unwrap(),
            format: "TXT".into(),
            title: "Fixture".into(),
            ..DbBook::default()
        };
        (path, book, bytes)
    }

    #[test]
    fn signed_upload_commits_exact_bytes_then_metadata_then_txt_progress() {
        let server = Server::start(|req| match req.path.as_str() {
            "/api/storage/upload" => Reply::text(
                200,
                &format!(
                    r#"{{"uploadUrl":"http://{}/signed?ticket=redacted"}}"#,
                    req.header("host").unwrap(),
                ),
            ),
            "/signed?ticket=redacted" => Reply::text(200, ""),
            "/api/sync" => Reply::text(200, "{}"),
            _ => Reply::text(404, ""),
        });
        let (path, book, bytes) = fixture();
        let progress = DbBookConfig {
            book_hash: book.book_hash.clone(),
            progress: Some("[4200,10000]".into()),
            ..DbBookConfig::default()
        };
        let result = test_client(&server).push(book.clone(), Some(&path), Some(progress));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(result, Ok(()));
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 4);
        let ticket: serde_json::Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(
            requests[0].header("authorization"),
            Some("Bearer moyue-token")
        );
        assert_eq!(
            ticket["fileName"],
            derive_file_key_s3("", &book.book_hash, "TXT")
        );
        assert_eq!(ticket["fileSize"], bytes.len());
        assert_eq!(ticket["bookHash"], book.book_hash);
        assert_eq!(requests[1].method, "PUT");
        assert_eq!(requests[1].header("authorization"), None);
        assert_eq!(requests[1].body, bytes);
        let metadata: serde_json::Value = serde_json::from_slice(&requests[2].body).unwrap();
        assert_eq!(metadata["books"][0]["hash"], book.book_hash);
        let config: serde_json::Value = serde_json::from_slice(&requests[3].body).unwrap();
        assert_eq!(config["configs"][0]["bookHash"], book.book_hash);
        assert_eq!(
            config["configs"][0]["progress"],
            serde_json::json!([4200, 10000])
        );
    }

    #[test]
    fn missing_or_rejected_file_never_publishes_progress_or_metadata() {
        let server = Server::start(|_| Reply::text(403, "quota"));
        let (path, book, _) = fixture();
        let client = test_client(&server);
        let config = DbBookConfig {
            book_hash: book.book_hash.clone(),
            ..DbBookConfig::default()
        };
        assert_eq!(
            client.push(book.clone(), Some(&path), Some(config.clone())),
            Err(Failure::Quota)
        );
        std::fs::write(&path, b"replacement").unwrap();
        assert_eq!(
            client.push(book, Some(&path), Some(config)),
            Err(Failure::File)
        );
        std::fs::remove_file(path).unwrap();
        assert_eq!(server.hits("/api/storage/upload"), 1);
        assert_eq!(server.hits("/api/sync"), 0);
    }

    #[test]
    fn progress_only_uses_the_sync_endpoint_and_pulls_exact_hash() {
        let server = Server::start(|req| {
            if req.method == "GET" {
                Reply::text(
                    200,
                    r#"{"configs":[{"book_hash":"other"},{"book_hash":"selected","progress":[4,10]}]}"#,
                )
            } else {
                Reply::text(200, "{}")
            }
        });
        let client = test_client(&server);
        let book = DbBook {
            book_hash: "selected".into(),
            ..DbBook::default()
        };
        let progress = DbBookConfig {
            book_hash: book.book_hash.clone(),
            progress: Some("[4,10]".into()),
            ..DbBookConfig::default()
        };
        assert_eq!(client.push(book, None, Some(progress)), Ok(()));
        assert_eq!(
            client
                .pull("selected")
                .unwrap()
                .unwrap()
                .to_model()
                .progress,
            Some((4, 10))
        );
        assert_eq!(server.hits("/api/storage/upload"), 0);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests[0].path, "/api/sync");
        assert!(requests[1].path.starts_with("/api/sync?"));
        assert!(requests[1].path.contains("type=configs"));
        assert!(requests[1].path.contains("selected"));
    }

    #[test]
    fn upload_refuses_a_ticket_on_a_different_origin() {
        let target = Server::start(|_| Reply::text(200, ""));
        let signed = target.url("/unexpected").to_string();
        let server =
            Server::start(move |_| Reply::text(200, &format!(r#"{{"uploadUrl":"{signed}"}}"#)));
        let (path, book, _) = fixture();
        assert_eq!(
            test_client(&server).push(book, Some(&path), None),
            Err(Failure::Network)
        );
        std::fs::remove_file(path).unwrap();
        assert_eq!(target.hits("/unexpected"), 0);
        assert_eq!(server.hits("/api/sync"), 0);
    }

    #[test]
    fn login_logout_and_refresh_manage_the_session() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let logout_calls = AtomicUsize::new(0);
        let server = Server::start(move |req| match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/auth/v1/token?grant_type=password") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                if body["password"] == "correct-pass" {
                    Reply::text(
                        200,
                        r#"{"access_token":"tok-1","refresh_token":"ref-1","expires_in":3600,"token_type":"bearer"}"#,
                    )
                } else {
                    Reply::text(400, r#"{"error":"Invalid login credentials"}"#)
                }
            }
            ("POST", "/auth/v1/token?grant_type=refresh_token") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(body["refresh_token"], "ref-1");
                Reply::text(
                    200,
                    r#"{"access_token":"tok-2","refresh_token":"ref-2","expires_in":3600,"token_type":"bearer"}"#,
                )
            }
            ("POST", "/auth/v1/logout?scope=local") => {
                let call = logout_calls.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    assert_eq!(req.header("authorization"), Some("Bearer tok-2"));
                    Reply::text(403, r#"{"error":"Not authenticated"}"#)
                } else {
                    assert_eq!(req.header("authorization"), None);
                    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["refresh_token"], "ref-2");
                    Reply::text(204, "")
                }
            }
            _ => Reply::text(404, ""),
        });

        let config = SyncConfig {
            api_base: server.url("/api").to_string(),
            supabase_url: server.url("/").to_string().trim_end_matches('/').into(),
            supabase_anon_key: String::new(),
        };
        let store = SessionStore::default();
        let client = MoyueClient::new(config, Policy::open(), store.clone());

        assert_eq!(client.quota(), Err(Failure::NotSignedIn));
        assert_eq!(client.refresh(), Err(Failure::NotSignedIn));
        assert_eq!(
            client.login("reader@example.com", "wrong-pass"),
            Err(Failure::Auth)
        );

        let session = client.login("reader@example.com", "correct-pass").unwrap();
        assert_eq!(session.access_token, "tok-1");
        assert_eq!(store.current().unwrap().refresh_token, "ref-1");

        let refreshed = client.refresh().unwrap();
        assert_eq!(refreshed.access_token, "tok-2");
        assert_eq!(refreshed.refresh_token, "ref-2");

        client.logout().unwrap();
        assert!(store.current().is_none());
        assert_eq!(server.hits("/auth/v1/logout?scope=local"), 2);
    }

    #[test]
    fn register_handles_success_conflict_and_validation_errors() {
        let server = Server::start(|req| match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/auth/v1/signup") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let email = body.get("email").and_then(|v| v.as_str()).unwrap_or("");
                let password = body.get("password").and_then(|v| v.as_str()).unwrap_or("");
                if email == "existing@example.com" {
                    Reply::text(409, r#"{"error":"User already registered"}"#)
                } else if !email.contains('@') || password.len() < 6 {
                    Reply::text(400, r#"{"error":"Password must be 6 to 1024 bytes"}"#)
                } else if email == "created201@example.com" {
                    Reply::text(
                        201,
                        r#"{"access_token":"reg-201","refresh_token":"ref-201","expires_in":3600,"token_type":"bearer","user":{"id":"u-201","email":"created201@example.com"}}"#,
                    )
                } else {
                    Reply::text(
                        200,
                        r#"{"access_token":"reg-200","refresh_token":"ref-200","expires_in":3600,"token_type":"bearer","user":{"id":"u-200","email":"new@example.com"}}"#,
                    )
                }
            }
            _ => Reply::text(404, ""),
        });
        let config = SyncConfig {
            api_base: server.url("/api").to_string(),
            supabase_url: server.url("/").to_string().trim_end_matches('/').into(),
            supabase_anon_key: String::new(),
        };
        let store = SessionStore::default();
        let client = MoyueClient::new(config, Policy::open(), store.clone());

        assert_eq!(
            client.register("existing@example.com", "secret123"),
            Err(Failure::AlreadyRegistered)
        );
        assert!(store.current().is_none());

        assert_eq!(
            client.register("bad-email", "secret123"),
            Err(Failure::InvalidCredentials)
        );
        assert_eq!(
            client.register("new@example.com", "123"),
            Err(Failure::InvalidCredentials)
        );
        assert!(store.current().is_none());

        let s200 = client.register(" new@example.com ", "secret123").unwrap();
        assert_eq!(s200.access_token, "reg-200");
        assert_eq!(store.current().unwrap().refresh_token, "ref-200");

        let s201 = client
            .register("created201@example.com", "secret123")
            .unwrap();
        assert_eq!(s201.access_token, "reg-201");
        assert_eq!(store.current().unwrap().refresh_token, "ref-201");
        assert_eq!(server.hits("/auth/v1/signup"), 5);
    }

    #[test]
    fn quota_retries_with_refreshed_token_on_403_auth_expiry() {
        let server = Server::start(|req| match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/api/storage/quota") => {
                if req.header("authorization") == Some("Bearer stale-tok") {
                    Reply::text(403, r#"{"error":"Not authenticated"}"#)
                } else {
                    assert_eq!(req.header("authorization"), Some("Bearer fresh-tok"));
                    Reply::text(
                        200,
                        r#"{"usedBytes":2048,"quotaBytes":104857600,"fileCount":2}"#,
                    )
                }
            }
            ("POST", "/auth/v1/token?grant_type=refresh_token") => Reply::text(
                200,
                r#"{"access_token":"fresh-tok","refresh_token":"ref-next","expires_in":3600}"#,
            ),
            _ => Reply::text(404, ""),
        });
        let config = SyncConfig {
            api_base: server.url("/api").to_string(),
            supabase_url: server.url("/").to_string().trim_end_matches('/').into(),
            supabase_anon_key: String::new(),
        };
        let store =
            SessionStore::with_session(Some(Session::new("stale-tok", "ref-old", i64::MAX)));
        let client = MoyueClient::new(config, Policy::open(), store.clone());

        let quota = client.quota().unwrap();
        assert_eq!(
            quota,
            Quota {
                used_bytes: 2048,
                quota_bytes: 104_857_600,
                file_count: 2,
            }
        );
        assert_eq!(store.current().unwrap().access_token, "fresh-tok");
        assert_eq!(store.current().unwrap().refresh_token, "ref-next");
    }

    #[test]
    fn pairing_flow_handles_pending_confirmed_and_expired_states() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let polls = AtomicUsize::new(0);
        let server = Server::start(move |req| match (req.method.as_str(), req.path.as_str()) {
            ("POST", "/api/device/pair/start") => Reply::text(
                200,
                r#"{"pair_code":"2345-ABCD","poll_token":"secret-poll-token","expires_in":600}"#,
            ),
            ("POST", "/api/device/pair/poll") => {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                assert_eq!(body["poll_token"], "secret-poll-token");
                match polls.fetch_add(1, Ordering::SeqCst) {
                    0 => Reply::text(202, r#"{"status":"pending"}"#),
                    1 => Reply::text(
                        200,
                        r#"{"access_token":"pair-tok","refresh_token":"pair-ref","user":{"id":"u-1","email":"paired@example.com"}}"#,
                    ),
                    _ => Reply::text(410, r#"{"error":"Pairing expired or already used"}"#),
                }
            }
            _ => Reply::text(404, ""),
        });
        let config = SyncConfig {
            api_base: server.url("/api").to_string(),
            supabase_url: server.url("/").to_string().trim_end_matches('/').into(),
            supabase_anon_key: String::new(),
        };
        let store = SessionStore::default();
        let client = MoyueClient::new(config, Policy::open(), store.clone());

        let pairing = client.start_pairing().unwrap();
        assert_eq!(pairing.pair_code, "2345-ABCD");
        assert_eq!(pairing.expires_in, 600);
        let debug = format!("{pairing:?}");
        assert!(
            !debug.contains("secret-poll-token"),
            "poll_token leaked: {debug}"
        );
        assert!(debug.contains("[REDACTED]"));

        assert!(client.poll_pairing(&pairing).unwrap().is_none());
        let paired = client.poll_pairing(&pairing).unwrap().unwrap();
        assert_eq!(paired.email, "paired@example.com");
        assert_eq!(paired.session.access_token, "pair-tok");
        assert_eq!(store.current().unwrap().refresh_token, "pair-ref");

        assert_eq!(
            client.poll_pairing(&pairing).err(),
            Some(Failure::PairExpired)
        );
    }

    #[test]
    fn cloud_list_and_on_demand_download_maintain_hash_path_mapping() {
        let content = b"Moyue cloud book binary payload for KO2 download test.\n".repeat(128);
        let hash = inkread_core::hash::partial_md5(&mut Cursor::new(&content)).unwrap();
        let hash_for_server = hash.clone();
        let bytes_for_server = content.clone();
        let server = Server::start(move |req| {
            if req.method == "GET" && req.path.starts_with("/api/sync?") {
                Reply::text(
                    200,
                    &format!(
                        r#"{{"books":[{{"user_id":"user-1","book_hash":"{hash_for_server}","title":"Cloud Novel","author":"Author","format":"TXT","uploaded_at":"2026-12-10T00:00:00Z","updated_at":"2026-12-10T00:00:00Z"}}]}}"#
                    ),
                )
            } else if req.method == "GET" && req.path.starts_with("/api/storage/download?") {
                Reply::text(
                    200,
                    &format!(
                        r#"{{"downloadUrl":"http://{}/direct/book.txt"}}"#,
                        req.header("host").unwrap()
                    ),
                )
            } else if req.method == "GET" && req.path == "/direct/book.txt" {
                Reply::typed(200, "application/octet-stream", &bytes_for_server)
            } else {
                Reply::text(404, "")
            }
        });

        let client = test_client(&server);
        let (shelf, user_id) = client.list(&HashSet::new()).unwrap();
        assert_eq!(user_id.as_deref(), Some("user-1"));
        assert_eq!(shelf.len(), 1);
        assert_eq!(shelf[0].book_hash, hash);
        assert!(!shelf[0].downloaded);

        let dir = std::env::temp_dir().join(format!(
            "aristotle-moyue-dl-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let map_path = dir.join("book-path-map.json");
        let mut map = BookPathMap::default();
        let cancel = AtomicBool::new(false);
        let downloaded = client
            .download_and_map(
                user_id.as_deref().unwrap(),
                &shelf[0],
                &dir,
                &mut map,
                10 * 1024 * 1024,
                &cancel,
                &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(std::fs::read(&downloaded).unwrap(), content);
        assert_eq!(map.path_of(&hash), Some(downloaded.as_path()));
        assert_eq!(map.hash_of(&downloaded), Some(hash.as_str()));

        map.save(&map_path).unwrap();
        let reloaded = BookPathMap::load(&map_path);
        assert_eq!(reloaded, map);

        // Listing with the mapped local hashes marks the book as already local.
        let (shelf_after, _) = client.list(&reloaded.existing_hashes()).unwrap();
        assert!(shelf_after[0].downloaded);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
