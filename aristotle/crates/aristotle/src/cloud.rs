// SPDX-License-Identifier: AGPL-3.0-or-later
//! The cloud shelf in the app: the Readest book list, its on-disk cache, and
//! a streaming download into the library folder.
//!
//! The list comes from `core::cloud` (`pull_all_books` then
//! `filter_and_sort_cloud_books`), and is cached in the library's data
//! directory so a reader without a network still sees the last list. The
//! download asks `core::cloud` for a signed ticket, streams the bytes through
//! `aristotle-net`'s downloader into a hidden `.part` file, verifies the
//! partial MD5 with `core::cloud::verify_download_hash`, and only then renames
//! it into `/mnt/us/documents/`. The library scan gives it its index entry.
//!
//! Signed URLs never reach a log or `Debug` output: `DownloadTicket` redacts
//! its URL, and this module keeps the ticket inside the worker.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_net::cloud::{download_book, DownloadError};
use aristotle_net::download;
use aristotle_net::http::Error as HttpError;
use aristotle_net::policy::Policy;
use aristotle_net::ReadestTransport;
use inkread_core::cloud::{CloudBook, CloudError};
use inkread_core::sync::{SessionStore, SyncClient, SyncConfig};
use serde::{Deserialize, Serialize};

/// The cache file in the library's data directory.
pub const CACHE_FILE: &str = "cloud-library.json";
/// Persisted Readest-originated book hashes (downloaded or pulled from Readest).
pub const CHANNEL_HASHES_FILE: &str = "readest-channel.json";
const DOWNLOAD_HASHES_FILE: &str = "readest-downloads.json";
/// The longest a downloaded book may be, matching the OPDS downloader.
pub const MAX_BOOK: u64 = download::MAX_BOOK;
/// Free space to leave on the userstore after a download.
pub const KEEP_FREE: u64 = download::KEEP_FREE;

/// What the app remembers between cloud screens and requests.
#[derive(Default)]
pub struct CloudState {
    pub books: Vec<CloudBook>,
    /// The account the list belongs to, used for storage keys.
    pub user_id: Option<String>,
    pub filter: aristotle_ui::screens::cloud::CloudFilter,
    /// Active A–Z / `#` letter filter on the Readest cloud shelf.
    pub alpha_filter: Option<char>,
    pub loading: bool,
    /// A failure, in the reader's language, shown above the list.
    pub message: Option<String>,
    /// The book whose download is in flight.
    pub downloading: Option<String>,
    /// The flag that stops the download in flight.
    pub cancel: Option<Arc<AtomicBool>>,
    pub download_progress: Option<(u64, Option<u64>)>,
    /// The books the screen drew, in its order: a row action names one.
    pub rows: CloudRows,
    /// The book that failed last, and why.
    pub failed: Option<(String, String)>,
    /// Identifies the current list request.
    pub token: u64,
    /// Identifies the current download request.
    pub download_token: u64,
    /// When the list was fetched or read from the cache.
    pub last_sync: Option<i64>,
    pub cache_time: Option<i64>,
    /// The list on screen came from the cache.
    pub offline: bool,
    /// The cache has been read once this session.
    pub loaded: bool,
    /// Lowercased hashes of books downloaded or tracked via Readest cloud.
    pub channel_hashes: HashSet<String>,
    /// Actual Readest downloads, including files moved after admission.
    pub download_hashes: HashSet<String>,
}

/// Cache schema version: v2 stores normalized `reading_status` alongside
/// `progress`, so legacy v0/v1 caches containing stale false full-progress
/// values can be sanitized on load.
const CLOUD_CACHE_VERSION: u32 = 2;

#[derive(Serialize, Deserialize)]
struct CloudCache {
    #[serde(default)]
    cache_version: u32,
    cached_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_id: Option<String>,
    books: Vec<CloudBook>,
}

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn cache_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CACHE_FILE)
}

pub fn channel_hashes_path(data_dir: &Path) -> PathBuf {
    data_dir.join(CHANNEL_HASHES_FILE)
}

/// Remove all persisted Readest cloud cache files from `data_dir`.
pub fn clear_disk_cache(data_dir: &Path) {
    let _ = fs::remove_file(cache_path(data_dir));
    let _ = fs::remove_file(channel_hashes_path(data_dir));
    let _ = fs::remove_file(data_dir.join(DOWNLOAD_HASHES_FILE));
}

impl CloudState {
    /// Load cached Readest cloud shelf and explicit Readest download hashes at
    /// startup so cover badges reflect channel provenance before Cloud is opened.
    pub fn preload_cache(&mut self, data_dir: &Path) {
        self.channel_hashes
            .extend(load_hashes(&channel_hashes_path(data_dir)));
        self.download_hashes
            .extend(load_hashes(&data_dir.join(DOWNLOAD_HASHES_FILE)));
        if !self.loaded {
            if let Some((cached_at, user_id, books)) = load_cache(&cache_path(data_dir)) {
                for b in &books {
                    if b.deleted_at.is_none() {
                        self.channel_hashes.insert(b.book_hash.to_ascii_lowercase());
                    }
                }
                self.books = books;
                self.user_id = user_id;
                self.cache_time = Some(cached_at);
                self.last_sync = Some(cached_at);
                self.loaded = true;
            }
        }
    }

    /// Record a book hash belonging to the Readest download/sync channel.
    pub fn record_channel_hash(&mut self, data_dir: &Path, hash: &str) {
        if hash.is_empty() {
            return;
        }
        if self.channel_hashes.insert(hash.to_ascii_lowercase()) {
            save_hashes(&channel_hashes_path(data_dir), &self.channel_hashes);
        }
    }

    fn record_download(&mut self, data_dir: &Path, hash: &str) {
        self.record_channel_hash(data_dir, hash);
        if self.download_hashes.insert(hash.to_ascii_lowercase()) {
            save_hashes(&data_dir.join(DOWNLOAD_HASHES_FILE), &self.download_hashes);
        }
    }
}

fn load_hashes(path: &Path) -> HashSet<String> {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|hash| hash.to_ascii_lowercase())
        .collect()
}

fn save_hashes(path: &Path, hashes: &HashSet<String>) {
    let mut list: Vec<&str> = hashes.iter().map(String::as_str).collect();
    list.sort_unstable();
    if let Ok(json) = serde_json::to_vec(&list) {
        let _ = aristotle_library::index::write_atomic(path, &json);
    }
}

/// Read the cached list. A missing or damaged file is no cache.
pub fn load_cache(path: &Path) -> Option<(i64, Option<String>, Vec<CloudBook>)> {
    let bytes = fs::read(path).ok()?;
    let mut cache: CloudCache = serde_json::from_slice(&bytes).ok()?;
    let legacy = cache.cache_version < CLOUD_CACHE_VERSION;
    for book in &mut cache.books {
        let normalized = inkread_core::cloud::normalize_cloud_progress(
            book.progress,
            book.reading_status.as_deref(),
        );
        // Legacy caches predating `reading_status` normalization could persist
        // bogus full-progress pairs (both `(1, 1)` placeholders and unverified
        // `(N, N)` pairs). Clear unverified full progress until the next sync
        // or local library reconciliation confirms it.
        if legacy
            && !book
                .reading_status
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("finished"))
            && normalized.is_some_and(|(cur, total)| cur >= total)
        {
            book.progress = None;
        } else {
            book.progress = normalized;
        }
    }
    Some((cache.cached_at, cache.user_id, cache.books))
}

