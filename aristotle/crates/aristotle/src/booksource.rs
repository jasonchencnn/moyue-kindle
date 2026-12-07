// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cloud BookSource requests, pairing, and library admission.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_net::booksource::{
    download_epub_from_task, BookSourceTransport, DownloadedEpub, MAX_DOWNLOAD,
};
use aristotle_net::store::BookSourceSettings;
use aristotle_ui::screens::booksource_shelf::{self as ui, action as a, View};
use inkread_core::booksource::{
    BookSourceClient, BookSourceConfig, BookSourceError, BookTocResponse, BookUpdateInfo,
    BuildEpubRequest, BuildTaskStatus, CheckUpdateBook, RegisterDeviceResponse, SearchBook,
    SearchResponse, SourceSummary,
};
use serde::{Deserialize, Serialize};

use crate::net::{BookSourceDone as Done, Net};
use crate::{
    scan_root, App, Direction, Error, Facts, Flow, Refresh, Screen, SearchSource, UiEvent,
};

const FOLDER: &str = "booksource";
const MAP_FILE: &str = "booksource-channel.json";
const FILTER_FILE: &str = "booksource-filter.json";
const STAGING: &str = ".incoming";

#[derive(Clone, Serialize, Deserialize)]
struct CachedBook {
    book: SearchBook,
    hash: String,
    filename: String,
    chapters: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    staged: Option<String>,
}

fn staging_dir(dir: &Path) -> std::io::Result<PathBuf> {
    let staging = dir.join(STAGING);
    match fs::symlink_metadata(&staging) {
        Ok(meta) if meta.is_dir() => Ok(staging),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(staging),
        Err(err) => Err(err),
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid EPUB staging directory",
        )),
    }
}

fn epub_path(dir: &Path, filename: &str) -> Option<PathBuf> {
    let path = Path::new(filename);
    (path.file_name()?.to_str()? == filename && path.extension().is_some_and(|ext| ext == "epub"))
        .then(|| dir.join(filename))
}

impl CachedBook {
    fn path(&self, dir: &Path) -> Option<PathBuf> {
        epub_path(dir, &self.filename)
    }

