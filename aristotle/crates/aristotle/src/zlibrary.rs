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
use aristotle_net::store::BookSourceSettings;
use aristotle_net::zlibrary::{
    ZLibraryBook, ZLibraryClient, ZLibraryDownloaded, ZLibraryError, ZLibraryQuota,
    ZLibrarySession, DEFAULT_SEARCH_LIMIT, MAX_DOWNLOAD,
};
use aristotle_ui::nav::{self, Tab};
use aristotle_ui::screens::booksource_shelf;
use aristotle_ui::screens::zlibrary::{
    self as ui, action as a, RowButton, ZLibraryBrowse, ZLibraryLoginForm, ZLibraryLoginOutcome,
    ZLibraryRow, ZLibrarySearchInput, ZLibrarySearchOutcome, ZLibraryShelfChrome, ZLibraryView,
};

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

    fn persist_zlibrary_device_token(&mut self, token: Option<String>) {
        let Some(token) = token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
        else {
            return;
        };
        let mut accounts = self.net.accounts.clone();
        let settings = accounts
            .booksource
            .get_or_insert_with(|| BookSourceSettings::official(""));
        if settings.device_token == token {
            return;
        }
        settings.device_token = token;
        if accounts.save(&self.net.paths.state).is_ok() {
            self.net.accounts = accounts;
        }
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
        if !matches!(self.zlibrary.mode, Mode::Browse) {
            self.zlibrary.mode = Mode::Checking;
        }
        self.request_zlibrary_session();
        self.show_zlibrary(Refresh::Full)
    }

    fn request_zlibrary_session(&mut self) {
        let config = self.booksource_config();
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.busy = true;
        let started = self.net.spawn_zlibrary(move |_| {
            let mut client = ZLibraryClient::new(config, Net::policy());
            let mut new_device_token = match client.ensure_registered("Moyue Kindle") {
                Ok(tok) => tok,
                Err(err) => {
                    return Done::Session {
                        token,
                        new_device_token: None,
                        result: Err(err),
                    };
                }
            };
            let result = match client.session_with_quota() {
                Err(ZLibraryError::Unauthorized(_)) => match client.reregister("Moyue Kindle") {
                    Ok(fresh) => {
                        new_device_token = Some(fresh);
                        client.session_with_quota()
                    }
                    Err(err) => Err(err),
                },
                other => other,
            };
            Done::Session {
                token,
                new_device_token,
                result,
            }
        });
        if started.is_err() {
            self.zlibrary.busy = false;
            self.zlibrary.message = tr(Msg::BooksourceError).to_string();
        }
    }

    fn request_zlibrary_login(&mut self, email: String, password: String) {
        let config = self.booksource_config();
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.busy = true;
        let started = self.net.spawn_zlibrary(move |_| {
            let mut client = ZLibraryClient::new(config, Net::policy());
            let mut new_device_token = match client.ensure_registered("Moyue Kindle") {
                Ok(tok) => tok,
                Err(err) => {
                    return Done::Login {
                        token,
                        new_device_token: None,
                        result: Err(err),
                    };
                }
            };
            let result = match client.login(&email, &password) {
                Err(ZLibraryError::Unauthorized(_)) => match client.reregister("Moyue Kindle") {
                    Ok(fresh) => {
                        new_device_token = Some(fresh);
                        client.login(&email, &password)
                    }
                    Err(err) => Err(err),
                },
                other => other,
            };
            Done::Login {
                token,
                new_device_token,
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
        let config = self.booksource_config();
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.busy = true;
        let started = self.net.spawn_zlibrary(move |_| {
            let client = ZLibraryClient::new(config, Net::policy());
            Done::Logout {
                token,
                result: client.logout(),
            }
        });
        if started.is_err() {
            self.zlibrary.busy = false;
            self.zlibrary.message = tr(Msg::BooksourceError).to_string();
        }
    }

    fn request_zlibrary_search(&mut self, query: String, page: u32, jump_last_local: bool) {
        let query = query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let config = self.booksource_config();
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.zlibrary.request_token = self.zlibrary.request_token.wrapping_add(1);
        let token = self.zlibrary.request_token;
        self.zlibrary.query = query.clone();
        self.zlibrary.search_input = None;
        self.zlibrary.busy = true;
        self.zlibrary.pending_jump_last_local = jump_last_local;
        self.zlibrary.message.clear();
        let started = self.net.spawn_zlibrary(move |_| {
            let client = ZLibraryClient::new(config, Net::policy());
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
        let config = self.booksource_config();
        let token = self.zlibrary.request_token;
        let _ = self.net.spawn_zlibrary(move |_| {
            let client = ZLibraryClient::new(config, Net::policy());
            Done::Quota {
                token,
                result: client.quota(),
            }
        });
    }

    fn start_zlibrary_download(&mut self, book: ZLibraryBook) {
        if self.zlibrary.download.is_some() {
            return;
        }
        let config = self.booksource_config();
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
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
        let started = self.net.spawn_zlibrary(move |tx| {
            let client = ZLibraryClient::new(config, Net::policy());
            let mut last_percent: Option<u64> = None;
            let mut last_sent = Instant::now();
            let result = client.download(
                &book,
                &dir,
                true,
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

    fn zlibrary_row(&self, book: &ZLibraryBook) -> ZLibraryRow {
        let key = book.key();
        let active = self.zlibrary.download.as_ref().filter(|j| j.key == key);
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
        } else if self.zlibrary_local_book_id(book).is_some() {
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
        ZLibraryRow {
            title,
            subtitle,
            button,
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
                let rows: Vec<ZLibraryRow> = self
                    .zlibrary
                    .results
                    .iter()
                    .skip(self.zlibrary.local_page * per_page)
                    .take(per_page)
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
                let browse = ZLibraryBrowse {
                    email: &self.zlibrary.email,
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

        // Login mode handles keyboard + form actions directly.
        if let Mode::Login(form) = &mut self.zlibrary.mode {
            match form.handle_action(id) {
                ZLibraryLoginOutcome::None => return Ok(Flow::Continue),
                ZLibraryLoginOutcome::Cancel => {
                    return self.leave_zlibrary().map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::Changed => {
                    return self.show_zlibrary(Refresh::Auto).map(|_| Flow::Continue);
                }
                ZLibraryLoginOutcome::Submit { email, password } => {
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
            key,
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
        self.zlibrary.download = None;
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
        let events = self.net.poll_zlibrary();
        if events.is_empty() {
            return Ok(());
        }
        let mut changed = false;
        let mut full_refresh = false;
        for event in events {
            match event {
                Done::Session {
                    token,
                    new_device_token,
                    result,
                } => {
                    self.persist_zlibrary_device_token(new_device_token);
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
                            if matches!(self.zlibrary.mode, Mode::Checking) {
                                self.zlibrary.message = msg;
                            } else {
                                self.transition_zlibrary_to_login(Some(msg));
                                full_refresh = true;
                            }
                        }
                    }
                }
                Done::Login {
                    token,
                    new_device_token,
                    result,
                } => {
                    self.persist_zlibrary_device_token(new_device_token);
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    changed = true;
                    match result {
                        Ok(sess) => {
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
                Done::Logout { token, result } => {
                    if token != self.zlibrary.request_token {
                        continue;
                    }
                    self.zlibrary.busy = false;
                    changed = true;
                    match result {
                        Ok(()) => {
                            self.transition_zlibrary_to_login(Some(
                                tr(Msg::ZlibraryLoggedOut).to_string(),
                            ));
                            full_refresh = true;
                        }
                        Err(err) => {
                            self.zlibrary.message = describe_error(&err);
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
                    changed = true;
                    match result {
                        Ok(saved) => self.record_zlibrary_download(key, title, saved),
                        Err(ZLibraryError::Unauthorized(_)) => {
                            self.zlibrary.download = None;
                            self.transition_zlibrary_to_login(Some(
                                tr(Msg::ZlibrarySessionExpired).to_string(),
                            ));
                            full_refresh = true;
                        }
                        Err(err) => {
                            self.zlibrary.download = None;
                            self.zlibrary.message = describe_error(&err);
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
