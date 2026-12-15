// SPDX-License-Identifier: AGPL-3.0-or-later
//! Native Z-Library screen controller: session check, login/logout, keyword
//! search with pagination, relay download into the local library folder,
//! `admit_explicit_file` admission, and immediate open-to-read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_net::lan_input::{self, LanInputServer, Submission};
use aristotle_net::zlibrary::{
    fetch_entries, normalize_custom_entry, probe_entries, ZLibraryBook, ZLibraryClient,
    ZLibraryCredentials, ZLibraryDownloaded, ZLibraryEntry, ZLibraryError, ZLibraryQuota,
    ZLibrarySession, DEFAULT_SEARCH_LIMIT, MAX_DOWNLOAD,
};
use aristotle_ui::nav::{self, Tab};
use aristotle_ui::screens::booksource_shelf;
use aristotle_ui::screens::zlibrary::{
    self as ui, action as a, RowButton, ZLibraryBrowse, ZLibraryLoginForm, ZLibraryLoginOutcome,
    ZLibraryRow, ZLibrarySearchInput, ZLibrarySearchOutcome, ZLibraryShelfChrome,
    ZLibraryUrlChoice, ZLibraryView,
};
use serde::{Deserialize, Serialize};

use crate::catalogs::NetView;
use crate::net::{describe, Net, ZLibraryDone as Done};
use crate::{App, Direction, Error, Facts, Flow, Refresh, Screen, UiEvent};

const DOWNLOAD_SUBDIR: &str = "Z-Library";

/// Where leaving `Screen::ZLibrary` should return to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ZLibraryBack {
    /// Opened from `Settings → Catalogs`.
    Catalogs(usize),
    /// Opened as a Library channel.
    #[default]
    Library,
}

enum Mode {
    /// Choose a Z-Library entry before signing in or searching.
    Entries,
    /// Checking a saved session against the selected entry.
    Checking,
    Login(ZLibraryLoginForm),
    Browse,
}

impl Default for Mode {
    fn default() -> Self {
        Self::Checking
    }
}

struct DownloadJob {
    token: u64,
    key: String,
    cancel: Arc<AtomicBool>,
    percent: Option<u64>,
    admitting: bool,
}

#[derive(Clone)]
struct LocalDownload {
    path: PathBuf,
    book_hash: String,
}

#[derive(Default)]
pub(crate) struct State {
    back: ZLibraryBack,
    mode: Mode,
    /// Entries published by the cloud service, or the local fallback.
    entries: Vec<ZLibraryEntry>,
    /// User-added custom Z-Library URLs.
    custom_entries: Vec<ZLibraryEntry>,
    /// The entry the device talks to directly.
    entry: Option<ZLibraryEntry>,
    /// LAN QR input server for email/password entry.
    lan_input: Option<LanInputServer>,
    /// The device-side Z-Library session (the `remix_*` cookie pair).
    credentials: Option<ZLibraryCredentials>,
    /// Whether the saved session file was read this run.
    session_loaded: bool,
    /// Whether the entry list is being fetched.
    entries_loading: bool,
    email: String,
    quota: Option<ZLibraryQuota>,
    query: String,
    search_input: Option<ZLibrarySearchInput>,
    results: Vec<ZLibraryBook>,
    total: Option<u32>,
    remote_page: u32,
    remote_total_pages: u32,
    local_page: usize,
    pending_jump_last_local: bool,
    busy: bool,
    request_token: u64,
    message: String,
    download: Option<DownloadJob>,
    downloaded: BTreeMap<String, LocalDownload>,
}

fn describe_error(err: &ZLibraryError) -> String {
    match err {
        ZLibraryError::AuthFailed(detail) => tf!(Msg::ZlibraryError, detail = detail),
        ZLibraryError::Unauthorized(_) => tr(Msg::ZlibrarySessionExpired).to_string(),
        ZLibraryError::QuotaExceeded(_) => tr(Msg::ZlibraryQuotaExceeded).to_string(),
        ZLibraryError::Cancelled => tr(Msg::ZlibraryCancelled).to_string(),
        ZLibraryError::Http(http_err) => describe(http_err),
        ZLibraryError::InsufficientSpace { .. } => tr(Msg::CatalogsNoSpace).to_string(),
        other => tf!(Msg::ZlibraryError, detail = other.to_string()),
    }
}

fn format_book_subtitle(book: &ZLibraryBook) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let author = book.author.trim();
    if !author.is_empty() {
        parts.push(author);
    }
    let year = book.year.trim();
    if !year.is_empty() {
        parts.push(year);
    }
    let ext = book.extension.trim();
    if !ext.is_empty() {
        parts.push(ext);
    }
    let size = book.filesize.trim();
    if !size.is_empty() {
        parts.push(size);
    }
    parts.join(" · ")
}