    fn publish(&self, dir: &Path) -> std::io::Result<()> {
        let Some(staged) = &self.staged else {
            return Ok(());
        };
        let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid EPUB path");
        let target = self.path(dir).ok_or_else(invalid)?;
        let staged = epub_path(&staging_dir(dir)?, staged).ok_or_else(invalid)?;
        match fs::rename(&staged, &target) {
            // A previous run may have completed the rename before recording it.
            Err(err)
                if err.kind() == std::io::ErrorKind::NotFound
                    && aristotle_library::id::partial_md5(&target)
                        .is_ok_and(|hash| hash == self.hash) =>
            {
                Ok(())
            }
            result => result,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BookQuery {
    Search(String, Vec<String>),
    Explore(String, String),
}

enum Request {
    Sources,
    Pair,
    Books(BookQuery, u32),
    Toc(Box<SearchBook>),
    Updates(Vec<CheckUpdateBook>),
}

pub(crate) enum Response {
    Sources(Vec<SourceSummary>),
    Registered(RegisterDeviceResponse, bool),
    Books(BookQuery, u32, SearchResponse),
    Toc(Box<SearchBook>, BookTocResponse),
    Updates(Vec<BookUpdateInfo>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Progress {
    Building(usize, usize),
    Downloading(Option<u64>),
}

struct Transfer {
    book: SearchBook,
    cancel: Arc<AtomicBool>,
    progress: Progress,
    downloaded: Option<(DownloadedEpub, usize)>,
    admission: Option<CachedBook>,
    replaced_id: Option<String>,
}

struct Pairing {
    url: String,
    code: String,
    expires_at: i64,
}

#[derive(Default)]
pub(crate) struct State {
    view: View,
    page: usize,
    sources: Vec<SourceSummary>,
    selected_sources: BTreeSet<String>,
    filter_dirty: bool,
    results: Vec<SearchBook>,
    query: Option<BookQuery>,
    remote_page: u32,
    remote_more: bool,
    toc: Option<(Box<SearchBook>, BookTocResponse)>,
    pairing: Option<Pairing>,
    show_pairing: bool,
    busy: bool,
    loaded: bool,
    message: Option<Msg>,
    cache: BTreeMap<String, CachedBook>,
    updates: HashSet<String>,
    transfer: Option<Transfer>,
}

enum Item<'a> {
    Source(&'a SourceSummary),
    Explore(
        &'a SourceSummary,
        &'a inkread_core::booksource::ExploreCategory,
    ),
    Book(&'a SearchBook),
    Chapter(&'a str),
}

impl State {
    pub(crate) fn load(dir: &Path) -> Self {
        let cache = fs::read(dir.join(MAP_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let selected_sources = fs::read(dir.join(FILTER_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice::<Vec<String>>(&data).ok())
            .map(|urls| {
                urls.into_iter()
                    .map(|url| url.trim().to_owned())
                    .filter(|url| !url.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            cache,
            selected_sources,
            ..Self::default()
        }
    }

    pub(crate) fn save_filter(&self, dir: &Path) -> Result<(), Error> {
        let urls: Vec<&str> = self.selected_sources.iter().map(String::as_str).collect();
        aristotle_library::index::write_atomic(
            &dir.join(FILTER_FILE),
            &serde_json::to_vec(&urls)?,
        )?;
        Ok(())
    }

    pub(crate) fn selected_source_list(&self) -> Vec<String> {
        self.selected_sources.iter().cloned().collect()
    }

    pub(crate) fn is_source_selected(&self, source_url: &str) -> bool {
        self.selected_sources.contains(source_url.trim())
    }

    /// Toggle `source_url` in the active filter set. Returns `true` if now selected.
    pub(crate) fn toggle_source(&mut self, source_url: &str) -> bool {
        let trimmed = source_url.trim();
        if trimmed.is_empty() {
            return false;
        }
        let added = if self.selected_sources.remove(trimmed) {
            false
        } else {
            self.selected_sources.insert(trimmed.to_owned())
        };
        if matches!(self.query, Some(BookQuery::Search(..))) {
            self.filter_dirty = true;
        }
        added
    }

    /// Clear all selected source filters (reverts to matching all enabled sources).
    /// Returns `true` if any selection was cleared.
    pub(crate) fn clear_selected_sources(&mut self) -> bool {
        if self.selected_sources.is_empty() {
            return false;
        }
        self.selected_sources.clear();
        if matches!(self.query, Some(BookQuery::Search(..))) {
            self.filter_dirty = true;
        }
        true
    }

    /// Retain only selected sources that still exist and are enabled in `self.sources`.
    /// Returns `true` if any stale or disabled entries were removed.
    pub(crate) fn prune_selected_sources(&mut self) -> bool {
        let enabled: HashSet<&str> = self
            .sources
            .iter()
            .filter(|s| s.enabled)
            .map(|s| s.source_url.as_str())
            .collect();
        let before = self.selected_sources.len();
        self.selected_sources
            .retain(|url| enabled.contains(url.as_str()));
        let changed = self.selected_sources.len() != before;
        if changed && matches!(self.query, Some(BookQuery::Search(..))) {
            self.filter_dirty = true;
        }
        changed
    }

    pub(crate) fn filter_summary(&self) -> String {
        match self.selected_sources.len() {
            0 => tr(Msg::BooksourceFilterAll).into(),
            1 => {
                let url = self
                    .selected_sources
                    .iter()
                    .next()
                    .expect("selected_sources has exactly one entry");
                let name = self
                    .sources
                    .iter()
                    .find(|s| s.source_url == *url && !s.source_name.trim().is_empty())
                    .map(|s| s.source_name.as_str())
                    .unwrap_or(url.as_str());
                tf!(Msg::BooksourceFilterSingle, name = name)
            }
            count => tf!(Msg::BooksourceFilterCount, count = count),
        }
    }

    fn items(&self) -> impl Iterator<Item = Item<'_>> {
        let sources = self
            .sources
            .iter()
            .filter(|s| s.enabled)
            .flat_map(|source| {
                std::iter::once(Item::Source(source)).chain(
                    source
                        .explore_categories
                        .iter()
                        .map(move |cat| Item::Explore(source, cat)),
                )
            });
        let results = self.results.iter().map(Item::Book);
        let chapters = self.toc.iter().flat_map(|(_, toc)| {
            toc.chapters
                .iter()
                .map(|chapter| Item::Chapter(&chapter.title))
        });
        sources
            .filter(move |_| self.view == View::Sources)
            .chain(results.filter(move |_| self.view == View::Results))
            .chain(chapters.filter(move |_| self.view == View::Toc))
    }

    fn select_view(&mut self, view: View) {
        self.view = view;
        self.page = 0;
        self.message = None;
    }

    fn remote_pager(&self) -> bool {
        self.view == View::Results && (self.remote_page > 1 || self.remote_more)
    }

    fn pairing_visible(&self) -> bool {
        self.show_pairing && self.pairing.is_some()
    }

    fn sources_match_selected(&self, sources: &[String]) -> bool {
        let normalized: BTreeSet<&str> = sources
            .iter()
            .map(String::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
            .collect();
        normalized.len() == self.selected_sources.len()
            && normalized
                .iter()
                .all(|url| self.selected_sources.contains(*url))
    }

    fn refresh_request(&self) -> Request {
        match self.view {
            View::Sources => Request::Sources,
            View::Results => match self.query.clone() {
                Some(BookQuery::Search(text, _)) if self.filter_dirty => {
                    Request::Books(BookQuery::Search(text, self.selected_source_list()), 1)
                }
                Some(query) => Request::Books(query, self.remote_page),
                None => Request::Sources,
            },
            View::Toc => match self.toc.as_ref() {
                Some((book, _)) => Request::Toc(book.clone()),
                None => Request::Sources,
            },
        }
    }

    fn research_request(&self) -> Option<Request> {
        match &self.query {
            Some(BookQuery::Search(text, _)) => Some(Request::Books(
                BookQuery::Search(text.clone(), self.selected_source_list()),
                1,
            )),
            _ => None,
        }
    }

    fn remote_page_request(&self, next: bool) -> Option<Request> {
        let query = self.query.clone()?;
        let can_turn = if next {
            self.remote_more
        } else {
            self.remote_page > 1
        };
        if !can_turn {
            return None;
        }
        if self.filter_dirty {
            if let BookQuery::Search(text, _) = query {
                return Some(Request::Books(
                    BookQuery::Search(text, self.selected_source_list()),
                    1,
                ));
            }
        }
        let target_page = if next {
            self.remote_page.saturating_add(1)
        } else {
            self.remote_page - 1
        };
        Some(Request::Books(query, target_page))
    }

    fn apply_books_response(&mut self, query: BookQuery, page: u32, result: SearchResponse) {
        self.select_view(View::Results);
        match &query {
            BookQuery::Search(_, sources) => {
                if self.sources_match_selected(sources) {
                    self.filter_dirty = false;
                }
            }
            BookQuery::Explore(_, _) => {
                self.filter_dirty = false;
            }
        }
        self.query = Some(query);
        self.remote_page = page;
        self.remote_more = result.has_more;
        self.results = result.books;
    }

    fn apply_request_error(&mut self) {
        self.show_pairing = false;
        self.message = Some(Msg::BooksourceError);
    }
}

fn request<T: inkread_core::sync::HttpTransport>(
    client: &BookSourceClient<T>,
    operation: Request,
) -> Result<Response, BookSourceError> {
    match operation {
        Request::Sources if client.config().token().is_none() => client
            .register_device("Moyue Kindle")
            .map(|reply| Response::Registered(reply, false)),
        Request::Sources => client
            .list_sources()
            .map(|reply| Response::Sources(reply.sources)),
        Request::Pair => client
            .register_device("Moyue Kindle")
            .map(|reply| Response::Registered(reply, true)),
        Request::Books(query, page) => {
            let reply = match &query {
                BookQuery::Search(text, sources) => client.search_in_sources(text, sources, page),
                BookQuery::Explore(source, category) => client.explore(source, category, page),
            }?;
            Ok(Response::Books(query, page, reply))
        }
        Request::Toc(book) => {
            let toc = client.get_book_toc(&book.source_url, &book.book_url)?;
            Ok(Response::Toc(book, toc))
        }
        Request::Updates(books) => client
            .check_updates(&books)
            .map(|reply| Response::Updates(reply.updates)),
    }
}

fn download(
    config: BookSourceConfig,
    book: SearchBook,
    dir: PathBuf,
    cancel: &AtomicBool,
    tx: &crate::wake::Sender<Done>,
) -> Result<(DownloadedEpub, usize), String> {
    let policy = Net::policy();
    let client = BookSourceClient::new(config, BookSourceTransport::new(policy.clone()));
    let mut task = client
        .start_build_epub(&BuildEpubRequest {
            source_url: book.source_url,
            book_url: book.book_url,
            name: book.name.clone(),
            author: book.author,
            start_chapter: 0,
            end_chapter: None,
        })
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    let mut last = None;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        if !task.source_book_key.is_empty() && task.source_book_key != book.source_book_key {
            return Err("EPUB task belongs to another book".into());
        }
        match task.status {
            BuildTaskStatus::Ready => break,
            BuildTaskStatus::Failed => return Err("EPUB build failed".into()),
            BuildTaskStatus::Pending | BuildTaskStatus::Running => {}
        }
        if Instant::now() >= deadline {
            return Err("EPUB build timed out".into());
        }
        let progress = Progress::Building(task.done_chapters, task.total_chapters);
        if last != Some(progress) {
            let _ = tx.send(Done::Progress(progress));
            last = Some(progress);
        }
        for _ in 0..20 {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        task = client
            .get_build_epub_status(&task.task_id)
            .map_err(|e| e.to_string())?;
    }

    let mut last = None;
    let mut last_update = Instant::now();
    let _ = tx.send(Done::Progress(Progress::Downloading(None)));
    let downloaded = download_epub_from_task(
        policy,
        client.config(),
        &task,
        &book.name,
        &dir,
        MAX_DOWNLOAD,
        cancel,
        &mut |bytes, total| {
            let percent = total
                .filter(|total| *total > 0)
                .map(|total| ((bytes.saturating_mul(100) / total).min(100) / 5) * 5);
            if let Some(percent) = percent
                .filter(|p| last != Some(*p) && last_update.elapsed() >= Duration::from_millis(400))
            {
                let _ = tx.send(Done::Progress(Progress::Downloading(Some(percent))));
                last = Some(percent);
                last_update = Instant::now();
            }
        },
    )
    .map_err(|e| e.to_string())?;
    if let Err(e) = aristotle_library::epub::extract(&downloaded.path, false) {
        let _ = fs::remove_file(&downloaded.path);
        return Err(e.to_string());
    }
    Ok((downloaded, task.total_chapters))
}

impl App {
    fn booksource_dir(&self) -> PathBuf {
        scan_root(&self.root).join(FOLDER)
    }

    pub(crate) fn booksource_config(&mut self) -> BookSourceConfig {
        let id = self.net.accounts.device_id().to_ascii_uppercase();
        self.net
            .accounts
            .booksource
            .as_ref()
            .map(|settings| settings.to_core_config(&id))
            .unwrap_or_else(|| BookSourceConfig::official(id, None))
    }

    fn request_booksource(&mut self, operation: Request) {
        if self.booksource.busy {
            return;
        }
        let config = self.booksource_config();
        if config.token().is_none() && self.net.accounts.save(&self.net.paths.state).is_err() {
            self.booksource.message = Some(Msg::BooksourceError);
            return;
        }
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.booksource.message = None;
        self.booksource.busy = self
            .net
            .spawn_booksource(move |_| {
                let client = BookSourceClient::new(config, BookSourceTransport::new(Net::policy()));
                Done::Request(request(&client, operation))
            })
            .is_ok();
        if !self.booksource.busy {
            self.booksource.message = Some(Msg::BooksourceError);
        }
    }

    pub(crate) fn open_booksource(&mut self) -> Result<(), Error> {
        if !self.prefs.enable_booksource {
            return self.show_library(Refresh::Full);
        }
        match self.screen {
            Screen::Cloud(_) => self.cancel_cloud_on_leave(),
            Screen::JianguoyunShelf(_) => self.cancel_jianguoyun_on_leave(),
            _ => {}
        }
        self.restore_booksource_admission();
        if !self.booksource.loaded {
            self.request_booksource(Request::Sources);
        }
        self.show_booksource(Refresh::Full)
    }

    fn booksource_page_size(&self) -> usize {
        ui::rows_per_page(
            self.ui.bounds().size(),
            &self.styles,
            self.booksource.view == View::Toc && self.booksource.toc.is_some(),
            self.booksource.remote_pager(),
        )
    }

    fn booksource_local_id(&self, book: &SearchBook) -> Option<&str> {
        let cached = self.booksource.cache.get(&book.source_book_key)?;
        self.booksource_record_at(cached)
            .filter(|record| matches_hash(&record.id, &cached.hash))
            .map(|record| record.id.as_str())
    }

    fn booksource_record_at(
        &self,
        cached: &CachedBook,
    ) -> Option<&aristotle_library::index::BookRecord> {
        let path = cached.path(&self.booksource_dir())?;
        if !path.is_file() {
            return None;
        }
        let relative = crate::scan_scope::relative_path(&scan_root(&self.root), &path);
        self.lib
            .books()
            .iter()
            .find(|record| record.file.path == relative)
    }

    fn booksource_row(&self, book: &SearchBook, detail: bool) -> ui::Row {
        let mut buttons = Vec::new();
        let active = self
            .booksource
            .transfer
            .as_ref()
            .filter(|t| t.book.source_book_key == book.source_book_key);
        let subtitle = if let Some(job) = active {
            if job.admission.is_some() {
                tr(Msg::BooksourceAdmitting).into()
            } else {
                buttons.push(ui::RowAction {
                    label: Msg::CommonCancel,
                    base: if detail { a::DETAIL_CANCEL } else { a::CANCEL },
                    active: false,
                });
                match job.progress {
                    Progress::Building(done, total) => {
                        tf!(Msg::BooksourceBuilding, done = done, total = total)
                    }
                    Progress::Downloading(Some(percent)) => {
                        tf!(Msg::BooksourceDownloadingPercent, percent = percent)
                    }
                    Progress::Downloading(None) => tr(Msg::BooksourceDownloading).into(),
                }
            }
        } else {
            let local = self.booksource_local_id(book).is_some();
            if local {
                buttons.push(ui::RowAction {
                    label: Msg::BooksourceOpen,
                    base: if detail { a::DETAIL_OPEN } else { a::OPEN },
                    active: false,
                });
            }
            if self.booksource.transfer.is_none()
                && (!local || self.booksource.updates.contains(&book.source_book_key))
            {
                buttons.push(ui::RowAction {
                    label: if local {
                        Msg::BooksourceUpdate
                    } else {
                        Msg::BooksourceDownload
                    },
                    base: if detail {
                        a::DETAIL_DOWNLOAD
                    } else {
                        a::DOWNLOAD
                    },
                    active: false,
                });
            }
            [
                book.author.as_str(),
                book.source_name.as_str(),
                book.latest_chapter.as_deref().unwrap_or(""),
            ]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
        };
        ui::Row {
            title: book.name.clone(),
            subtitle,
            selectable: !detail,
            buttons,
        }
    }

    pub(crate) fn show_booksource(&mut self, refresh: Refresh) -> Result<(), Error> {
        let per_page = self.booksource_page_size();
        let pages = self.booksource.items().count().div_ceil(per_page).max(1);
        self.booksource.page = self.booksource.page.min(pages - 1);
        let state = &self.booksource;
        let rows: Vec<_> = state
            .items()
            .skip(state.page * per_page)
            .take(per_page)
            .map(|item| {
                let (title, subtitle, selectable) = match item {
                    Item::Source(source) => {
                        let selected = state.is_source_selected(&source.source_url);
                        return ui::Row {
                            title: source.source_name.clone(),
                            subtitle: source.source_group.clone().unwrap_or_default(),
                            selectable: true,
                            buttons: vec![ui::RowAction {
                                label: if selected {
                                    Msg::BooksourceFilterPicked
                                } else {
                                    Msg::BooksourceFilterPick
                                },
                                base: a::TOGGLE_SOURCE,
                                active: selected,
                            }],
                        };
                    }
                    Item::Explore(source, category) => {
                        (category.title.clone(), source.source_name.clone(), true)
                    }
                    Item::Book(book) => return self.booksource_row(book, false),
                    Item::Chapter(title) => (title.into(), String::new(), false),
                };
                ui::Row {
                    title,
                    subtitle,
                    selectable,
                    buttons: Vec::new(),
                }
            })
            .collect();
        let filter_summary = state.filter_summary();
        let filter = ui::FilterBar {
            summary: &filter_summary,
            has_selection: !state.selected_sources.is_empty(),
            show_filter_button: state.view != View::Sources,
            show_research_button: state.view == View::Results
                && state.filter_dirty
                && matches!(state.query, Some(BookQuery::Search(..))),
        };
        let detail = state
            .toc
            .as_ref()
            .filter(|_| state.view == View::Toc)
            .map(|(book, _)| self.booksource_row(book, true));
        let message = if state.busy {
            tr(Msg::BooksourceLoading)
        } else if let Some(message) = state.message {
            tr(message)
        } else if rows.is_empty() {
            tr(match state.view {
                View::Sources => Msg::BooksourceNoSources,
                View::Results => Msg::BooksourceNoBooks,
                View::Toc if detail.is_none() => Msg::BooksourceNoSelection,
                View::Toc => Msg::BooksourceNoChapters,
            })
        } else {
            ""
        };
        let facts = Facts::status(&self.battery);
        let model = ui::Shelf {
            status: facts.status_line(),
            local_count: self.lib.books().len(),
            channels: self.channel_visibility(),
            view: state.view,
            filter,
            rows: &rows,
            detail: detail.as_ref(),
            message,
            page: state.page,
            pages,
            remote_page: state.remote_pager().then_some(state.remote_page),
            remote_more: state.remote_more,
            pairing: state
                .pairing
                .as_ref()
                .filter(|_| state.show_pairing)
                .map(|pair| ui::Pairing {
                    url: &pair.url,
                    code: &pair.code,
                    expires_at: pair.expires_at,
                    now: crate::system::unix_now(),
                }),
        };
        let tree = ui::build(&self.styles, self.ui.bounds().size(), &model);
        self.ui.set_tree_with(tree, refresh);
        self.ui.layout();
        self.screen = Screen::BookSource;
        self.section = aristotle_ui::nav::Tab::Library;
        self.render_ui()
    }

    pub(crate) fn submit_booksource_search(
        &mut self,
        query: String,
        source_urls: Vec<String>,
    ) -> Result<(), Error> {
        self.booksource.select_view(View::Results);
        self.request_booksource(Request::Books(BookQuery::Search(query, source_urls), 1));
        self.show_booksource(Refresh::Full)
    }
}

fn matches_hash(id: &str, hash: &str) -> bool {
    id == hash
        || id
            .strip_prefix(hash)
            .is_some_and(|suffix| suffix.starts_with('-'))
}

impl App {
    fn booksource_search(&mut self, source_urls: Vec<String>) -> Result<(), Error> {
        self.open_search_with(
            Refresh::Full,
            Vec::new(),
            SearchSource::BookSource { source_urls },
            Some(tr(Msg::BooksourceSearch).into()),
        )
    }

    fn booksource_refresh(&mut self) {
        self.restore_booksource_admission();
        let operation = self.booksource.refresh_request();
        self.request_booksource(operation);
    }

    fn booksource_updates(&mut self) {
        let books: Vec<_> = self
            .booksource
            .cache
            .values()
            .filter(|cached| self.booksource_local_id(&cached.book).is_some())
            .map(|cached| CheckUpdateBook {
                source_book_key: cached.book.source_book_key.clone(),
                source_url: cached.book.source_url.clone(),
                book_url: cached.book.book_url.clone(),
                cached_chapters: cached.chapters,
            })
            .collect();
        if books.is_empty() {
            self.booksource.message = Some(Msg::BooksourceNoUpdates);
        } else {
            self.request_booksource(Request::Updates(books));
        }
    }

    fn start_booksource_download(&mut self, book: SearchBook) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() {
            return;
        }
        let config = self.booksource_config();
        let root = scan_root(&self.root);
        let cancel = Arc::new(AtomicBool::new(false));
        let running = cancel.clone();
        let selected = book.clone();
        let started = self.net.spawn_booksource(move |tx| {
            let result = fs::canonicalize(&root)
                .map_err(|e| e.to_string())
                .and_then(|root| {
                    aristotle_library::library::resolve_library_destination(
                        &root,
                        &root.join(FOLDER),
                    )
                    .map_err(|e| e.to_string())
                })
                .and_then(|dir| staging_dir(&dir).map_err(|e| e.to_string()))
                .and_then(|staging| download(config, book, staging, &running, tx));
            Done::Download(result)
        });
        if started.is_ok() {
            self.booksource.message = None;
            self.booksource.transfer = Some(Transfer {
                book: selected,
                cancel,
                progress: Progress::Building(0, 0),
                downloaded: None,
                admission: None,
                replaced_id: None,
            });
        } else {
            self.booksource.message = Some(Msg::BooksourceError);
        }
    }

    fn select_booksource_row(&mut self, slot: usize) -> Result<(), Error> {
        let index = self.booksource.page * self.booksource_page_size() + slot;
        let item = self.booksource.items().nth(index);
        match item {
            Some(Item::Source(source)) => {
                return self.booksource_search(vec![source.source_url.clone()])
            }
            Some(Item::Explore(source, category)) => {
                self.request_booksource(Request::Books(
                    BookQuery::Explore(source.source_url.clone(), category.url.clone()),
                    1,
                ));
            }
            Some(Item::Book(book)) => self.request_booksource(Request::Toc(Box::new(book.clone()))),
            Some(Item::Chapter(_)) | None => return Ok(()),
        }
        self.show_booksource(Refresh::Auto)
    }

    fn booksource_book_action(
        &mut self,
        id: aristotle_ui::tree::ActionId,
        book: SearchBook,
    ) -> Result<(), Error> {
        if id == a::OPEN || id == a::DETAIL_OPEN {
            if let Some(local) = self.booksource_local_id(&book).map(str::to_owned) {
                return self.open_book(&local, None);
            }
        } else if id == a::CANCEL || id == a::DETAIL_CANCEL {
            if let Some(job) = &self.booksource.transfer {
                if job.admission.is_none() && job.book.source_book_key == book.source_book_key {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
        } else {
            self.start_booksource_download(book);
        }
        self.show_booksource(Refresh::Auto)
    }

    pub(crate) fn turn_booksource_page(&mut self, forward: bool) -> Result<(), Error> {
        if self.booksource.pairing_visible() {
            return Ok(());
        }
        let pages = self
            .booksource
            .items()
            .count()
            .div_ceil(self.booksource_page_size())
            .max(1);
        let page = if forward {
            (self.booksource.page + 1).min(pages - 1)
        } else {
            self.booksource.page.saturating_sub(1)
        };
        if page != self.booksource.page {
            self.booksource.page = page;
            self.show_booksource(Refresh::Clean)?;
        }
        Ok(())
    }

    pub(crate) fn on_booksource_event(&mut self, ev: UiEvent) -> Result<Flow, Error> {
        let id = match ev {
            UiEvent::Action { id, .. } => id,
            UiEvent::Swipe(Direction::Left | Direction::Up) => {
                return self.turn_booksource_page(true).map(|_| Flow::Continue);
            }
            UiEvent::Swipe(Direction::Right | Direction::Down) => {
                return self.turn_booksource_page(false).map(|_| Flow::Continue);
            }
            _ => return Ok(Flow::Continue),
        };
        if self.booksource.pairing_visible() && !matches!(id, a::MANAGE | a::CLOSE_PAIR) {
            return Ok(Flow::Continue);
        }
        match id {
            a::LOCAL => return self.show_library(Refresh::Clean).map(|_| Flow::Continue),
            a::READEST => return self.open_cloud().map(|_| Flow::Continue),
            a::WEREAD => return self.open_weread().map(|_| Flow::Continue),
            a::JIANGUOYUN => return self.open_jianguoyun().map(|_| Flow::Continue),
            a::PREV | a::NEXT => {
                return self
                    .turn_booksource_page(id == a::NEXT)
                    .map(|_| Flow::Continue)
            }
            a::CLOSE_PAIR => self.booksource.show_pairing = false,
            a::SEARCH
            | a::MANAGE
            | a::REFRESH
            | a::CHECK_UPDATES
            | a::SOURCES
            | a::RESULTS
            | a::TOC
            | a::REMOTE_PREV
            | a::REMOTE_NEXT
            | a::FILTER_SOURCES
            | a::CLEAR_FILTER
            | a::RESEARCH
                if self.booksource.busy =>
            {
                return Ok(Flow::Continue)
            }
            a::SEARCH => {
                let selected = self.booksource.selected_source_list();
                return self.booksource_search(selected).map(|_| Flow::Continue);
            }
            a::MANAGE => {
                self.booksource.show_pairing = true;
                self.request_booksource(Request::Pair);
            }
            a::REFRESH => self.booksource_refresh(),
            a::CHECK_UPDATES => self.booksource_updates(),
            a::SOURCES | a::FILTER_SOURCES => self.booksource.select_view(View::Sources),
            a::RESULTS => self.booksource.select_view(View::Results),
            a::TOC => self.booksource.select_view(View::Toc),
            a::CLEAR_FILTER => {
                if self.booksource.clear_selected_sources() {
                    let _ = self.booksource.save_filter(self.lib.data_dir());
                }
            }
            a::RESEARCH => {
                if let Some(operation) = self.booksource.research_request() {
                    self.request_booksource(operation);
                }
            }
            a::REMOTE_PREV | a::REMOTE_NEXT => {
                if let Some(operation) = self.booksource.remote_page_request(id == a::REMOTE_NEXT) {
                    self.request_booksource(operation);
                }
            }
            _ => {
                if let Some(slot) =
                    a::slot(id, a::TOGGLE_SOURCE).filter(|slot| *slot < self.booksource_page_size())
                {
                    if !self.booksource.busy {
                        let index = self.booksource.page * self.booksource_page_size() + slot;
                        let url = match self.booksource.items().nth(index) {
                            Some(Item::Source(source)) => Some(source.source_url.clone()),
                            _ => None,
                        };
                        if let Some(url) = url {
                            self.booksource.toggle_source(&url);
                            let _ = self.booksource.save_filter(self.lib.data_dir());
                            return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                        }
                    }
                    return Ok(Flow::Continue);
                }
                if let Some(slot) =
                    a::slot(id, a::SELECT).filter(|slot| *slot < self.booksource_page_size())
                {
                    if !self.booksource.busy {
                        return self.select_booksource_row(slot).map(|_| Flow::Continue);
                    }
                    return Ok(Flow::Continue);
                }
                if matches!(id, a::DETAIL_OPEN | a::DETAIL_CANCEL | a::DETAIL_DOWNLOAD)
                    && self.booksource.view == View::Toc
                {
                    if let Some((book, _)) = &self.booksource.toc {
                        return self
                            .booksource_book_action(id, *book.clone())
                            .map(|_| Flow::Continue);
                    }
                }
                for base in [a::OPEN, a::CANCEL, a::DOWNLOAD] {
                    if let Some(slot) =
                        a::slot(id, base).filter(|slot| *slot < self.booksource_page_size())
                    {
                        let index = self.booksource.page * self.booksource_page_size() + slot;
                        let item = self.booksource.items().nth(index);
                        if let Some(Item::Book(book)) = item {
                            return self
                                .booksource_book_action(base, book.clone())
                                .map(|_| Flow::Continue);
                        }
                    }
                }
                return Ok(Flow::Continue);
            }
        }
        self.show_booksource(Refresh::Auto)?;
        Ok(Flow::Continue)
    }

    pub(crate) fn booksource_modal_active(&self) -> bool {
        matches!(self.screen, Screen::BookSource) && self.booksource.pairing_visible()
    }

    fn apply_booksource_reply(&mut self, reply: Response) {
        match reply {
            Response::Registered(reply, manage) => {
                let config = self.booksource_config();
                let url = config.resolve_download_url(&reply.manage_url);
                if reply.device_id != config.device_id || reply.device_token.trim().is_empty() {
                    self.booksource.message = Some(Msg::BooksourceError);
                    self.booksource.show_pairing = false;
                    return;
                }
                let mut accounts = self.net.accounts.clone();
                let settings = accounts
                    .booksource
                    .get_or_insert_with(|| BookSourceSettings::official(""));
                settings.device_token = reply.device_token;
                if accounts.save(&self.net.paths.state).is_err() {
                    self.booksource.message = Some(Msg::BooksourceError);
                    self.booksource.show_pairing = false;
                    return;
                }
                self.net.accounts = accounts;
                if manage {
                    match url {
                        Ok(url) => {
                            self.booksource.pairing = Some(Pairing {
                                url,
                                code: reply.pair_code,
                                expires_at: reply.pair_expires_at,
                            })
                        }
                        Err(_) => {
                            self.booksource.show_pairing = false;
                            self.booksource.message = Some(Msg::BooksourceError);
                        }
                    }
                } else {
                    self.request_booksource(Request::Sources);
                }
            }
            Response::Sources(sources) => {
                self.booksource.loaded = true;
                self.booksource.sources = sources;
                if self.booksource.prune_selected_sources() {
                    let _ = self.booksource.save_filter(self.lib.data_dir());
                }
            }
            Response::Books(query, page, result) => {
                self.booksource.apply_books_response(query, page, result);
            }
            Response::Toc(book, toc) => {
                self.booksource.select_view(View::Toc);
                self.booksource.toc = Some((book, toc));
            }
            Response::Updates(updates) => {
                self.booksource.updates = updates
                    .into_iter()
                    .filter(|update| {
                        update.new_chapters > 0
                            && self
                                .booksource
                                .cache
                                .get(&update.source_book_key)
                                .is_some_and(|cached| update.total_chapters > cached.chapters)
                    })
                    .map(|u| u.source_book_key)
                    .collect();
                if self.booksource.updates.is_empty() {
                    self.booksource.message = Some(Msg::BooksourceNoUpdates);
                } else {
                    let books = self
                        .booksource
                        .cache
                        .iter()
                        .filter(|(key, _)| self.booksource.updates.contains(*key))
                        .map(|(_, cached)| cached.book.clone())
                        .collect();
                    self.booksource.select_view(View::Results);
                    self.booksource.filter_dirty = false;
                    self.booksource.query = None;
                    self.booksource.remote_page = 0;
                    self.booksource.remote_more = false;
                    self.booksource.results = books;
                    self.booksource.message = Some(Msg::BooksourceUpdates);
                }
            }
        }
    }

    fn restore_booksource_admission(&mut self) {
        if self.booksource.transfer.is_some() {
            return;
        }
        let dir = self.booksource_dir();
        if let Some(entry) = self
            .booksource
            .cache
            .values()
            .find(|entry| {
                entry.staged.is_some()
                    || (self.booksource_local_id(&entry.book).is_none()
                        && entry.path(&dir).is_some_and(|p| p.is_file()))
            })
            .cloned()
        {
            let replaced_id = self
                .booksource_record_at(&entry)
                .map(|record| record.id.clone());
            self.booksource.transfer = Some(Transfer {
                book: entry.book.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
                progress: Progress::Downloading(Some(100)),
                downloaded: None,
                admission: Some(entry),
                replaced_id,
            });
        }
    }

    fn cache_booksource_download(
        &mut self,
        book: SearchBook,
        downloaded: &DownloadedEpub,
        chapters: usize,
    ) -> Result<CachedBook, Error> {
        let dir = self.booksource_dir();
        let staged = downloaded
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| crate::format_err!("invalid staged Cloud BookSource filename"))?;
        let path = self
            .booksource
            .cache
            .get(&book.source_book_key)
            .and_then(|entry| entry.path(&dir))
            .unwrap_or_else(|| {
                aristotle_net::download::unique_path(&dir, staged.trim_end_matches(".epub"), "epub")
            });
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| crate::format_err!("invalid Cloud BookSource filename"))?
            .to_owned();
        let entry = CachedBook {
            book,
            filename,
            hash: downloaded.book_hash.clone(),
            chapters,
            staged: Some(staged.to_owned()),
        };
        // Journal the staged file before replacing the old EPUB or starting admission.
        self.save_booksource_entry(entry.clone())?;
        Ok(entry)
    }

    fn save_booksource_entry(&mut self, entry: CachedBook) -> Result<(), Error> {
        let mut cache = self.booksource.cache.clone();
        cache.insert(entry.book.source_book_key.clone(), entry);
        aristotle_library::index::write_atomic(
            &self.lib.data_dir().join(MAP_FILE),
            &serde_json::to_vec(&cache)?,
        )?;
        self.booksource.cache = cache;
        Ok(())
    }

    /// The previous edition is temporarily unavailable while its file is being replaced.
    pub(crate) fn booksource_replacing(&self, id: &str) -> bool {
        self.booksource.transfer.as_ref().is_some_and(|transfer| {
            transfer.admission.is_some() && transfer.replaced_id.as_deref() == Some(id)
        })
    }

    fn booksource_book_in_use(&self, id: &str) -> bool {
        matches!(&self.screen, Screen::Reader(reader) if reader.session.id == id)
            || self
                .opening
                .as_ref()
                .is_some_and(|opening| opening.id == id)
            || self
                .pending
                .as_ref()
                .is_some_and(|pending| pending.id == id)
    }

    fn advance_booksource_admission(&mut self) -> bool {
        if self.scan_task.is_some() {
            return false;
        }
        let Some(mut transfer) = self.booksource.transfer.take() else {
            return false;
        };
        let mut changed = false;
        if let Some((file, chapters)) = transfer.downloaded.take() {
            if transfer.cancel.load(Ordering::Relaxed) {
                let _ = fs::remove_file(&file.path);
                self.booksource.message = Some(Msg::BooksourceCancelled);
                return true;
            }
            transfer.replaced_id = self.booksource_local_id(&transfer.book).map(str::to_owned);
            match self.cache_booksource_download(transfer.book.clone(), &file, chapters) {
                Ok(entry) => {
                    transfer.admission = Some(entry);
                    changed = true;
                }
                Err(_) => {
                    let _ = fs::remove_file(&file.path);
                    self.booksource.message = Some(Msg::BooksourceError);
                    return true;
                }
            }
        }
        // Keep the previous edition available to any reader already using it.
        if transfer
            .replaced_id
            .as_deref()
            .is_some_and(|id| self.booksource_book_in_use(id))
        {
            self.booksource.transfer = Some(transfer);
            return changed;
        }
        if let Some(entry) = &mut transfer.admission {
            let dir = self.booksource_dir();
            if let Some(path) = entry.path(&dir) {
                if entry.publish(&dir).is_err() {
                    self.booksource.message = Some(Msg::BooksourceError);
                    return true;
                }
                self.admit_explicit_file(&path);
            }
            if self.scan_task.is_none() {
                self.booksource.message = Some(Msg::BooksourceError);
                return true;
            }
        }
        self.booksource.transfer = Some(transfer);
        changed
    }

    /// Retain the latest reading state when a replacement changes the content hash.
    pub(crate) fn preserve_booksource_progress(
        &mut self,
        scanned: &mut aristotle_library::index::Index,
    ) {
        let Some(entry) = self
            .booksource
            .transfer
            .as_ref()
            .and_then(|t| t.admission.as_ref())
        else {
            return;
        };
        let Some(path) = entry.path(&self.booksource_dir()) else {
            return;
        };
        let relative = crate::scan_scope::relative_path(&scan_root(&self.root), &path);
        let Some(new) = scanned
            .books
            .iter_mut()
            .find(|rec| rec.file.path == relative && matches_hash(&rec.id, &entry.hash))
        else {
            return;
        };
        self.lib
            .preserve_replacement_state(new, &mut scanned.removed);
    }

    pub(crate) fn finish_booksource_admission(&mut self) -> Result<(), Error> {
        let Some(mut entry) = self
            .booksource
            .transfer
            .as_ref()
            .and_then(|t| t.admission.clone())
        else {
            return Ok(());
        };
        if let Some(new_id) = self.booksource_local_id(&entry.book).map(str::to_owned) {
            self.booksource.updates.remove(&entry.book.source_book_key);
            if entry.staged.take().is_some() && self.save_booksource_entry(entry).is_err() {
                self.booksource.message = Some(Msg::BooksourceError);
            }
            if let Some(old_id) = self
                .booksource
                .transfer
                .as_ref()
                .and_then(|t| t.replaced_id.as_ref())
            {
                let shelves: Vec<_> = self
                    .lib
                    .shelves_for_book(old_id)
                    .into_iter()
                    .map(|shelf| {
                        let mut ids = shelf.book_ids.clone();
                        for id in &mut ids {
                            if id == old_id {
                                id.clone_from(&new_id);
                            }
                        }
                        (shelf.id.clone(), ids)
                    })
                    .collect();
                for (id, books) in shelves {
                    self.lib.set_shelf_books(&id, books);
                }
            }
        } else {
            self.booksource.message = Some(Msg::BooksourceError);
        }
        self.booksource.transfer = None;
        if self.asleep.is_none()
            && self.ui.quick_panel_state().is_none()
            && matches!(self.screen, Screen::BookSource)
        {
            self.show_booksource(Refresh::Auto)?;
        }
        Ok(())
    }

    pub(crate) fn poll_booksource(&mut self) -> Result<(), Error> {
        let done = self.net.poll_booksource();
        let mut changed = !done.is_empty();
        for event in done {
            match event {
                Done::Request(reply) => {
                    self.booksource.busy = false;
                    match reply {
                        Ok(reply) => self.apply_booksource_reply(reply),
                        Err(_) => self.booksource.apply_request_error(),
                    }
                }
                Done::Progress(progress) => {
                    if let Some(transfer) = &mut self.booksource.transfer {
                        transfer.progress = progress;
                    }
                }
                Done::Download(result) => {
                    if let Some(transfer) = &mut self.booksource.transfer {
                        match result {
                            Ok(file) => transfer.downloaded = Some(file),
                            Err(_) => {
                                self.booksource.message =
                                    Some(if transfer.cancel.load(Ordering::Relaxed) {
                                        Msg::BooksourceCancelled
                                    } else {
                                        Msg::BooksourceError
                                    });
                                self.booksource.transfer = None;
                            }
                        }
                    }
                }
            }
        }
        // Explicit admission uses the userstore, so wait for wake after USB/sleep.
        if self.asleep.is_none() {
            changed |= self.advance_booksource_admission();
            if changed
                && self.ui.quick_panel_state().is_none()
                && matches!(self.screen, Screen::BookSource)
            {
                self.show_booksource(Refresh::Auto)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    use inkread_core::sync::{HttpRequest, HttpResponse, HttpTransport, TransportError};

    use super::*;

    struct MockTransport {
        responses: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
        requests: Mutex<Vec<HttpRequest>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<HttpResponse, TransportError>>) -> Self {
            Self {
                responses: Mutex::new(responses.into()),
                requests: Mutex::new(Vec::new()),
            }
        }

        fn recorded(&self) -> Vec<HttpRequest> {
            self.requests.lock().unwrap().clone()
        }
    }

    impl HttpTransport for MockTransport {
        fn send(&self, req: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.requests.lock().unwrap().push(req);
            self.responses
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected extra request")
        }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "moyue-booksource-test-{tag}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_source(url: &str, name: &str, enabled: bool) -> SourceSummary {
        SourceSummary {
            source_url: url.into(),
            source_name: name.into(),
            source_group: Some("精选".into()),
            enabled,
            has_explore: false,
            explore_categories: Vec::new(),
        }
    }

    #[test]
    fn filter_state_persists_and_reloads_atomically() {
        let dir = temp_dir("persist");
        let mut state = State::load(&dir);
        assert!(state.selected_source_list().is_empty());

        assert!(state.toggle_source("https://a.example"));
        assert!(state.toggle_source("https://b.example"));
        assert!(state.is_source_selected("https://a.example"));
        assert!(state.is_source_selected("https://b.example"));
        state.save_filter(&dir).unwrap();

        let reloaded = State::load(&dir);
        assert_eq!(
            reloaded.selected_source_list(),
            vec![
                "https://a.example".to_string(),
                "https://b.example".to_string()
            ]
        );

        assert!(!state.toggle_source("https://a.example"));
        state.save_filter(&dir).unwrap();
        let reloaded = State::load(&dir);
        assert_eq!(
            reloaded.selected_source_list(),
            vec!["https://b.example".to_string()]
        );

        assert!(state.clear_selected_sources());
        assert!(!state.clear_selected_sources());
        state.save_filter(&dir).unwrap();
        let reloaded = State::load(&dir);
        assert!(reloaded.selected_source_list().is_empty());

        // Corrupt filter file falls back cleanly to empty selection.
        fs::write(dir.join(FILTER_FILE), b"{not-json").unwrap();
        let fallback = State::load(&dir);
        assert!(fallback.selected_source_list().is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_selected_sources_removes_missing_and_disabled_entries() {
        let mut state = State::default();
        state.toggle_source("https://keep.example");
        state.toggle_source("https://disabled.example");
        state.toggle_source("https://removed.example");
        state.query = Some(BookQuery::Search("三体".into(), vec![]));
        state.filter_dirty = false;

        state.sources = vec![
            sample_source("https://keep.example", "保留源", true),
            sample_source("https://disabled.example", "禁用源", false),
        ];

        assert!(state.prune_selected_sources());
        assert_eq!(
            state.selected_source_list(),
            vec!["https://keep.example".to_string()]
        );
        assert!(state.filter_dirty);
        assert!(!state.prune_selected_sources());
    }

    #[test]
    fn filter_summary_reflects_empty_single_and_multiple_selections() {
        let mut state = State {
            sources: vec![
                sample_source("https://a.example", "笔趣阁", true),
                sample_source("https://b.example", "起点源", true),
            ],
            ..State::default()
        };

        assert_eq!(state.filter_summary(), tr(Msg::BooksourceFilterAll));

        state.toggle_source("https://a.example");
        assert_eq!(
            state.filter_summary(),
            tf!(Msg::BooksourceFilterSingle, name = "笔趣阁")
        );

        state.toggle_source("https://b.example");
        assert_eq!(
            state.filter_summary(),
            tf!(Msg::BooksourceFilterCount, count = 2)
        );

        state.clear_selected_sources();
        state.toggle_source("https://unknown.example");
        assert_eq!(
            state.filter_summary(),
            tf!(
                Msg::BooksourceFilterSingle,
                name = "https://unknown.example"
            )
        );
    }

    #[test]
    fn search_request_routes_all_single_and_multi_sources() {
        let body = br#"{"ok":true,"query":"\u4e09\u4f53","page":1,"has_more":false,"books":[]}"#;
        let client = BookSourceClient::new(
            BookSourceConfig::new(
                "https://me.chen-cn.top:8443/moyue/sources",
                "0123456789ABCDEF0123456789ABCDEF",
                Some("tok_test".into()),
            ),
            MockTransport::new(vec![
                Ok(HttpResponse::new(200, body.as_slice())),
                Ok(HttpResponse::new(200, body.as_slice())),
                Ok(HttpResponse::new(200, body.as_slice())),
            ]),
        );

        let mut state = State::default();
        let all_reply = request(
            &client,
            Request::Books(
                BookQuery::Search("三体".into(), state.selected_source_list()),
                1,
            ),
        )
        .unwrap();
        assert!(
            matches!(all_reply, Response::Books(BookQuery::Search(_, ref s), 1, _) if s.is_empty())
        );

        state.toggle_source("https://a.example");
        let single_reply = request(
            &client,
            Request::Books(
                BookQuery::Search("三体".into(), state.selected_source_list()),
                1,
            ),
        )
        .unwrap();
        assert!(matches!(
            single_reply,
            Response::Books(BookQuery::Search(_, ref s), 1, _) if s == &vec!["https://a.example".to_string()]
        ));

        state.toggle_source("https://b.example");
        let multi_reply = request(
            &client,
            Request::Books(
                BookQuery::Search("三体".into(), state.selected_source_list()),
                2,
            ),
        )
        .unwrap();
        assert!(matches!(
            multi_reply,
            Response::Books(BookQuery::Search(_, ref s), 2, _)
                if s == &vec!["https://a.example".to_string(), "https://b.example".to_string()]
        ));

        let reqs = client.transport().recorded();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&page=1"
        );
        assert_eq!(
            reqs[1].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&page=1"
        );
        assert_eq!(
            reqs[2].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&source_url=https%3A%2F%2Fb.example&page=2"
        );
    }

    #[test]
    fn filter_dirty_only_marks_active_search_queries() {
        let mut state = State::default();
        state.toggle_source("https://a.example");
        assert!(!state.filter_dirty);

        state.query = Some(BookQuery::Explore(
            "https://a.example".into(),
            "https://a.example/top".into(),
        ));
        state.toggle_source("https://b.example");
        assert!(!state.filter_dirty);

        state.query = Some(BookQuery::Search("三体".into(), vec![]));
        state.toggle_source("https://b.example");
        assert!(state.filter_dirty);
    }

    fn empty_search_response(page: u32, has_more: bool) -> SearchResponse {
        SearchResponse {
            ok: true,
            query: Some("三体".into()),
            page,
            has_more,
            books: Vec::new(),
        }
    }

    #[test]
    fn research_failure_preserves_filter_dirty_and_refresh_retries_new_filter() {
        let ok_body = br#"{"ok":true,"query":"\u4e09\u4f53","page":1,"has_more":false,"books":[]}"#;
        let client = BookSourceClient::new(
            BookSourceConfig::new(
                "https://me.chen-cn.top:8443/moyue/sources",
                "0123456789ABCDEF0123456789ABCDEF",
                Some("tok_test".into()),
            ),
            MockTransport::new(vec![
                Err(TransportError::Timeout),
                Ok(HttpResponse::new(200, ok_body.as_slice())),
            ]),
        );

        let mut state = State::default();
        state.select_view(View::Results);
        state.toggle_source("https://a.example");
        state.query = Some(BookQuery::Search(
            "三体".into(),
            vec!["https://a.example".into()],
        ));
        state.remote_page = 2;
        state.remote_more = true;
        state.filter_dirty = false;

        // Change filter: marks dirty.
        assert!(state.toggle_source("https://b.example"));
        assert!(state.filter_dirty);

        // Issuing research must NOT prematurely clear filter_dirty.
        let research_op = state.research_request().expect("research request");
        assert!(state.filter_dirty);
        assert!(matches!(
            &research_op,
            Request::Books(BookQuery::Search(q, sources), 1)
                if q == "三体"
                    && sources
                        == &vec![
                            "https://a.example".to_string(),
                            "https://b.example".to_string()
                        ]
        ));

        // Simulate transport failure.
        assert!(request(&client, research_op).is_err());
        state.apply_request_error();
        assert_eq!(state.message, Some(Msg::BooksourceError));
        assert!(state.filter_dirty);
        assert_eq!(
            state.query,
            Some(BookQuery::Search(
                "三体".into(),
                vec!["https://a.example".into()]
            ))
        );

        // Refreshing after failure must still retry with the new filter from page 1.
        let refresh_op = state.refresh_request();
        assert!(state.filter_dirty);
        assert!(matches!(
            &refresh_op,
            Request::Books(BookQuery::Search(q, sources), 1)
                if q == "三体"
                    && sources
                        == &vec![
                            "https://a.example".to_string(),
                            "https://b.example".to_string()
                        ]
        ));

        // Succeeding with the new filter clears filter_dirty.
        let reply = request(&client, refresh_op).unwrap();
        let Response::Books(query, page, result) = reply else {
            panic!("expected Books response");
        };
        state.apply_books_response(query, page, result);
        assert!(!state.filter_dirty);
        assert_eq!(state.remote_page, 1);
        assert_eq!(
            state.query,
            Some(BookQuery::Search(
                "三体".into(),
                vec![
                    "https://a.example".to_string(),
                    "https://b.example".to_string()
                ]
            ))
        );
    }

    #[test]
    fn books_response_clears_filter_dirty_only_when_sources_match_selection() {
        let mut state = State::default();
        state.select_view(View::Results);
        state.toggle_source("https://a.example");
        state.query = Some(BookQuery::Search(
            "三体".into(),
            vec!["https://a.example".into()],
        ));
        state.remote_page = 1;
        state.filter_dirty = false;

        // Change filter so current selection is [a, b].
        assert!(state.toggle_source("https://b.example"));
        assert!(state.filter_dirty);

        // Response carrying old filter [a] must NOT clear filter_dirty.
        state.apply_books_response(
            BookQuery::Search("三体".into(), vec!["https://a.example".into()]),
            2,
            empty_search_response(2, false),
        );
        assert!(state.filter_dirty);
        assert_eq!(state.remote_page, 2);

        // Response carrying empty filter [] (mismatch) must NOT clear filter_dirty.
        state.apply_books_response(
            BookQuery::Search("三体".into(), Vec::new()),
            1,
            empty_search_response(1, false),
        );
        assert!(state.filter_dirty);

        // Response carrying current filter [a, b] clears filter_dirty.
        state.apply_books_response(
            BookQuery::Search(
                "三体".into(),
                vec!["https://a.example".into(), "https://b.example".into()],
            ),
            1,
            empty_search_response(1, true),
        );
        assert!(!state.filter_dirty);
        assert_eq!(state.remote_page, 1);

        // Clearing selection marks filter_dirty again; only an all-sources response clears it.
        assert!(state.clear_selected_sources());
        assert!(state.filter_dirty);
        state.apply_books_response(
            BookQuery::Search("三体".into(), vec!["https://a.example".into()]),
            1,
            empty_search_response(1, false),
        );
        assert!(state.filter_dirty);
        state.apply_books_response(
            BookQuery::Search("三体".into(), Vec::new()),
            1,
            empty_search_response(1, false),
        );
        assert!(!state.filter_dirty);
    }

    #[test]
    fn remote_paging_with_dirty_filter_researches_from_page_one_with_new_sources() {
        let mut state = State::default();
        state.select_view(View::Results);
        state.toggle_source("https://a.example");
        state.query = Some(BookQuery::Search(
            "三体".into(),
            vec!["https://a.example".into()],
        ));
        state.remote_page = 2;
        state.remote_more = true;
        state.filter_dirty = false;

        // Clean filter: normal prev/next paging keeps the active query.
        assert!(matches!(
            state.remote_page_request(false),
            Some(Request::Books(BookQuery::Search(ref q, ref s), 1))
                if q == "三体" && s == &vec!["https://a.example".to_string()]
        ));
        assert!(matches!(
            state.remote_page_request(true),
            Some(Request::Books(BookQuery::Search(ref q, ref s), 3))
                if q == "三体" && s == &vec!["https://a.example".to_string()]
        ));

        // Dirty filter: both prev and next re-search from page 1 with the latest selection
        // and leave filter_dirty true until the new response succeeds.
        assert!(state.toggle_source("https://b.example"));
        assert!(state.filter_dirty);
        for next in [false, true] {
            assert!(matches!(
                state.remote_page_request(next),
                Some(Request::Books(BookQuery::Search(ref q, ref s), 1))
                    if q == "三体"
                        && s == &vec![
                            "https://a.example".to_string(),
                            "https://b.example".to_string()
                        ]
            ));
            assert!(state.filter_dirty);
        }

        // Respect page boundaries when paging is unavailable.
        state.remote_page = 1;
        state.remote_more = false;
        assert!(state.remote_page_request(false).is_none());
        assert!(state.remote_page_request(true).is_none());
    }
}