/// Write the list for the next offline visit; a failure only costs the cache.
pub fn save_cache(path: &Path, user_id: Option<&str>, books: &[CloudBook], when: i64) {
    let cache = CloudCache {
        cache_version: CLOUD_CACHE_VERSION,
        cached_at: when,
        user_id: user_id.map(str::to_string),
        books: books.to_vec(),
    };
    let Ok(json) = serde_json::to_vec(&cache) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// Redacted summary of a `CloudError` for stderr diagnostics: includes the
/// error category (plus HTTP status code or brief transport class), while
/// never logging response bodies, tokens, signed URLs, or emails.
fn redacted_cloud_error(e: &CloudError) -> String {
    match e {
        CloudError::Sync(s) => format!("Sync({})", crate::readest::redacted_sync_error(s)),
        CloudError::Transport(t) => {
            let text = t.to_string();
            let brief = text.split('\n').next().unwrap_or("");
            let brief: String = brief.chars().take(80).collect();
            format!("Transport({brief})")
        }
        CloudError::HttpStatus(code, _) => format!("HttpStatus({code})"),
        CloudError::InvalidResponse(_) => "InvalidResponse".to_string(),
        CloudError::MissingDownloadUrl => "MissingDownloadUrl".to_string(),
        CloudError::MissingUserId => "MissingUserId".to_string(),
        CloudError::TicketExpired => "TicketExpired".to_string(),
        CloudError::HashMismatch { .. } => "HashMismatch".to_string(),
        CloudError::Io(io) => format!("Io({:?})", io.kind()),
    }
}

/// Wording for a failed list request. `has_cache` says whether the last
/// saved list is still on screen.
pub fn list_error_message(e: &CloudError, has_cache: bool) -> String {
    match e {
        CloudError::Sync(e) => sync_list_error_message(e.kind(), has_cache),
        CloudError::Transport(_) => list_network_message(has_cache),
        CloudError::HttpStatus(status, _) if *status == 401 || *status == 403 => {
            tr(Msg::CloudErrAuth).to_string()
        }
        CloudError::HttpStatus(status, _) if *status == 507 => tr(Msg::CloudErrQuota).to_string(),
        _ => tr(Msg::CloudErrServer).to_string(),
    }
}

fn list_network_message(has_cache: bool) -> String {
    if has_cache {
        tr(Msg::CloudErrNetwork).to_string()
    } else {
        tr(Msg::CloudErrNoNetwork).to_string()
    }
}

fn sync_list_error_message(kind: inkread_core::sync::SyncErrorKind, has_cache: bool) -> String {
    use inkread_core::sync::SyncErrorKind as K;
    match kind {
        K::AuthFailed | K::AuthExpired => tr(Msg::CloudErrAuth).to_string(),
        K::Network => list_network_message(has_cache),
        // The device's own firewall refused the host: saying "network
        // unavailable" here sent readers looking at their Wi-Fi (SYNC-111).
        K::Blocked => tr(Msg::ReadestErrBlocked).to_string(),
        K::TooLarge => tr(Msg::ReadestErrTooLarge).to_string(),
        K::Server | K::Invalid => tr(Msg::CloudErrServer).to_string(),
    }
}

/// Wording for a failed download: its own words, not the list's.
pub fn download_error_message(e: &DownloadError) -> String {
    match e {
        DownloadError::Cloud(e) => cloud_download_error_message(e),
        DownloadError::Http(e) => http_download_error_message(e),
        DownloadError::UnsafeHash => tr(Msg::CloudErrBadHash).to_string(),
        DownloadError::InsecureUrl => tr(Msg::CloudErrInsecure).to_string(),
    }
}

fn sync_download_error_message(kind: inkread_core::sync::SyncErrorKind) -> String {
    use inkread_core::sync::SyncErrorKind as K;
    match kind {
        K::AuthFailed | K::AuthExpired => tr(Msg::CloudErrDlAuth).to_string(),
        K::Network => tr(Msg::CloudErrDlNetwork).to_string(),
        K::Blocked => tr(Msg::ReadestErrBlocked).to_string(),
        K::TooLarge => tr(Msg::ReadestErrTooLarge).to_string(),
        K::Server | K::Invalid => tr(Msg::CloudErrServer).to_string(),
    }
}

fn cloud_download_error_message(e: &CloudError) -> String {
    match e {
        CloudError::HashMismatch { .. } => tr(Msg::CloudErrHash).to_string(),
        CloudError::TicketExpired => tr(Msg::CloudErrExpired).to_string(),
        CloudError::Sync(e) => sync_download_error_message(e.kind()),
        CloudError::Transport(_) => tr(Msg::CloudErrDlNetwork).to_string(),
        CloudError::HttpStatus(status, _) if *status == 401 => tr(Msg::CloudErrDlAuth).to_string(),
        CloudError::HttpStatus(status, _) if *status == 403 => {
            tr(Msg::CloudErrDlForbidden).to_string()
        }
        CloudError::HttpStatus(status, _) if *status == 410 => tr(Msg::CloudErrExpired).to_string(),
        CloudError::HttpStatus(status, _) if *status == 507 => tr(Msg::CloudErrQuota).to_string(),
        CloudError::Io(e) if e.kind() == std::io::ErrorKind::StorageFull => {
            tr(Msg::CloudErrQuota).to_string()
        }
        CloudError::MissingUserId => tr(Msg::CloudErrDlAuth).to_string(),
        _ => tr(Msg::CloudErrUnknown).to_string(),
    }
}

fn http_download_error_message(e: &HttpError) -> String {
    match e {
        HttpError::NotAllowed(_) | HttpError::Connect(_) | HttpError::Timeout => {
            tr(Msg::CloudErrDlNetwork).to_string()
        }
        HttpError::Unauthorized => tr(Msg::CloudErrDlAuth).to_string(),
        HttpError::TooLarge(_) => tr(Msg::CloudErrQuota).to_string(),
        HttpError::Status(status, _) if *status == 401 => tr(Msg::CloudErrDlAuth).to_string(),
        HttpError::Status(status, _) if *status == 403 => tr(Msg::CloudErrDlForbidden).to_string(),
        HttpError::Status(status, _) if *status == 410 => tr(Msg::CloudErrExpired).to_string(),
        HttpError::Status(status, _) if *status == 507 => tr(Msg::CloudErrQuota).to_string(),
        HttpError::Cancelled => tr(Msg::CloudErrCancelled).to_string(),
        _ => tr(Msg::CloudErrUnknown).to_string(),
    }
}

/// What `show_cloud` needs from the app, without borrowing `self`.
pub struct CloudRequest {
    pub local_hashes: HashSet<String>,
    pub config: SyncConfig,
    /// The session of the account, shared with the other requests of it.
    pub session: SessionStore,
    pub policy: Policy,
}

/// Fetch and filter the account's books on a worker thread.
pub type CloudListResult = Result<(Vec<CloudBook>, Option<String>), CloudError>;

pub fn fetch_list(request: CloudRequest) -> (CloudListResult, u64) {
    let epoch = request.session.epoch();
    let client = SyncClient::with_session_store(
        ReadestTransport::new(request.policy),
        request.config,
        request.session,
    );
    let result = (|| -> Result<(Vec<CloudBook>, Option<String>), CloudError> {
        let books = client.pull_all_books(0, 100)?;
        let user_id = books.iter().find_map(|b| {
            b.user_id
                .as_deref()
                .map(str::trim)
                .filter(|u| !u.is_empty())
                .map(str::to_string)
        });
        let list = inkread_core::cloud::filter_and_sort_cloud_books(
            &books,
            user_id.as_deref(),
            &request.local_hashes,
        )?;
        Ok((list, user_id))
    })();
    (result, epoch)
}

/// The words the account card shows for `when`.
pub fn time_label(when: i64) -> String {
    crate::marks::local_time(when)
}

/// The "downloaded" hint after a successful download.
pub fn downloaded_ready(title: &str) -> String {
    tf!(Msg::CloudDownloadedReady, title = title)
}

// ------------------------------------------------------------------ app

use crate::device::Facts;
use crate::net::{self, Done};
use crate::{App, Flow, Screen};
use aristotle_render::plato_core::anyhow::Error;
use aristotle_ui::screens::cloud::{
    CloudBook as CloudViewBook, CloudBookState, CloudFilter, CloudRows, CloudView, MoyuePanel,
};
use aristotle_ui::tree::{NodeId, Refresh};
use aristotle_ui::ui::UiEvent;

impl App {
    /// Open the cloud shelf: the cached list first, then a fresh fetch.
    pub(crate) fn open_cloud(&mut self) -> Result<(), Error> {
        self.show_cloud(Refresh::Clean, 0)?;
        if self.net.accounts.readest.is_some() && !self.cloud.loading {
            self.refresh_cloud();
            self.show_cloud(Refresh::Auto, 0)?;
        }
        Ok(())
    }

    /// Rebuild the cloud shelf on the current data.
    pub(crate) fn show_cloud(&mut self, refresh: Refresh, page: usize) -> Result<(), Error> {
        let signed_in = self.net.accounts.readest.is_some();
        if signed_in && !self.cloud.loaded {
            self.cloud.loaded = true;
            let path = cache_path(self.lib.data_dir());
            if let Some((cached_at, user_id, books)) = load_cache(&path) {
                self.cloud.books = books;
                self.cloud.user_id = user_id;
                self.cloud.cache_time = Some(cached_at);
                self.cloud.last_sync = Some(cached_at);
                self.cloud.offline = true;
            }
        }
        if !signed_in {
            self.cloud.books.clear();
            self.cloud.user_id = None;
            self.cloud.loading = false;
            self.cloud.message = None;
            self.cloud.offline = false;
            self.cloud.loaded = false;
        } else {
            self.sync_cloud_books_from_library();
        }

        self.with_library_channels(|app| app.render_cloud_shelf(refresh, page, false))
    }

    pub(crate) fn render_cloud_shelf(
        &mut self,
        refresh: Refresh,
        page: usize,
        moyue: bool,
    ) -> Result<(), Error> {
        let facts = Facts::status(&self.battery);
        let status = facts.status_line();
        let channels = self.channel_visibility();
        let moyue_origin = moyue.then(|| self.moyue.origin_label());
        let moyue_email = moyue
            .then(|| {
                self.net
                    .accounts
                    .moyue_cloud
                    .as_ref()
                    .map(|a| a.email.clone())
            })
            .flatten();
        let moyue_quota = moyue
            .then(|| self.moyue.quota.map(|q| (q.used_bytes, q.quota_bytes)))
            .flatten();
        let moyue_pair_code = moyue
            .then(|| self.moyue.pairing.as_ref().map(|p| p.pair_code.clone()))
            .flatten();
        let moyue_pair_loading = moyue && self.moyue.pair_loading;
        let moyue_pair_message = moyue.then(|| self.moyue.pair_message.clone()).flatten();
        let moyue_syncing = moyue && self.moyue.writing.is_some();
        let (state, account) = if moyue {
            (&mut self.moyue.shelf, &self.net.accounts.moyue_cloud)
        } else {
            (&mut self.cloud, &self.net.accounts.readest)
        };
        let signed_in = account.is_some();
        let last_sync = state.last_sync.or_else(|| {
            account
                .as_ref()
                .and_then(|r| r.last_sync_time)
                .map(|ms| ms / 1000)
        });
        let last_sync_label = last_sync.map(time_label);
        let filter = state.filter;
        let downloading = state.downloading.clone();
        let failed = state.failed.clone();
        let download_progress = state.download_progress;
        let books = state.books.clone();

        let mut ui_books = Vec::with_capacity(books.len());
        for b in &books {
            let rec = self.lib.book(&b.book_hash).cloned();
            let downloaded = rec.is_some();
            let state = if downloading.as_deref() == Some(b.book_hash.as_str()) {
                CloudBookState::Downloading
            } else if failed
                .as_ref()
                .is_some_and(|(hash, _)| hash == &b.book_hash)
            {
                CloudBookState::Failed
            } else if downloaded {
                CloudBookState::Downloaded
            } else {
                CloudBookState::NotDownloaded
            };
            let fraction = match (state, download_progress) {
                (CloudBookState::Downloading, Some((bytes, Some(total)))) if total > 0 => {
                    (bytes as f32 / total as f32).clamp(0.0, 1.0)
                }
                _ => 0.0,
            };
            let progress_known = !matches!(
                (state, download_progress),
                (CloudBookState::Downloading, Some((_, None)) | None)
            );
            let cover = rec.as_ref().and_then(|r| self.covers.get(&self.lib, r));
            let mut view_book = CloudViewBook::new(&b.title, &b.author, &b.format);
            view_book.hash = b.book_hash.clone();
            let (progress, finished) = effective_cloud_state(b, rec.as_ref());
            view_book.progress = progress;
            view_book.finished = finished;
            view_book.state = state;
            view_book.progress_fraction = fraction;
            view_book.progress_known = progress_known;
            view_book.downloaded = downloaded;
            view_book.cover = cover;
            ui_books.push(view_book);
        }

        let view = CloudView {
            status,
            signed_in,
            book_count: books.len(),
            local_books_count: self.lib.books().len(),
            last_sync: last_sync_label.as_deref(),
            offline: state.offline,
            filter,
            loading: state.loading,
            message: state.message.as_deref(),
            books: &ui_books,
        };
        let width = self.ui.bounds().w;
        let (tree, cloud) = if moyue {
            let panel = MoyuePanel {
                origin_label: moyue_origin.as_deref().unwrap_or("me.chen-cn.top"),
                account_email: moyue_email.as_deref(),
                quota: moyue_quota,
                pair_code: moyue_pair_code.as_deref(),
                pair_loading: moyue_pair_loading,
                pair_message: moyue_pair_message.as_deref(),
                syncing: moyue_syncing,
            };
            CloudView::build_moyue_panel(&self.styles, &view, channels, state.alpha_filter, &panel)
        } else {
            CloudView::build_for_width_with_options(
                &mut self.ui.text,
                &self.styles,
                &view,
                width,
                channels,
                state.alpha_filter,
            )
        };
        // The row actions of this screen belong to this list, in this order.
        state.rows = cloud.row_books.clone();
        self.ui.set_tree_with(tree, refresh);
        self.ui.layout();
        if page > 0 {
            self.ui.tree.set_page(cloud.list, page);
            self.ui.layout();
        }
        cloud.sync(&mut self.ui.tree);
        self.screen = if moyue {
            Screen::MoyueCloud(Box::new(cloud))
        } else {
            Screen::Cloud(Box::new(cloud))
        };
        self.render_ui()
    }

    /// Ask the account for the cloud list on a worker thread.
    pub(crate) fn refresh_cloud(&mut self) {
        if self.cloud.loading {
            return;
        }
        if self.net.accounts.readest.is_none() {
            return;
        }
        self.cloud.loading = true;
        self.cloud.message = None;
        self.cloud.token = self.cloud.token.wrapping_add(1);
        let token = self.cloud.token;
        // The list is the first Readest request of a visit to the shelf: make
        // sure the device's firewall allows the hosts it will dial.
        self.net.reconcile_allow_entries();
        let local_hashes: HashSet<String> = self.lib.books().iter().map(|b| b.id.clone()).collect();
        let request = CloudRequest {
            local_hashes,
            config: self.net.accounts.readest_config(),
            session: self.net.readest_session.clone(),
            policy: net::Net::policy(),
        };
        self.net.spawn("cloud-list", move |_| {
            let (result, session) = fetch_list(request);
            Done::CloudListed {
                token,
                store: session,
                result,
            }
        });
    }

    /// The list arrived: keep it, cache it, or show the last cache on failure.
    pub(crate) fn on_cloud_listed(
        &mut self,
        token: u64,
        store: u64,
        result: Result<(Vec<CloudBook>, Option<String>), CloudError>,
    ) -> Result<(), Error> {
        if token != self.cloud.token {
            return Ok(());
        }
        if !self.net.is_current_store(store) {
            return Ok(());
        }
        self.cloud.loading = false;
        if let Some(sess) = self.net.readest_session.current() {
            if let Some(r) = self.net.accounts.readest.as_mut() {
                r.update_session(&sess);
                self.net.save();
            }
        }
        match result {
            Ok((books, user_id)) => {
                let now = now_secs();
                for b in &books {
                    if b.deleted_at.is_none() {
                        self.cloud
                            .channel_hashes
                            .insert(b.book_hash.to_ascii_lowercase());
                    }
                }
                self.cloud.books = books;
                self.cloud.user_id = user_id;
                self.cloud.last_sync = Some(now);
                self.cloud.offline = false;
                self.cloud.message = None;
                self.cloud.failed = None;
                if self.seed_cloud_progress_into_library() {
                    self.saver.save(&self.lib);
                }
                self.sync_cloud_books_from_library();
                let path = cache_path(self.lib.data_dir());
                save_cache(&path, self.cloud.user_id.as_deref(), &self.cloud.books, now);
            }
            Err(e) => {
                eprintln!(
                    "aristotle: cloud library list failed: {}",
                    redacted_cloud_error(&e)
                );
                // "Showing the last saved list" only when there is one.
                let has_cache = !self.cloud.books.is_empty();
                self.cloud.message = Some(list_error_message(&e, has_cache));
                self.cloud.offline = has_cache;
                if self.cloud.last_sync.is_none() {
                    self.cloud.last_sync = self.cloud.cache_time;
                }
            }
        }
        if matches!(self.screen, Screen::Cloud(_)) {
            let page = self.list_page();
            self.show_cloud(Refresh::Auto, page)?;
        }
        Ok(())
    }

    /// Events on the cloud shelf.
    pub(crate) fn on_cloud_event(&mut self, ev: UiEvent) -> Result<Flow, Error> {
        use aristotle_ui::screens::cloud::action as a;
        match ev {
            UiEvent::Swipe(dir) => {
                let old = self.list_page();
                let mut handled = false;
                if let Screen::Cloud(view) = &mut self.screen {
                    if view.handle_swipe(&mut self.ui.tree, dir) {
                        self.ui.layout();
                        view.sync(&mut self.ui.tree);
                        handled = true;
                    }
                }
                if handled && self.list_page() != old {
                    self.ui.request_clean_refresh();
                    self.render_ui()?;
                }
            }
            UiEvent::Action { id, node, .. } => {
                if id == a::LOCAL {
                    self.cancel_cloud_on_leave();
                    self.show_library(Refresh::Clean)?;
                } else if id == a::LOGIN {
                    self.cancel_cloud_on_leave();
                    self.show_readest_login(Refresh::Clean)?;
                } else if id == a::WEREAD {
                    self.cancel_cloud_on_leave();
                    self.open_weread()?;
                } else if id == a::JIANGUOYUN {
                    self.cancel_cloud_on_leave();
                    self.open_jianguoyun()?;
                } else if id == a::SYNC {
                    let page = self.list_page();
                    self.refresh_cloud();
                    self.show_cloud(Refresh::Auto, page)?;
                } else if id == a::SEARCH {
                    self.show_cloud_search(Refresh::Full)?;
                } else if id == a::ALPHA_ALL {
                    self.cloud.alpha_filter = None;
                    self.show_cloud(Refresh::Auto, 0)?;
                } else if (a::ALPHA_BASE
                    ..a::ALPHA_BASE + aristotle_ui::screens::search::ALPHA_BUCKETS.len() as u32)
                    .contains(&id)
                {
                    let idx = (id - a::ALPHA_BASE) as usize;
                    let letter = aristotle_ui::screens::search::ALPHA_BUCKETS[idx];
                    if self.cloud.alpha_filter == Some(letter) {
                        self.cloud.alpha_filter = None;
                    } else {
                        self.cloud.alpha_filter = Some(letter);
                    }
                    self.show_cloud(Refresh::Auto, 0)?;
                } else if (a::FILTER..a::FILTER + CloudFilter::ALL.len() as u32).contains(&id) {
                    let i = (id - a::FILTER) as usize;
                    self.cloud.filter = CloudFilter::ALL[i];
                    self.show_cloud(Refresh::Auto, 0)?;
                } else if (a::ITEM..a::ITEM + a::PAGE_ACTION_SLOTS).contains(&id) {
                    let hash = if let Screen::Cloud(view) = &self.screen {
                        view.book_for_action(a::ITEM, id).map(str::to_string)
                    } else {
                        self.cloud.rows.target(a::ITEM, id).map(str::to_string)
                    };
                    if let Some(hash) = hash {
                        self.start_cloud_download(hash, Some(node))?;
                    }
                } else if (a::CANCEL..a::CANCEL + a::PAGE_ACTION_SLOTS).contains(&id) {
                    let hash = if let Screen::Cloud(view) = &self.screen {
                        view.book_for_action(a::CANCEL, id).map(str::to_string)
                    } else {
                        self.cloud.rows.target(a::CANCEL, id).map(str::to_string)
                    };
                    if let Some(hash) = hash {
                        self.cancel_cloud_download(&hash);
                    }
                } else {
                    let mut handled = false;
                    if let Screen::Cloud(view) = &mut self.screen {
                        handled = view.handle(&mut self.ui.tree, id);
                        if handled {
                            self.ui.layout();
                            view.sync(&mut self.ui.tree);
                        }
                    }
                    if handled {
                        self.ui.request_clean_refresh();
                        self.render_ui()?;
                    }
                }
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }

    /// Stop the download of `hash`, if it is the one in flight. The worker
    /// removes its `.part` file when it sees the flag.
    fn cancel_cloud_download(&mut self, hash: &str) {
        if self.cloud.downloading.as_deref() != Some(hash) {
            return;
        }
        if let Some(cancel) = &self.cloud.cancel {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Retained as a no-op: downloads are managed by the unified App-level
    /// downloader and continue running across page/channel switches.
    pub(crate) fn cancel_cloud_on_leave(&self) {}

    /// Download the cloud book `hash`, or open it if it is local.
    pub(crate) fn start_cloud_download(
        &mut self,
        hash: String,
        node: Option<NodeId>,
    ) -> Result<(), Error> {
        let Some(book) = self
            .cloud
            .books
            .iter()
            .find(|b| b.book_hash == hash)
            .cloned()
        else {
            return Ok(());
        };
        if self.lib.book(&hash).is_some() {
            self.cancel_cloud_on_leave();
            return self.open_book(&hash, node);
        }
        if self.cloud.downloading.as_deref() == Some(hash.as_str()) {
            return Ok(());
        }
        if self.net.accounts.readest.is_none() {
            self.show_mine(Refresh::Full)?;
            return Ok(());
        }
        let Some(user_id) = self.cloud.user_id.clone() else {
            self.cloud.message = Some(tr(Msg::CloudErrAuth).to_string());
            return self.show_cloud(Refresh::Auto, self.list_page());
        };

        let free = aristotle_hal::system::storage(&self.root)
            .map(|s| s.free)
            .unwrap_or(MAX_BOOK);
        if free <= KEEP_FREE {
            self.cloud.message = Some(tr(Msg::CloudErrQuota).to_string());
            return self.show_cloud(Refresh::Auto, self.list_page());
        }

        self.cloud.download_token = self.cloud.download_token.wrapping_add(1);
        let download_token = self.cloud.download_token;
        self.cloud.downloading = Some(hash.clone());
        self.cloud.download_progress = Some((0, None));
        self.cloud.failed = None;
        self.cloud.message = None;

        let limit = MAX_BOOK.min(free.saturating_sub(KEEP_FREE));
        let policy = net::Net::policy();
        let config = self.net.accounts.readest_config();
        let api_base = config.api_base.clone();
        let session = self.net.readest_session.clone();
        let epoch = session.epoch();
        let dir = self.root.join("readest");
        let _ = std::fs::create_dir_all(&dir);
        let cancel = Arc::new(AtomicBool::new(false));
        self.cloud.cancel = Some(cancel.clone());
        let ui_book = book.clone();
        self.downloads.start(
            crate::downloader::DownloadChannel::Readest,
            hash.clone(),
            book.title.clone(),
            Some(cancel.clone()),
            Some(crate::downloader::RetryPayload::Readest { hash: hash.clone() }),
        );
        let _ = self.sync_download_status_bar(false);

        self.net.spawn("cloud-download", move |tx| {
            let client = SyncClient::with_session_store(
                ReadestTransport::new(policy.clone()),
                config,
                session,
            );
            let result = (|| -> Result<PathBuf, DownloadError> {
                let token = client
                    .ensure_token()
                    .map_err(|e| DownloadError::Cloud(CloudError::Sync(e)))?;
                let mut last = 0u64;
                let mut report = |bytes: u64, total: Option<u64>| {
                    let step = total.map_or(1 << 20, |t| (t / 20).max(1));
                    if bytes >= last + step {
                        last = bytes;
                        let _ = tx.send(Done::CloudProgress {
                            token: download_token,
                            hash: hash.clone(),
                            bytes,
                            total,
                        });
                    }
                };
                download_book(
                    policy,
                    &api_base,
                    &token,
                    &user_id,
                    &ui_book,
                    &dir,
                    limit,
                    &cancel,
                    &mut report,
                )
            })();
            Done::CloudDownloaded {
                token: download_token,
                hash,
                store: epoch,
                result,
            }
        });
        if matches!(self.screen, Screen::Cloud(_)) {
            self.show_cloud(Refresh::Auto, self.list_page())
        } else {
            Ok(())
        }
    }

    /// Progress of a cloud download, as a percentage of the whole.
    pub(crate) fn on_cloud_progress(
        &mut self,
        token: u64,
        hash: String,
        bytes: u64,
        total: Option<u64>,
    ) -> Result<(), Error> {
        if token != self.cloud.download_token
            || self.cloud.downloading.as_deref() != Some(hash.as_str())
        {
            return Ok(());
        }
        let prev = self.cloud.download_progress;
        self.cloud.download_progress = Some((bytes, total));
        self.downloads.update_progress(
            crate::downloader::DownloadChannel::Readest,
            &hash,
            crate::downloader::DownloadProgress::Bytes {
                received: bytes,
                total,
            },
        );
        let _ = self.sync_download_status_bar(true);
        let should_redraw = match (prev, total) {
            (None, _) => true,
            (Some((prev_bytes, Some(prev_total))), Some(cur_total))
                if prev_total > 0 && cur_total > 0 =>
            {
                let prev_pct = ((prev_bytes.min(prev_total) * 100) / prev_total).min(100);
                let cur_pct = ((bytes.min(cur_total) * 100) / cur_total).min(100);
                cur_pct != prev_pct
            }
            (Some((prev_bytes, _)), _) => bytes.saturating_sub(prev_bytes) >= 256 * 1024,
        };
        if should_redraw && matches!(self.screen, Screen::Cloud(_)) {
            let page = self.list_page();
            self.show_cloud(Refresh::Transient, page)?;
        }
        Ok(())
    }

    /// A cloud download finished: index the new file, or show its failure.
    pub(crate) fn on_cloud_downloaded(
        &mut self,
        token: u64,
        hash: String,
        store: u64,
        result: Result<PathBuf, DownloadError>,
    ) -> Result<(), Error> {
        if token != self.cloud.download_token
            || self.cloud.downloading.as_deref() != Some(hash.as_str())
        {
            return Ok(());
        }
        if !self.net.is_current_store(store) {
            return Ok(());
        }
        self.cloud.downloading = None;
        self.cloud.cancel = None;
        self.cloud.download_progress = None;
        if let Some(sess) = self.net.readest_session.current() {
            if let Some(r) = self.net.accounts.readest.as_mut() {
                r.update_session(&sess);
                self.net.save();
            }
        }
        let page = self.list_page();
        let title = self
            .cloud
            .books
            .iter()
            .find(|b| b.book_hash == hash)
            .map(|b| b.title.clone())
            .unwrap_or_default();
        match result {
            Ok(path) => {
                // Index only the file the reader asked for: the background
                // walk refreshes known books and admits this path alone
                // (UX-112).
                self.cloud.record_download(self.lib.data_dir(), &hash);
                self.downloads
                    .set_admitting(crate::downloader::DownloadChannel::Readest, &hash);
                self.admit_explicit_file(&path);
                self.cloud.failed = None;
                self.cloud.message = Some(downloaded_ready(&title));
            }
            Err(e) => {
                let message = download_error_message(&e);
                self.cloud.message = Some(message.clone());
                // A cancel is the reader's own choice: the row goes back to
                // "download", it is not marked as a failure.
                if matches!(e, DownloadError::Http(HttpError::Cancelled)) {
                    self.downloads
                        .mark_cancelled(crate::downloader::DownloadChannel::Readest, &hash);
                    self.cloud.failed = None;
                } else {
                    self.downloads.mark_failed(
                        crate::downloader::DownloadChannel::Readest,
                        &hash,
                        message.clone(),
                    );
                    self.cloud.failed = Some((hash, message));
                }
            }
        }
        let _ = self.sync_download_status_bar(false);
        if matches!(self.screen, Screen::Cloud(_)) {
            self.show_cloud(Refresh::Auto, page)?;
        }
        Ok(())
    }

    /// Update the cached cloud shelf entry from a pushed local progress so
    /// `Screen::Cloud` immediately matches `Screen::Home` and `Screen::Library`.
    pub(crate) fn update_cloud_book_from_local_progress(
        &mut self,
        book_hash: &str,
        p: &aristotle_library::Progress,
    ) {
        if let Some(rec) = self.lib.book(book_hash).cloned() {
            if self.sync_cloud_book_record(book_hash, &rec) {
                return;
            }
        }
        if p.updated <= 0 {
            return;
        }
        let local_ms = p.updated * 1000;
        let mut changed = false;
        if let Some(b) = self
            .cloud
            .books
            .iter_mut()
            .find(|b| b.book_hash.eq_ignore_ascii_case(book_hash))
        {
            let cloud_ms = b
                .updated_at
                .as_deref()
                .and_then(|s| inkread_core::sync::parse_iso8601(s).ok())
                .unwrap_or(0);
            if b.progress.is_none() || local_ms >= cloud_ms {
                let total = b.progress.map(|(_, t)| t).filter(|&t| t > 1).unwrap_or(100);
                let next_progress = if p.fraction <= 0.0 {
                    None
                } else if p.fraction >= 1.0 {
                    Some((total, total))
                } else {
                    let cur = ((p.fraction.clamp(0.0, 1.0) * total as f32).floor() as u32)
                        .clamp(1, total.saturating_sub(1).max(1));
                    Some((cur, total))
                };
                if b.progress != next_progress {
                    b.progress = next_progress;
                    changed = true;
                }
                b.updated_at = Some(inkread_core::sync::format_iso8601(local_ms));
            }
        }
        if changed {
            self.save_cloud_cache();
        }
    }

    /// Synchronize one Readest cloud shelf entry (in memory and persisted cache)
    /// from the local `BookRecord` status and reading progress.
    pub(crate) fn sync_cloud_book_from_library(&mut self, book_hash: &str) -> bool {
        let Some(rec) = self.lib.book(book_hash).cloned() else {
            return false;
        };
        self.sync_cloud_book_record(book_hash, &rec)
    }

    fn sync_cloud_book_record(
        &mut self,
        book_hash: &str,
        rec: &aristotle_library::index::BookRecord,
    ) -> bool {
        let Some(b) = self
            .cloud
            .books
            .iter_mut()
            .find(|b| b.book_hash.eq_ignore_ascii_case(book_hash))
        else {
            return false;
        };
        let (next_progress, _) = effective_cloud_state(b, Some(rec));
        let next_status = Some(local_status_to_cloud(rec.status).to_string());
        let mut changed = false;
        if b.progress != next_progress {
            b.progress = next_progress;
            changed = true;
        }
        if b.reading_status != next_status {
            b.reading_status = next_status;
            changed = true;
        }
        if let Some(p) = rec.progress.as_ref().filter(|p| p.updated > 0) {
            let local_ms = p.updated * 1000;
            let cloud_ms = b
                .updated_at
                .as_deref()
                .and_then(|s| inkread_core::sync::parse_iso8601(s).ok())
                .unwrap_or(0);
            if local_ms > cloud_ms {
                b.updated_at = Some(inkread_core::sync::format_iso8601(local_ms));
                changed = true;
            }
        }
        if changed {
            self.save_cloud_cache();
        }
        changed
    }

    /// Reconcile every downloaded Readest cloud book against the local library
    /// and persist the cache if any entry changed.
    pub(crate) fn sync_cloud_books_from_library(&mut self) -> bool {
        let mut changed = false;
        for b in &mut self.cloud.books {
            let Some(rec) = self.lib.book(&b.book_hash) else {
                continue;
            };
            let (next_progress, _) = effective_cloud_state(b, Some(rec));
            let next_status = Some(local_status_to_cloud(rec.status).to_string());
            if b.progress != next_progress {
                b.progress = next_progress;
                changed = true;
            }
            if b.reading_status != next_status {
                b.reading_status = next_status;
                changed = true;
            }
        }
        if changed {
            self.save_cloud_cache();
        }
        changed
    }

    /// Look up the cloud shelf's `reading_status` for `book_hash`, if known.
    fn cloud_reading_status(&self, book_hash: &str) -> Option<String> {
        self.cloud
            .books
            .iter()
            .find(|b| b.book_hash.eq_ignore_ascii_case(book_hash))
            .and_then(|b| b.reading_status.clone())
    }

    fn save_cloud_cache(&self) {
        let when = self.cloud.last_sync.unwrap_or_else(now_secs);
        let path = cache_path(self.lib.data_dir());
        save_cache(
            &path,
            self.cloud.user_id.as_deref(),
            &self.cloud.books,
            when,
        );
    }

    /// Update the cached cloud shelf entry from a pulled `DbBookConfig`.
    pub(crate) fn update_cloud_book_from_config(&mut self, cfg: &inkread_core::sync::DbBookConfig) {
        let raw_progress = cfg.to_model().progress;
        // Only apply when the config carries a progress field (including explicit `[0, N]`
        // or placeholder `[1, 1]` that must not leave a stale finished state behind).
        if raw_progress.is_none() {
            return;
        }
        let cfg_ms = cfg
            .updated_at
            .as_deref()
            .and_then(|s| inkread_core::sync::parse_iso8601(s).ok())
            .unwrap_or(0);
        let mut changed = false;
        if let Some(b) = self
            .cloud
            .books
            .iter_mut()
            .find(|b| b.book_hash.eq_ignore_ascii_case(&cfg.book_hash))
        {
            let normalized = inkread_core::cloud::normalize_cloud_progress(
                raw_progress,
                b.reading_status.as_deref(),
            );
            let cloud_ms = b
                .updated_at
                .as_deref()
                .and_then(|s| inkread_core::sync::parse_iso8601(s).ok())
                .unwrap_or(0);
            if b.progress.is_none() || cfg_ms >= cloud_ms {
                if b.progress != normalized {
                    b.progress = normalized;
                    changed = true;
                }
                if cfg.updated_at.is_some() && b.updated_at != cfg.updated_at {
                    b.updated_at = cfg.updated_at.clone();
                    changed = true;
                }
            }
        }
        if changed {
            self.save_cloud_cache();
        }
    }

    /// Seed an unread local book (no local reading timestamp yet) from a pulled
    /// `DbBookConfig` so Home and Local Library match Cloud Library progress.
    ///
    /// Books with local reading history (`updated > 0`) are left untouched so
    /// opening them still prompts the user before moving (contract §5.2).
    pub(crate) fn seed_unread_local_book_from_config(
        &mut self,
        cfg: &inkread_core::sync::DbBookConfig,
    ) -> bool {
        if self.is_weread_book(&cfg.book_hash) {
            return false;
        }
        let Some(rec) = self.lib.book(&cfg.book_hash) else {
            return false;
        };
        if matches!(rec.format, aristotle_library::Format::Txt) {
            return false;
        }
        if rec.progress.as_ref().is_some_and(|p| p.updated > 0) {
            return false;
        }
        let raw_progress = cfg.to_model().progress;
        let shelf_status = self.cloud_reading_status(&cfg.book_hash);
        let normalized =
            inkread_core::cloud::normalize_cloud_progress(raw_progress, shelf_status.as_deref());
        let xpointer = cfg
            .xpointer
            .as_deref()
            .map(inkread_core::model::clean_xpointer)
            .filter(|xp| !xp.is_empty());

        match normalized {
            None => {
                if raw_progress.is_some() && xpointer.is_none() {
                    if rec.status != aristotle_library::index::Status::Unread
                        || rec.progress.is_some()
                    {
                        self.lib
                            .set_status(&cfg.book_hash, aristotle_library::index::Status::Unread);
                        return true;
                    }
                    return false;
                }
                let Some(xp) = xpointer else {
                    return false;
                };
                let fraction = rec.progress.as_ref().map_or(0.0, |p| p.fraction);
                self.lib.set_progress(
                    &cfg.book_hash,
                    aristotle_library::Progress {
                        fraction,
                        locator: aristotle_library::Locator::XPointer { xpointer: xp },
                        updated: 0,
                        source: Some("readest-cloud".into()),
                        page: None,
                    },
                );
                true
            }
            Some((cur, total)) => {
                let finished = cur >= total;
                let fraction = if finished {
                    1.0
                } else {
                    (cur as f32 / total as f32).clamp(0.01, 0.99)
                };
                let locator = match xpointer {
                    Some(xp) => aristotle_library::Locator::XPointer { xpointer: xp },
                    None => rec
                        .progress
                        .as_ref()
                        .map(|p| p.locator.clone())
                        .unwrap_or(aristotle_library::Locator::Page { index: 0 }),
                };
                self.lib.set_progress(
                    &cfg.book_hash,
                    aristotle_library::Progress {
                        fraction,
                        locator,
                        updated: 0,
                        source: Some("readest-cloud".into()),
                        page: None,
                    },
                );
                self.lib.set_status(
                    &cfg.book_hash,
                    if finished {
                        aristotle_library::index::Status::Finished
                    } else {
                        aristotle_library::index::Status::Reading
                    },
                );
                true
            }
        }
    }

    /// Seed newly downloaded / unconflicted local copies of Readest cloud books with
    /// their cloud progress percentage so Cloud, Library and Home agree.
    ///
    /// Books with local reading history (`updated > 0`) are preserved; books with no
    /// local reading timestamp (or previously seeded from cloud) follow the latest cloud
    /// state, including clearing any stale `Finished` flag when cloud is unread or in progress.
    pub(crate) fn seed_cloud_progress_into_library(&mut self) -> bool {
        let mut changed = false;
        let books = self.cloud.books.clone();
        for b in books {
            if b.deleted_at.is_some() || self.is_weread_book(&b.book_hash) {
                continue;
            }
            let Some(rec) = self.lib.book(&b.book_hash).cloned() else {
                continue;
            };
            if matches!(rec.format, aristotle_library::Format::Txt) {
                continue;
            }
            // Respect books with local reading activity.
            if rec.progress.as_ref().is_some_and(|p| p.updated > 0) {
                continue;
            }
            let normalized = inkread_core::cloud::normalize_cloud_progress(
                b.progress,
                b.reading_status.as_deref(),
            );
            match normalized {
                None => {
                    if rec.status != aristotle_library::index::Status::Unread
                        || rec.progress.is_some()
                    {
                        self.lib
                            .set_status(&b.book_hash, aristotle_library::index::Status::Unread);
                        changed = true;
                    }
                }
                Some((cur, total)) => {
                    let finished = cur >= total;
                    let fraction = if finished {
                        1.0
                    } else {
                        (cur as f32 / total as f32).clamp(0.01, 0.99)
                    };
                    let target_status = if finished {
                        aristotle_library::index::Status::Finished
                    } else {
                        aristotle_library::index::Status::Reading
                    };
                    let locator = rec
                        .progress
                        .as_ref()
                        .map(|p| p.locator.clone())
                        .unwrap_or(aristotle_library::Locator::Page { index: 0 });
                    let needs_update = rec.status != target_status
                        || rec
                            .progress
                            .as_ref()
                            .is_none_or(|p| (p.fraction - fraction).abs() >= 0.005);
                    if needs_update {
                        self.lib.set_progress(
                            &b.book_hash,
                            aristotle_library::Progress {
                                fraction,
                                locator,
                                updated: 0,
                                source: Some("readest-cloud".into()),
                                page: None,
                            },
                        );
                        self.lib.set_status(&b.book_hash, target_status);
                        changed = true;
                    }
                }
            }
        }
        changed
    }
}

fn local_status_to_cloud(status: aristotle_library::index::Status) -> &'static str {
    match status {
        aristotle_library::index::Status::Unread => "unread",
        aristotle_library::index::Status::Reading => "reading",
        aristotle_library::index::Status::Finished => "finished",
    }
}

/// Progress and finished state shown on a Readest cloud card.
///
/// When the book is downloaded locally, the local library's `status` and
/// `progress` stay authoritative so Local Library, Home and Cloud always agree
/// (including manual Mark Finished / Mark Unread, page turns, and freshly
/// downloaded unread copies).
pub(crate) fn effective_cloud_state(
    b: &CloudBook,
    rec: Option<&aristotle_library::index::BookRecord>,
) -> (Option<(u32, u32)>, bool) {
    let normalized_cloud =
        inkread_core::cloud::normalize_cloud_progress(b.progress, b.reading_status.as_deref());
    let Some(rec) = rec else {
        let finished = normalized_cloud.is_some_and(|(cur, total)| total > 1 && cur >= total);
        return (normalized_cloud, finished);
    };
    match rec.status {
        aristotle_library::index::Status::Finished => (Some((100, 100)), true),
        aristotle_library::index::Status::Unread => (None, false),
        aristotle_library::index::Status::Reading => {
            if let Some(p) = rec.progress.as_ref() {
                if p.fraction <= 0.0 {
                    return (None, false);
                }
                let pct = ((p.fraction.clamp(0.0, 1.0) * 100.0).floor() as u32).clamp(1, 99);
                return (Some((pct, 100)), false);
            }
            match normalized_cloud {
                Some((cur, total)) if total > 1 && cur > 0 && cur < total => {
                    (Some((cur, total)), false)
                }
                _ => (None, false),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_keeps_books_and_user() {
        let dir = std::env::temp_dir().join(format!(
            "aristotle-cloud-cache-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = cache_path(&dir);
        let book = CloudBook {
            book_hash: "abc".into(),
            title: "Book".into(),
            source_title: None,
            author: "Author".into(),
            format: "EPUB".into(),
            progress: Some((1, 10)),
            reading_status: None,
            cover_hash: None,
            uploaded_at: Some("2026-11-09T00:00:00Z".into()),
            deleted_at: None,
            file_key: "u/Readest/Books/abc/Book.epub".into(),
            downloaded: false,
            meta_hash: None,
            updated_at: None,
        };
        save_cache(&path, Some("user-1"), std::slice::from_ref(&book), 42);
        let (when, user, books) = load_cache(&path).unwrap();
        assert_eq!(when, 42);
        assert_eq!(user.as_deref(), Some("user-1"));
        assert_eq!(books.len(), 1);
        assert_eq!(books[0].book_hash, "abc");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn damaged_cache_is_ignored() {
        let dir = std::env::temp_dir().join(format!(
            "aristotle-cloud-bad-{}-{}",
            std::process::id(),
            now_ms()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = cache_path(&dir);
        fs::write(&path, b"not json").unwrap();
        assert!(load_cache(&path).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quota_and_auth_errors_have_their_own_words() {
        assert_eq!(
            download_error_message(&DownloadError::Cloud(CloudError::HashMismatch {
                expected: "a".into(),
                actual: "b".into(),
            })),
            tr(Msg::CloudErrHash)
        );
        assert_eq!(
            download_error_message(&DownloadError::Cloud(CloudError::TicketExpired)),
            tr(Msg::CloudErrExpired)
        );
    }

    #[test]
    fn redacted_cloud_error_hides_bodies_and_preserves_kind() {
        let http = CloudError::HttpStatus(502, "secret-token-body".into());
        assert_eq!(redacted_cloud_error(&http), "HttpStatus(502)");

        let invalid = CloudError::InvalidResponse("{\"email\":\"a@b.com\"}".into());
        assert_eq!(redacted_cloud_error(&invalid), "InvalidResponse");

        let sync_http = CloudError::Sync(inkread_core::sync::SyncError::HttpStatus(
            500,
            "sensitive-payload".into(),
        ));
        assert_eq!(redacted_cloud_error(&sync_http), "Sync(Server(HTTP 500))");
        assert_eq!(
            redacted_cloud_error(&CloudError::MissingUserId),
            "MissingUserId"
        );
    }

    #[test]
    fn effective_cloud_state_and_cache_sanitize_placeholder_progress() {
        use aristotle_library::index::Status;
        use aristotle_library::{Library, Locator, Progress, ScanOptions};

        let make_cloud = |progress: Option<(u32, u32)>| CloudBook {
            book_hash: "h1".into(),
            title: "Book".into(),
            source_title: None,
            author: "Author".into(),
            format: "EPUB".into(),
            progress,
            reading_status: None,
            cover_hash: None,
            uploaded_at: Some("2026-11-09T00:00:00Z".into()),
            deleted_at: None,
            file_key: "u/Readest/Books/h1/Book.epub".into(),
            downloaded: false,
            meta_hash: None,
            updated_at: Some("2026-11-09T00:00:00Z".into()),
        };

        // Placeholder (1, 1) without local record is unread, never finished.
        assert_eq!(
            effective_cloud_state(&make_cloud(Some((1, 1))), None),
            (None, false)
        );
        // Remote 43/100 without local record is reading 43%, not finished.
        assert_eq!(
            effective_cloud_state(&make_cloud(Some((43, 100))), None),
            (Some((43, 100)), false)
        );
        // Remote 100/100 without local record is finished.
        assert_eq!(
            effective_cloud_state(&make_cloud(Some((100, 100))), None),
            (Some((100, 100)), true)
        );

        let dir = std::env::temp_dir().join(format!(
            "aristotle-cloud-sanitize-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let books_dir = dir.join("books");
        fs::create_dir_all(&books_dir).unwrap();
        fs::write(books_dir.join("sample.txt"), b"Readest status test.").unwrap();
        let mut lib = Library::open(dir.join("data")).unwrap();
        lib.scan(&books_dir, &ScanOptions::default()).unwrap();
        let id = lib.books()[0].id.clone();

        // Local downloaded unread book overrides stale cloud finished state.
        let rec = lib.book(&id).unwrap().clone();
        assert_eq!(
            effective_cloud_state(&make_cloud(Some((100, 100))), Some(&rec)),
            (None, false)
        );

        // Local reading 52% stays reading 52%.
        lib.set_progress(
            &id,
            Progress {
                fraction: 0.52,
                locator: Locator::Page { index: 5 },
                updated: 200,
                source: None,
                page: None,
            },
        );
        let rec = lib.book(&id).unwrap().clone();
        assert_eq!(
            effective_cloud_state(&make_cloud(Some((1, 1))), Some(&rec)),
            (Some((52, 100)), false)
        );

        // Local finished overrides cloud unread.
        lib.set_status(&id, Status::Finished);
        let rec = lib.book(&id).unwrap().clone();
        assert_eq!(
            effective_cloud_state(&make_cloud(None), Some(&rec)),
            (Some((100, 100)), true)
        );

        // Cache load sanitizes legacy `(1, 1)` entries.
        let path = cache_path(&dir);
        save_cache(&path, Some("u1"), &[make_cloud(Some((1, 1)))], 10);
        let (_, _, loaded) = load_cache(&path).unwrap();
        assert_eq!(loaded[0].progress, None);

        // Explicit `reading` status prevents `(N, N)` progress from showing Finished.
        let mut reading_full = make_cloud(Some((200, 200)));
        reading_full.reading_status = Some("reading".into());
        assert_eq!(
            effective_cloud_state(&reading_full, None),
            (Some((99, 100)), false)
        );

        // Legacy unversioned cache (missing `cache_version`) clears stale unverified
        // full-progress `(200, 200)` while preserving valid in-progress `(43, 100)`.
        let legacy_json = serde_json::json!({
            "cached_at": 10,
            "user_id": "u1",
            "books": [
                make_cloud(Some((200, 200))),
                make_cloud(Some((43, 100))),
            ]
        });
        fs::write(&path, serde_json::to_vec(&legacy_json).unwrap()).unwrap();
        let (_, _, legacy_loaded) = load_cache(&path).unwrap();
        assert_eq!(legacy_loaded[0].progress, None);
        assert_eq!(legacy_loaded[1].progress, Some((43, 100)));

        // Versioned v2 cache keeps genuine finished entries intact.
        let mut v2_done = make_cloud(Some((100, 100)));
        v2_done.reading_status = Some("finished".into());
        save_cache(&path, Some("u1"), &[v2_done], 20);
        let (_, _, v2_loaded) = load_cache(&path).unwrap();
        assert_eq!(v2_loaded[0].progress, Some((100, 100)));
        assert_eq!(v2_loaded[0].reading_status.as_deref(), Some("finished"));
        let _ = fs::remove_dir_all(&dir);
    }
}