fn format_page_label(
    remote_page: u32,
    remote_total: u32,
    local_page: usize,
    local_pages: usize,
) -> String {
    if remote_total == 0 {
        return String::new();
    }
    let base = tf!(
        Msg::ZlibraryPageOf,
        page = remote_page.max(1),
        total = remote_total.max(1)
    );
    if local_pages > 1 {
        format!("{base} ({}/{})", local_page + 1, local_pages)
    } else {
        base
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SavedZlibrarySession {
    #[serde(default)]
    entry: Option<ZLibraryEntry>,
    #[serde(default)]
    credentials: Option<ZLibraryCredentials>,
}

impl App {
    fn zlibrary_dir(&self) -> PathBuf {
        self.root.join(DOWNLOAD_SUBDIR)
    }

    fn zlibrary_page_size(&self) -> usize {
        ui::rows_per_page_with_chrome(
            self.ui.bounds().size(),
            &self.styles,
            self.zlibrary.back == ZLibraryBack::Library,
        )
    }

    fn zlibrary_session_path(&self) -> PathBuf {
        self.lib.data_dir().join("zlibrary-session.json")
    }

    /// Read the entry and cookie pair the device kept from the last run.
    fn load_zlibrary_session(&mut self) {
        if self.zlibrary.session_loaded {
            return;
        }
        self.zlibrary.session_loaded = true;
        let Ok(data) = std::fs::read(self.zlibrary_session_path()) else {
            return;
        };
        let Ok(saved) = serde_json::from_slice::<SavedZlibrarySession>(&data) else {
            return;
        };
        if let Some(entry) = saved.entry.filter(|entry| !entry.base().is_empty()) {
            self.zlibrary.entry = Some(entry);
        }
        self.zlibrary.credentials = saved.credentials;
    }

    /// Keep the selected entry and the session cookie pair across restarts.
    fn save_zlibrary_session(&self) {
        let saved = SavedZlibrarySession {
            entry: self.zlibrary.entry.clone(),
            credentials: self.zlibrary.credentials.clone(),
        };
        let Ok(data) = serde_json::to_vec_pretty(&saved) else {
            return;
        };
        let _ = aristotle_library::index::write_atomic(&self.zlibrary_session_path(), &data);
    }

    /// Client for the selected entry with the device's session attached.
    fn zlibrary_client(&self) -> Option<ZLibraryClient> {
        let entry = self.zlibrary.entry.clone()?;
        Some(
            ZLibraryClient::new(entry, Net::policy())
                .with_credentials(self.zlibrary.credentials.clone()),
        )
    }

    fn zlibrary_local_book_id(&self, book: &ZLibraryBook) -> Option<String> {
        let saved = self.zlibrary.downloaded.get(&book.key())?;
        if !saved.book_hash.is_empty() {
            if let Some(rec) = self.lib.book(&saved.book_hash) {
                return Some(rec.id.clone());
            }
        }
        let target = std::fs::canonicalize(&saved.path).unwrap_or_else(|_| saved.path.clone());
        self.lib
            .books()
            .iter()
            .find(|rec| {
                self.lib
                    .absolute_path(rec)
                    .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
                    .as_deref()
                    == Some(target.as_path())
            })
            .map(|rec| rec.id.clone())
    }

    fn zlibrary_urls_path(&self) -> PathBuf {
        self.lib.data_dir().join("zlibrary-urls.json")
    }

    fn load_zlibrary_custom_urls(&mut self) {
        let Ok(data) = std::fs::read(self.zlibrary_urls_path()) else {
            return;
        };
        if let Ok(urls) = serde_json::from_slice::<Vec<ZLibraryEntry>>(&data) {
            self.zlibrary.custom_entries =
                urls.into_iter().filter(|e| !e.base().is_empty()).collect();
        }
    }

    fn save_zlibrary_custom_urls(&self) {
        let Ok(data) = serde_json::to_vec_pretty(&self.zlibrary.custom_entries) else {
            return;
        };
        let _ = aristotle_library::index::write_atomic(&self.zlibrary_urls_path(), &data);
    }

    fn sync_login_form_entries(&mut self) {
        let selected_base = self.zlibrary.entry.as_ref().map(ZLibraryEntry::base);
        let choices: Vec<ZLibraryUrlChoice> = self
            .zlibrary
            .entries
            .iter()
            .map(|e| {
                let st = e.status_label();
                let detail = if st.is_empty() {
                    e.base()
                } else {
                    format!("{} · {st}", e.base())
                };
                ZLibraryUrlChoice {
                    label: e.label(),
                    detail,
                    selected: selected_base.as_deref() == Some(e.base().as_str()),
                }
            })
            .collect();
        let entry_label = self.zlibrary.entry.as_ref().map(ZLibraryEntry::label);
        let entry_status = self
            .zlibrary
            .entry
            .as_ref()
            .map(ZLibraryEntry::status_label)
            .filter(|s| !s.is_empty());
        if let Mode::Login(form) = &mut self.zlibrary.mode {
            form.entries = choices;
            form.entry = entry_label;
            form.entry_status = entry_status;
            form.entries_loading = self.zlibrary.entries_loading;
        }
    }

    /// Open `Screen::ZLibrary` from Settings → Catalogs or the Library channel bar.
    pub(crate) fn open_zlibrary(&mut self, back: ZLibraryBack) -> Result<(), Error> {
        match self.screen {
            Screen::Cloud(_) => self.cancel_cloud_on_leave(),
            Screen::JianguoyunShelf(_) => self.cancel_jianguoyun_on_leave(),
            _ => {}
        }
        self.zlibrary.back = back;
        self.zlibrary.search_input = None;
        self.zlibrary.message.clear();
        self.zlibrary.lan_input = None;
        self.load_zlibrary_session();
        self.load_zlibrary_custom_urls();
        if self.zlibrary.entries.is_empty() {
            let mut merged = aristotle_net::zlibrary::fallback_entries();
            for custom in &self.zlibrary.custom_entries {
                if !merged.iter().any(|e| e.base() == custom.base()) {
                    merged.push(custom.clone());
                }
            }
            self.zlibrary.entries = merged;
        }
        if self.zlibrary.entry.is_none() {
            self.zlibrary.entry = self.zlibrary.entries.first().cloned();
        }
        if self.zlibrary.credentials.is_some() && self.zlibrary.entry.is_some() {
            self.zlibrary.mode = Mode::Checking;
            self.request_zlibrary_session();
        } else {
            self.transition_zlibrary_to_login(None);
            self.request_zlibrary_entries();
        }
        self.show_zlibrary(Refresh::Full)
    }

    /// Fetch the published entry list, merge custom URLs, and probe availability/latency.
    fn request_zlibrary_entries(&mut self) {
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.entries_loading = true;
        if let Mode::Login(form) = &mut self.zlibrary.mode {
            form.entries_loading = true;
        }
        let custom = self.zlibrary.custom_entries.clone();
        let started = self.net.spawn_zlibrary(move |_| {
            let policy = Net::policy();
            let mut entries = fetch_entries(&policy);
            for c in custom {
                if !entries.iter().any(|e| e.base() == c.base()) {
                    entries.push(c);
                }
            }
            probe_entries(&mut entries, &policy);
            Done::Entries { token, entries }
        });
        if started.is_err() {
            self.zlibrary.entries_loading = false;
            if let Mode::Login(form) = &mut self.zlibrary.mode {
                form.entries_loading = false;
            }
        }
    }

    /// Check the saved session against the selected entry.
    fn request_zlibrary_session(&mut self) {
        let Some(entry) = self.zlibrary.entry.clone() else {
            self.zlibrary.mode = Mode::Entries;
            self.zlibrary.busy = false;
            return;
        };
        let credentials = self.zlibrary.credentials.clone();
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.busy = true;
        let started = self.net.spawn_zlibrary(move |_| {
            let client = ZLibraryClient::new(entry, Net::policy()).with_credentials(credentials);
            Done::Session {
                token,
                result: client.session_with_quota(),
            }
        });
        if started.is_err() {
            self.zlibrary.busy = false;
            self.zlibrary.message = tr(Msg::BooksourceError).to_string();
        }
    }

    fn request_zlibrary_login(&mut self, email: String, password: String) {
        let Some(entry) = self.zlibrary.entry.clone() else {
            self.zlibrary.mode = Mode::Entries;
            return;
        };
        let credentials = self.zlibrary.credentials.clone();
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.busy = true;
        let started = self.net.spawn_zlibrary(move |_| {
            let mut client =
                ZLibraryClient::new(entry, Net::policy()).with_credentials(credentials);
            let result = client.login(&email, &password);
            Done::Login {
                token,
                credentials: client.credentials().cloned(),
                result,
            }
        });
        if started.is_err() {
            self.zlibrary.busy = false;
            if let Mode::Login(form) = &mut self.zlibrary.mode {
                form.is_logging_in = false;
                form.error_message = Some(tr(Msg::BooksourceError).to_string());
            }
        }
    }

    fn request_zlibrary_logout(&mut self) {
        if let Some(job) = self.zlibrary.download.take() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        self.zlibrary.credentials = None;
        self.save_zlibrary_session();
        self.transition_zlibrary_to_login(Some(tr(Msg::ZlibraryLoggedOut).to_string()));
    }

    /// Leave the browse screen and show the entry list again.
    fn choose_zlibrary_entry(&mut self) -> Result<(), Error> {
        self.zlibrary.search_input = None;
        self.zlibrary.mode = Mode::Entries;
        self.zlibrary.message.clear();
        self.show_zlibrary(Refresh::Auto)
    }

    fn select_zlibrary_entry(&mut self, index: usize) -> Result<(), Error> {
        let Some(entry) = self.zlibrary.entries.get(index).cloned() else {
            return Ok(());
        };
        if self
            .zlibrary
            .credentials
            .as_ref()
            .is_some_and(|credentials| !credentials.for_entry(&entry))
        {
            self.zlibrary.credentials = None;
        }
        self.zlibrary.entry = Some(entry);
        self.zlibrary.message.clear();
        self.save_zlibrary_session();
        self.zlibrary.mode = Mode::Checking;
        self.request_zlibrary_session();
        self.show_zlibrary(Refresh::Auto)
    }

    fn request_zlibrary_search(&mut self, query: String, page: u32, jump_last_local: bool) {
        let query = query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let Some(client) = self.zlibrary_client() else {
            let _ = self.choose_zlibrary_entry();
            return;
        };
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.query = query.clone();
        self.zlibrary.search_input = None;
        self.zlibrary.busy = true;
        self.zlibrary.pending_jump_last_local = jump_last_local;
        self.zlibrary.message.clear();
        let started = self.net.spawn_zlibrary(move |_| {
            let result = client.search(&query, page, DEFAULT_SEARCH_LIMIT);
            Done::Search {
                token,
                query,
                page,
                result,
            }
        });
        if started.is_err() {
            self.zlibrary.busy = false;
            self.zlibrary.message = tr(Msg::BooksourceError).to_string();
        }
    }

    fn request_zlibrary_quota(&mut self) {
        let Some(client) = self.zlibrary_client() else {
            return;
        };
        let token = self.zlibrary.request_token;
        let _ = self.net.spawn_zlibrary(move |_| Done::Quota {
            token,
            result: client.quota(),
        });
    }

    pub(crate) fn start_zlibrary_download(&mut self, book: ZLibraryBook) {
        if self.zlibrary.download.is_some() {
            return;
        }
        let Some(client) = self.zlibrary_client() else {
            let _ = self.choose_zlibrary_entry();
            return;
        };
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        let key = book.key();
        let title = if book.title.trim().is_empty() {
            book.id.clone()
        } else {
            book.title.clone()
        };
        let dir = self.zlibrary_dir();
        let cancel = Arc::new(AtomicBool::new(false));
        let running = cancel.clone();
        let key_worker = key.clone();
        let title_worker = title.clone();
        let retry_book = book.clone();
        let started = self.net.spawn_zlibrary(move |tx| {
            let mut last_percent: Option<u64> = None;
            let mut last_sent = Instant::now();
            let result = client.download(
                &book,
                &dir,
                false,
                MAX_DOWNLOAD,
                &running,
                &mut |bytes, total| {
                    let percent = total
                        .filter(|t| *t > 0)
                        .map(|t| ((bytes.saturating_mul(100) / t).min(100) / 5) * 5);
                    let should_send = match percent {
                        Some(p) => {
                            last_percent != Some(p)
                                && last_sent.elapsed() >= Duration::from_millis(350)
                        }
                        None => last_sent.elapsed() >= Duration::from_millis(750),
                    };
                    if should_send {
                        last_percent = percent;
                        last_sent = Instant::now();
                        let _ = tx.send(Done::DownloadProgress {
                            token,
                            key: key_worker.clone(),
                            bytes,
                            total,
                        });
                    }
                },
            );
            Done::Downloaded {
                token,
                key: key_worker,
                title: title_worker,
                result,
            }
        });
        if started.is_ok() {
            self.zlibrary.message.clear();
            self.downloads.start(
                crate::downloader::DownloadChannel::ZLibrary,
                key.clone(),
                title,
                Some(cancel.clone()),
                Some(crate::downloader::RetryPayload::ZLibrary {
                    book: retry_book,
                }),
            );
            let _ = self.sync_download_status_bar(false);
            self.zlibrary.download = Some(DownloadJob {
                token,
                key,
                cancel,
                percent: None,
                admitting: false,
            });
        } else {
            self.zlibrary.message = tr(Msg::BooksourceError).to_string();
        }
    }

    fn zlibrary_row(&mut self, book: &ZLibraryBook) -> ZLibraryRow {
        let key = book.key();
        let active = self.zlibrary.download.as_ref().filter(|j| j.key == key);
        let local_id = self.zlibrary_local_book_id(book);
        let (subtitle, button) = if let Some(job) = active {
            if job.admitting {
                (tr(Msg::ZlibraryAdmitting).to_string(), None)
            } else {
                let sub = match job.percent {
                    Some(percent) => tf!(Msg::ZlibraryDownloadingPercent, percent = percent),
                    None => tr(Msg::ZlibraryDownloading).to_string(),
                };
                (sub, Some(RowButton::Cancel))
            }
        } else if local_id.is_some() {
            (format_book_subtitle(book), Some(RowButton::Open))
        } else {
            let btn = self
                .zlibrary
                .download
                .is_none()
                .then_some(RowButton::Download);
            (format_book_subtitle(book), btn)
        };
        let title = if book.title.trim().is_empty() {
            book.id.clone()
        } else {
            book.title.clone()
        };
        let cover = local_id
            .and_then(|id| self.lib.book(&id).cloned())
            .and_then(|rec| self.covers.get(&self.lib, &rec));
        ZLibraryRow {
            title,
            subtitle,
            button,
            cover,
        }
    }

    /// Build and paint `Screen::ZLibrary`.
    pub(crate) fn show_zlibrary(&mut self, refresh: Refresh) -> Result<(), Error> {
        self.with_library_channels(|app| app.show_zlibrary_with_channels(refresh))
    }

    fn show_zlibrary_with_channels(&mut self, refresh: Refresh) -> Result<(), Error> {
        let size = self.ui.bounds().size();
        let facts = Facts::status(&self.battery);
        let status = facts.status_line();
        let in_library = self.zlibrary.back == ZLibraryBack::Library;
        let chrome = in_library.then(|| ZLibraryShelfChrome {
            local_count: self.lib.books().len(),
            channels: self.channel_visibility(),
        });

        let tree = match &self.zlibrary.mode {
            Mode::Entries => {
                let details: Vec<(String, String)> = self
                    .zlibrary
                    .entries
                    .iter()
                    .map(|entry| {
                        let status = if entry.status.trim().is_empty() {
                            tr(Msg::ZlibraryEntryUnknown).to_string()
                        } else if entry.online() {
                            match entry.latency_ms {
                                Some(ms) => format!("online, {ms} ms"),
                                None => "online".to_string(),
                            }
                        } else {
                            "offline".to_string()
                        };
                        (entry.label(), format!("{} · {status}", entry.base()))
                    })
                    .collect();
                let selected_base = self.zlibrary.entry.as_ref().map(|entry| entry.base());
                let entries: Vec<ui::ZLibraryEntryView> = details
                    .iter()
                    .enumerate()
                    .map(|(i, (name, detail))| ui::ZLibraryEntryView {
                        name,
                        detail,
                        selected: selected_base.as_deref()
                            == Some(self.zlibrary.entries[i].base().as_str()),
                    })
                    .collect();
                ui::build_with_chrome(
                    &self.styles,
                    size,
                    &status,
                    &ZLibraryView::Entries(ui::ZLibraryEntries {
                        entries: &entries,
                        loading: self.zlibrary.entries_loading,
                        message: &self.zlibrary.message,
                    }),
                    chrome,
                )
            }
            Mode::Checking => ui::build_with_chrome(
                &self.styles,
                size,
                &status,
                &ZLibraryView::Checking {
                    message: &self.zlibrary.message,
                },
                chrome,
            ),
            Mode::Login(form) => ui::build_with_chrome(
                &self.styles,
                size,
                &status,
                &ZLibraryView::Login(form),
                chrome,
            ),
            Mode::Browse => {
                let per_page = self.zlibrary_page_size();
                let local_pages = self.zlibrary.results.len().div_ceil(per_page).max(1);
                self.zlibrary.local_page = self.zlibrary.local_page.min(local_pages - 1);
                let visible: Vec<ZLibraryBook> = self
                    .zlibrary
                    .results
                    .iter()
                    .skip(self.zlibrary.local_page * per_page)
                    .take(per_page)
                    .cloned()
                    .collect();
                let rows: Vec<ZLibraryRow> = visible
                    .iter()
                    .map(|b| self.zlibrary_row(b))
                    .collect();
                let page_label = format_page_label(
                    self.zlibrary.remote_page,
                    self.zlibrary.remote_total_pages,
                    self.zlibrary.local_page,
                    local_pages,
                );
                let can_prev = !self.zlibrary.busy
                    && (self.zlibrary.local_page > 0 || self.zlibrary.remote_page > 1);
                let can_next = !self.zlibrary.busy
                    && (self.zlibrary.local_page + 1 < local_pages
                        || (self.zlibrary.remote_total_pages > 0
                            && self.zlibrary.remote_page < self.zlibrary.remote_total_pages));
                let quota = self.zlibrary.quota.map(|q| (q.remaining, q.daily_limit));
                let entry_label = self
                    .zlibrary
                    .entry
                    .as_ref()
                    .map(|entry| entry.label())
                    .unwrap_or_default();
                let browse = ZLibraryBrowse {
                    email: &self.zlibrary.email,
                    entry: &entry_label,
                    quota,
                    query: &self.zlibrary.query,
                    search_input: self.zlibrary.search_input.as_ref(),
                    busy: self.zlibrary.busy,
                    message: &self.zlibrary.message,
                    total: self.zlibrary.total,
                    rows: &rows,
                    page_label: &page_label,
                    can_prev,
                    can_next,
                };
                ui::build_with_chrome(
                    &self.styles,
                    size,
                    &status,
                    &ZLibraryView::Browse(browse),
                    chrome,
                )
            }
        };

        self.ui.set_tree_with(tree, refresh);
        self.ui.layout();
        self.screen = Screen::ZLibrary;
        if in_library {
            self.section = Tab::Library;
        }
        self.render_ui()
    }

    fn reset_zlibrary_navigation(&mut self) {
        self.zlibrary.search_input = None;
        self.zlibrary.lan_input = None;
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        self.zlibrary.busy = false;
    }

    fn leave_zlibrary(&mut self) -> Result<(), Error> {
        self.reset_zlibrary_navigation();
        match self.zlibrary.back {
            ZLibraryBack::Catalogs(settings_page) => {
                self.open_network(NetView::Catalogs, settings_page)
            }
            ZLibraryBack::Library => self.show_library(Refresh::Clean),
        }
    }

    /// Turn local or remote Z-Library result pages (swipe / hardware keys / buttons).
    pub(crate) fn turn_zlibrary_page(&mut self, forward: bool) -> Result<(), Error> {
        if !matches!(self.zlibrary.mode, Mode::Browse)
            || self.zlibrary.search_input.is_some()
            || self.zlibrary.busy
        {
            return Ok(());
        }
        let per_page = self.zlibrary_page_size();
        let local_pages = self.zlibrary.results.len().div_ceil(per_page).max(1);
        if forward {
            if self.zlibrary.local_page + 1 < local_pages {
                self.zlibrary.local_page += 1;
                return self.show_zlibrary(Refresh::Clean);
            }
            if self.zlibrary.remote_total_pages > 0
                && self.zlibrary.remote_page < self.zlibrary.remote_total_pages
            {
                let next_page = self.zlibrary.remote_page.saturating_add(1);
                let query = self.zlibrary.query.clone();
                self.request_zlibrary_search(query, next_page, false);
                return self.show_zlibrary(Refresh::Auto);
            }
        } else {
            if self.zlibrary.local_page > 0 {
                self.zlibrary.local_page -= 1;
                return self.show_zlibrary(Refresh::Clean);
            }
            if self.zlibrary.remote_page > 1 {
                let prev_page = self.zlibrary.remote_page - 1;
                let query = self.zlibrary.query.clone();
                self.request_zlibrary_search(query, prev_page, true);
                return self.show_zlibrary(Refresh::Auto);
            }
        }
        Ok(())
    }

    pub(crate) fn on_zlibrary_event(&mut self, ev: UiEvent) -> Result<Flow, Error> {
        let id = match ev {
            UiEvent::Action { id, .. } => id,
            UiEvent::Swipe(Direction::Left | Direction::Up) => {
                return self.turn_zlibrary_page(true).map(|_| Flow::Continue);
            }
            UiEvent::Swipe(Direction::Right | Direction::Down) => {
                return self.turn_zlibrary_page(false).map(|_| Flow::Continue);
            }
            _ => return Ok(Flow::Continue),
        };

        if self.zlibrary.back == ZLibraryBack::Library {
            if let Some(tab) = nav::tab_of(id) {
                if tab != Tab::Library {
                    self.reset_zlibrary_navigation();
                    self.switch_section(tab)?;
                }
                return Ok(Flow::Continue);
            }
            let open_channel: Option<fn(&mut Self) -> Result<(), Error>> = match id {
                a::LOCAL => Some(|app| app.show_library(Refresh::Clean)),
                a::READEST => Some(Self::open_cloud),
                a::WEREAD => Some(Self::open_weread),
                a::JIANGUOYUN => Some(Self::open_jianguoyun),
                booksource_shelf::action::CHANNEL => Some(Self::open_booksource),
                _ => None,
            };
            if let Some(open_channel) = open_channel {
                self.reset_zlibrary_navigation();
                return open_channel(self).map(|_| Flow::Continue);
            }
        }

        // The entry picker handles its own list and the refresh button.
        if matches!(self.zlibrary.mode, Mode::Entries) {
            match id {
                a::BACK => return self.leave_zlibrary().map(|_| Flow::Continue),
                a::REFRESH_ENTRIES if !self.zlibrary.busy => {
                    self.zlibrary.message.clear();
                    self.request_zlibrary_entries();
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                id if (a::ENTRY_BASE..a::ENTRY_BASE + a::PAGE_ACTION_SLOTS).contains(&id) => {
                    let index = (id - a::ENTRY_BASE) as usize;
                    return self.select_zlibrary_entry(index).map(|_| Flow::Continue);
                }
                _ => return Ok(Flow::Continue),
            }
        }

        // "Change entry", from the login form or the browse header.
        if id == a::ENTRY {
            return self.choose_zlibrary_entry().map(|_| Flow::Continue);
        }

        // Login mode handles keyboard + URL dropdown + add-URL + LAN QR + form actions.
        let login_outcome = if let Mode::Login(form) = &mut self.zlibrary.mode {
            Some(form.handle_action(id))
        } else {
            None
        };
        if let Some(outcome) = login_outcome {
            match outcome {
                ZLibraryLoginOutcome::None => return Ok(Flow::Continue),
                ZLibraryLoginOutcome::Cancel => {
                    return self.leave_zlibrary().map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::Changed => {
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::RefreshUrls => {
                    self.request_zlibrary_entries();
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::SelectUrl(idx) => {
                    if let Some(entry) = self.zlibrary.entries.get(idx).cloned() {
                        if self
                            .zlibrary
                            .credentials
                            .as_ref()
                            .is_some_and(|c| !c.for_entry(&entry))
                        {
                            self.zlibrary.credentials = None;
                        }
                        self.zlibrary.entry = Some(entry);
                        self.save_zlibrary_session();
                        self.sync_login_form_entries();
                    }
                    return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::SaveCustomUrl(raw) => match normalize_custom_entry(&raw) {
                    Ok(entry) => {
                        if !self
                            .zlibrary
                            .custom_entries
                            .iter()
                            .any(|e| e.base() == entry.base())
                        {
                            self.zlibrary.custom_entries.push(entry.clone());
                            self.save_zlibrary_custom_urls();
                        }
                        if !self
                            .zlibrary
                            .entries
                            .iter()
                            .any(|e| e.base() == entry.base())
                        {
                            self.zlibrary.entries.push(entry.clone());
                        }
                        self.zlibrary.entry = Some(entry);
                        self.save_zlibrary_session();
                        if let Mode::Login(form) = &mut self.zlibrary.mode {
                            form.add_url_modal = None;
                        }
                        self.sync_login_form_entries();
                        return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
                    }
                    Err(err) => {
                        let msg = describe_error(&err);
                        if let Mode::Login(form) = &mut self.zlibrary.mode {
                            if let Some(modal) = &mut form.add_url_modal {
                                modal.error_message = Some(msg);
                            }
                        }
                        return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                    }
                },
                ZLibraryLoginOutcome::ToggleLanQr(open) => {
                    if open {
                        let initial_email = self.zlibrary.email.clone();
                        match LanInputServer::start(
                            lan_input::Mode::Login {
                                title: "Z-Library".into(),
                                initial_email,
                            },
                            || {},
                        ) {
                            Ok(srv) => {
                                let url = srv.url.clone();
                                self.zlibrary.lan_input = Some(srv);
                                if let Mode::Login(form) = &mut self.zlibrary.mode {
                                    form.lan_qr_url = Some(url);
                                }
                            }
                            Err(err) => {
                                if let Mode::Login(form) = &mut self.zlibrary.mode {
                                    form.error_message = Some(format!("无法启动扫码服务: {err}"));
                                }
                            }
                        }
                    } else {
                        self.zlibrary.lan_input = None;
                        if let Mode::Login(form) = &mut self.zlibrary.mode {
                            form.lan_qr_url = None;
                        }
                    }
                    return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::Submit { email, password } => {
                    self.zlibrary.lan_input = None;
                    self.zlibrary.email = email.clone();
                    self.request_zlibrary_login(email, password);
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
            }
        }

        // Checking mode only handles Back & Refresh.
        if matches!(self.zlibrary.mode, Mode::Checking) {
            match id {
                a::BACK => return self.leave_zlibrary().map(|_| Flow::Continue),
                a::REFRESH if !self.zlibrary.busy => {
                    self.zlibrary.message.clear();
                    self.request_zlibrary_session();
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                _ => return Ok(Flow::Continue),
            }
        }

        // Inline search keyboard mode in Browse.
        if let Some(search) = &mut self.zlibrary.search_input {
            match search.handle_action(id) {
                ZLibrarySearchOutcome::None => return Ok(Flow::Continue),
                ZLibrarySearchOutcome::Changed => {
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                ZLibrarySearchOutcome::Cancel => {
                    self.zlibrary.search_input = None;
                    return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
                }
                ZLibrarySearchOutcome::Submit(query) => {
                    self.request_zlibrary_search(query, 1, false);
                    return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
                }
            }
        }

        // Browse mode actions.
        match id {
            a::BACK => return self.leave_zlibrary().map(|_| Flow::Continue),
            a::LOGOUT if !self.zlibrary.busy => {
                self.request_zlibrary_logout();
                return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
            }
            a::OPEN_SEARCH if !self.zlibrary.busy => {
                let zh = aristotle_i18n::language() == "zh";
                let initial = self.zlibrary.query.clone();
                self.zlibrary.search_input = Some(ZLibrarySearchInput::new(&initial, zh));
                return self.show_zlibrary(Refresh::Full).map(|_| Flow::Continue);
            }
            a::PREV_PAGE | a::NEXT_PAGE => {
                return self
                    .turn_zlibrary_page(id == a::NEXT_PAGE)
                    .map(|_| Flow::Continue);
            }
            _ => {
                let per_page = self.zlibrary_page_size();
                if let Some(slot) = a::slot(id, a::OPEN).filter(|s| *s < per_page) {
                    let idx = self.zlibrary.local_page * per_page + slot;
                    if let Some(book) = self.zlibrary.results.get(idx).cloned() {
                        if let Some(local_id) = self.zlibrary_local_book_id(&book) {
                            return self.open_book(&local_id, None).map(|_| Flow::Continue);
                        }
                    }
                    return Ok(Flow::Continue);
                }
                if let Some(slot) = a::slot(id, a::CANCEL).filter(|s| *s < per_page) {
                    let idx = self.zlibrary.local_page * per_page + slot;
                    if let Some(book) = self.zlibrary.results.get(idx) {
                        if let Some(job) = &self.zlibrary.download {
                            if !job.admitting && job.key == book.key() {
                                job.cancel.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                    return Ok(Flow::Continue);
                }
                if let Some(slot) = a::slot(id, a::DOWNLOAD).filter(|s| *s < per_page) {
                    let idx = self.zlibrary.local_page * per_page + slot;
                    if let Some(book) = self.zlibrary.results.get(idx).cloned() {
                        self.start_zlibrary_download(book);
                        return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                    }
                }
            }
        }
        Ok(Flow::Continue)
    }

    fn apply_zlibrary_logged_in(&mut self, sess: ZLibrarySession) {
        if let Some(user) = sess.user {
            if !user.email.trim().is_empty() {
                self.zlibrary.email = user.email;
            }
        }
        if sess.quota.is_some() {
            self.zlibrary.quota = sess.quota;
        }
        self.zlibrary.mode = Mode::Browse;
        self.zlibrary.message.clear();
    }

    fn transition_zlibrary_to_login(&mut self, message: Option<String>) {
        let mut form = ZLibraryLoginForm::with_email(&self.zlibrary.email);
        form.error_message = message;
        self.zlibrary.mode = Mode::Login(form);
        self.sync_login_form_entries();
        self.zlibrary.search_input = None;
        self.zlibrary.quota = None;
        self.zlibrary.results.clear();
        self.zlibrary.total = None;
        self.zlibrary.remote_page = 0;
        self.zlibrary.remote_total_pages = 0;
        self.zlibrary.local_page = 0;
    }

    fn record_zlibrary_download(&mut self, key: String, title: String, saved: ZLibraryDownloaded) {
        let path = saved.path.clone();
        self.zlibrary.downloaded.insert(
            key.clone(),
            LocalDownload {
                path: saved.path,
                book_hash: saved.book_hash,
            },
        );
        self.zlibrary.message = tf!(Msg::ZlibraryDownloaded, title = title);
        if let Some(job) = &mut self.zlibrary.download {
            job.admitting = true;
            job.percent = Some(100);
        }
        self.downloads
            .set_admitting(crate::downloader::DownloadChannel::ZLibrary, &key);
        let _ = self.sync_download_status_bar(false);
        self.admit_explicit_file(&path);
        if self.scan_task.is_none() {
            self.zlibrary.download = None;
        }
        self.request_zlibrary_quota();
    }

    /// Called after a background scan completes so `Screen::ZLibrary` flips newly
    /// admitted downloads from "Adding to library…" to "Open".
    pub(crate) fn finish_zlibrary_admission(&mut self) -> Result<(), Error> {
        let finished = self
            .zlibrary
            .download
            .as_ref()
            .is_some_and(|job| job.admitting);
        if !finished {
            return Ok(());
        }
        let key = self.zlibrary.download.as_ref().map(|j| j.key.clone());
        self.zlibrary.download = None;
        if let Some(key) = key {
            let book_id = self
                .zlibrary
                .downloaded
                .get(&key)
                .and_then(|d| self.lib.book(&d.book_hash).map(|r| r.id.clone()));
            self.downloads.mark_completed(
                crate::downloader::DownloadChannel::ZLibrary,
                &key,
                book_id,
            );
            let _ = self.sync_download_status_bar(false);
        }
        if self.asleep.is_none()
            && self.ui.quick_panel_state().is_none()
            && matches!(self.screen, Screen::ZLibrary)
        {
            self.show_zlibrary(Refresh::Auto)?;
        }
        Ok(())
    }

    /// Poll background Z-Library worker results on the main loop.
    pub(crate) fn poll_zlibrary(&mut self) -> Result<(), Error> {
        let mut changed = false;
        let mut full_refresh = false;

        if let Some(srv) = &self.zlibrary.lan_input {
            if let Some(Submission::Login(payload)) = srv.try_recv() {
                self.zlibrary.lan_input = None;
                self.zlibrary.email = payload.email.clone();
                if let Mode::Login(form) = &mut self.zlibrary.mode {
                    form.lan_qr_url = None;
                    form.email = payload.email.clone();
                    form.password = payload.password.clone();
                    form.keyboard.committed = payload.email.clone();
                    form.is_logging_in = true;
                    form.error_message = None;
                }
                self.request_zlibrary_login(payload.email, payload.password);
                changed = true;
                full_refresh = true;
            }
        }

        let events = self.net.poll_zlibrary();
        if events.is_empty() && !changed {
            return Ok(());
        }
        for event in events {
            match event {
                Done::Entries { token, entries } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    self.zlibrary.entries_loading = false;
                    self.zlibrary.entries = entries;
                    // Keep the saved entry when the list still contains it;
                    // otherwise pick the fastest online entry.
                    self.zlibrary.entry = self
                        .zlibrary
                        .entry
                        .as_ref()
                        .and_then(|current| {
                            self.zlibrary
                                .entries
                                .iter()
                                .find(|entry| entry.base() == current.base())
                                .cloned()
                        })
                        .or_else(|| {
                            self.zlibrary
                                .entries
                                .iter()
                                .find(|entry| entry.online())
                                .cloned()
                        })
                        .or_else(|| self.zlibrary.entries.first().cloned());
                    if matches!(self.zlibrary.mode, Mode::Entries) {
                        self.transition_zlibrary_to_login(None);
                    } else {
                        self.sync_login_form_entries();
                    }
                    changed = true;
                    full_refresh = true;
                }
                Done::Session { token, result } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    changed = true;
                    match result {
                        Ok(sess) if sess.logged_in => {
                            let was_browse = matches!(self.zlibrary.mode, Mode::Browse);
                            self.apply_zlibrary_logged_in(sess);
                            full_refresh |= !was_browse;
                        }
                        Ok(_) => {
                            self.transition_zlibrary_to_login(None);
                            full_refresh = true;
                        }
                        Err(err) => {
                            let msg = describe_error(&err);
                            self.transition_zlibrary_to_login(Some(msg));
                            full_refresh = true;
                        }
                    }
                }
                Done::Login {
                    token,
                    credentials,
                    result,
                } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    changed = true;
                    match result {
                        Ok(sess) => {
                            if let Some(credentials) = credentials {
                                let upgraded_base =
                                    credentials.entry_url.trim().trim_end_matches('/');
                                if !upgraded_base.is_empty()
                                    && self
                                        .zlibrary
                                        .entry
                                        .as_ref()
                                        .map(ZLibraryEntry::base)
                                        .as_deref()
                                        != Some(upgraded_base)
                                {
                                    if let Ok(mut upgraded_entry) =
                                        normalize_custom_entry(upgraded_base)
                                    {
                                        upgraded_entry.status = "online".into();
                                        if !self
                                            .zlibrary
                                            .entries
                                            .iter()
                                            .any(|e| e.base() == upgraded_entry.base())
                                        {
                                            self.zlibrary.entries.push(upgraded_entry.clone());
                                        }
                                        self.zlibrary.entry = Some(upgraded_entry);
                                    }
                                }
                                self.zlibrary.credentials = Some(credentials);
                                self.save_zlibrary_session();
                            }
                            self.apply_zlibrary_logged_in(sess);
                            full_refresh = true;
                        }
                        Err(err) => {
                            let msg = describe_error(&err);
                            if let Mode::Login(form) = &mut self.zlibrary.mode {
                                form.is_logging_in = false;
                                form.error_message = Some(msg);
                            } else {
                                self.transition_zlibrary_to_login(Some(msg));
                                full_refresh = true;
                            }
                        }
                    }
                }
                Done::Search {
                    token,
                    query,
                    page,
                    result,
                } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    changed = true;
                    match result {
                        Ok(resp) => {
                            self.zlibrary.query = query;
                            self.zlibrary.total = Some(resp.total);
                            self.zlibrary.remote_page = resp.page.max(page);
                            self.zlibrary.remote_total_pages = resp.total_pages.max(1);
                            self.zlibrary.results = resp.items;
                            let per_page = self.zlibrary_page_size();
                            let local_pages = self.zlibrary.results.len().div_ceil(per_page).max(1);
                            self.zlibrary.local_page = if self.zlibrary.pending_jump_last_local {
                                local_pages - 1
                            } else {
                                0
                            };
                            self.zlibrary.pending_jump_last_local = false;
                            self.zlibrary.message.clear();
                        }
                        Err(ZLibraryError::Unauthorized(_)) => {
                            self.zlibrary.pending_jump_last_local = false;
                            self.transition_zlibrary_to_login(Some(
                                tr(Msg::ZlibrarySessionExpired).to_string(),
                            ));
                            full_refresh = true;
                        }
                        Err(err) => {
                            self.zlibrary.pending_jump_last_local = false;
                            self.zlibrary.message = describe_error(&err);
                        }
                    }
                }
                Done::Quota { token, result } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    if let Ok(quota) = result {
                        self.zlibrary.quota = Some(quota);
                        changed = true;
                    }
                }
                Done::DownloadProgress {
                    token,
                    key,
                    bytes,
                    total,
                } => {
                    if let Some(job) = &mut self.zlibrary.download {
                        if job.token == token && job.key == key && !job.admitting {
                            job.percent = total
                                .filter(|t| *t > 0)
                                .map(|t| (bytes.saturating_mul(100) / t).min(100));
                            self.downloads.update_progress(
                                crate::downloader::DownloadChannel::ZLibrary,
                                &key,
                                crate::downloader::DownloadProgress::Bytes {
                                    received: bytes,
                                    total,
                                },
                            );
                            let _ = self.sync_download_status_bar(true);
                            changed = true;
                        }
                    }
                }
                Done::Downloaded {
                    token,
                    key,
                    title,
                    result,
                } => {
                    let matches_active = self
                        .zlibrary
                        .download
                        .as_ref()
                        .is_some_and(|j| j.token == token && j.key == key);
                    if !matches_active {
                        continue;
                    }
                    let was_cancelled = self
                        .zlibrary
                        .download
                        .as_ref()
                        .is_some_and(|j| j.cancel.load(Ordering::Relaxed));
                    changed = true;
                    match result {
                        Ok(saved) => self.record_zlibrary_download(key, title, saved),
                        Err(ZLibraryError::Unauthorized(_)) => {
                            self.zlibrary.download = None;
                            let msg = tr(Msg::ZlibrarySessionExpired).to_string();
                            self.downloads.mark_failed(
                                crate::downloader::DownloadChannel::ZLibrary,
                                &key,
                                msg.clone(),
                            );
                            let _ = self.sync_download_status_bar(false);
                            self.transition_zlibrary_to_login(Some(msg));
                            full_refresh = true;
                        }
                        Err(err) => {
                            self.zlibrary.download = None;
                            let msg = describe_error(&err);
                            if was_cancelled {
                                self.downloads.mark_cancelled(
                                    crate::downloader::DownloadChannel::ZLibrary,
                                    &key,
                                );
                            } else {
                                self.downloads.mark_failed(
                                    crate::downloader::DownloadChannel::ZLibrary,
                                    &key,
                                    msg.clone(),
                                );
                            }
                            let _ = self.sync_download_status_bar(false);
                            self.zlibrary.message = msg;
                        }
                    }
                }
            }
        }
        if changed
            && self.asleep.is_none()
            && self.ui.quick_panel_state().is_none()
            && matches!(self.screen, Screen::ZLibrary)
        {
            self.show_zlibrary(if full_refresh {
                Refresh::Full
            } else {
                Refresh::Auto
            })?;
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub(crate) fn zlibrary_has_downloaded_path(&self, path: &Path) -> bool {
        self.zlibrary
            .downloaded
            .values()
            .any(|entry| entry.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_book_subtitle_and_page_labels() {
        let book = ZLibraryBook {
            id: "10".into(),
            hash: "beef".into(),
            title: "三体".into(),
            author: "刘慈欣".into(),
            year: "2008".into(),
            extension: "EPUB".into(),
            filesize: "1.45 MB".into(),
            ..Default::default()
        };
        assert_eq!(
            format_book_subtitle(&book),
            "刘慈欣 · 2008 · EPUB · 1.45 MB"
        );

        aristotle_i18n::with_language("zh", || {
            assert_eq!(format_page_label(1, 3, 0, 1), "第 1/3 页");
            assert_eq!(format_page_label(2, 5, 1, 3), "第 2/5 页 (2/3)");
            assert_eq!(format_page_label(0, 0, 0, 1), "");
        });
    }

    #[test]
    fn maps_zlibrary_errors_to_localized_messages() {
        aristotle_i18n::with_language("zh", || {
            assert_eq!(
                describe_error(&ZLibraryError::QuotaExceeded("limit".into())),
                tr(Msg::ZlibraryQuotaExceeded)
            );
            assert_eq!(
                describe_error(&ZLibraryError::Unauthorized("expired".into())),
                tr(Msg::ZlibrarySessionExpired)
            );
            assert_eq!(
                describe_error(&ZLibraryError::Cancelled),
                tr(Msg::ZlibraryCancelled)
            );
        });
    }
}
