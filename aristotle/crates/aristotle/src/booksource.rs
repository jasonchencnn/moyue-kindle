// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cloud BookSource controller: source management, unified multi-source search,
//! direct-from-origin EPUB download + incremental chapter updates + library admission,
//! and QR JSON / URL source import.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_net::booksource::{
    builtin_default_sources, download_direct_from_toc_chapters_append,
    download_direct_from_toc_chapters_range, download_legado_epub_append,
    download_legado_epub_range, fetch_legado_sources_from_url, fetch_legado_toc,
    parse_legado_sources, read_stored_epub_chapters, search_legado_source,
    BookSourceImportPayload, BookSourceImportServer, BookSourceTransport, DownloadedEpub,
    LocalBookSource,
};
use aristotle_net::store::BookSourceSettings;
use aristotle_ui::screens::booksource_shelf::{
    self as ui, action as a, AddSourceModal, BookSourceTextInput, DownloadMode, DownloadRangeModal,
    RangeField, SourceChoice, TextInputOutcome,
};
use inkread_core::booksource::{
    BookSourceClient, BookSourceConfig, BookSourceError, ChapterInfo, SearchBook, SearchResponse,
    SourceSummary,
};
use serde::{Deserialize, Serialize};

use crate::net::{BookSourceDone as Done, Net};
use crate::{scan_root, App, Direction, Error, Facts, Flow, Refresh, Screen, UiEvent};

const FOLDER: &str = "booksource";
const MAP_FILE: &str = "booksource-channel.json";
const SOURCES_FILE: &str = "booksource-sources.json";
const DISABLED_SOURCES_FILE: &str = "booksource-disabled.json";
const REMOTE_RULES_FILE: &str = "booksource-remote-rules.json";
const STAGING: &str = ".incoming";
const PROGRESS_PAINT_INTERVAL: Duration = Duration::from_millis(1200);

#[derive(Clone, Serialize, Deserialize)]
struct CachedBook {
    book: SearchBook,
    hash: String,
    filename: String,
    chapters: usize,
    #[serde(default)]
    start_chapter: usize,
    #[serde(default)]
    end_chapter: usize,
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

    fn effective_start_chapter(&self) -> usize {
        if self.start_chapter > 0 {
            self.start_chapter
        } else {
            1
        }
    }

    fn effective_end_chapter(&self) -> usize {
        if self.end_chapter > 0 {
            self.end_chapter
        } else {
            self.chapters
        }
    }

    fn publish(&self, dir: &Path) -> std::io::Result<()> {
        let Some(staged) = &self.staged else {
            return Ok(());
        };
        let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid EPUB path");
        let target = self.path(dir).ok_or_else(invalid)?;
        let staged = epub_path(&staging_dir(dir)?, staged).ok_or_else(invalid)?;
        match fs::rename(&staged, &target) {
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

pub(crate) enum FetchedToc {
    Legado {
        rule: LocalBookSource,
        chapters: Vec<(String, String)>,
    },
    Gateway {
        chapters: Vec<ChapterInfo>,
    },
}

impl FetchedToc {
    fn len(&self) -> usize {
        match self {
            FetchedToc::Legado { chapters, .. } => chapters.len(),
            FetchedToc::Gateway { chapters } => chapters.len(),
        }
    }

    fn title_at(&self, one_based: usize) -> Option<&str> {
        let idx = one_based.checked_sub(1)?;
        match self {
            FetchedToc::Legado { chapters, .. } => chapters.get(idx).map(|(t, _)| t.as_str()),
            FetchedToc::Gateway { chapters } => chapters.get(idx).map(|c| c.title.as_str()),
        }
    }
}

pub(crate) enum Response {
    RemoteSources(Vec<SourceSummary>),
    Registered(String),
    Books(String, SearchResponse),
    ImportedSources(Result<Vec<LocalBookSource>, String>),
    BookToc {
        book_key: String,
        result: Result<FetchedToc, String>,
    },
    UpdateCheckToc {
        book: SearchBook,
        local_path: PathBuf,
        downloaded_start: usize,
        downloaded_end: usize,
        result: Result<FetchedToc, String>,
    },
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
    last_progress_paint: Option<Instant>,
    last_painted_done: usize,
    target_range: Option<(usize, usize)>,
    downloaded: Option<(DownloadedEpub, usize)>,
    admission: Option<CachedBook>,
    replaced_id: Option<String>,
}

struct AddSourceState {
    server: Option<BookSourceImportServer>,
    url_input: BookSourceTextInput,
    busy: bool,
    message: String,
}

struct DownloadModalState {
    book: SearchBook,
    loading: bool,
    error: Option<String>,
    toc: Option<FetchedToc>,
    mode: DownloadMode,
    active_field: RangeField,
    start_input: String,
    end_input: String,
}

impl DownloadModalState {
    fn total_chapters(&self) -> usize {
        self.toc.as_ref().map_or(0, FetchedToc::len)
    }

    fn resolved_range(&self) -> (usize, usize) {
        let total = self.total_chapters().max(1);
        match self.mode {
            DownloadMode::All => (1, total),
            DownloadMode::Latest => (total.saturating_sub(49).max(1), total),
            DownloadMode::Custom => {
                let raw_start = self.start_input.parse::<usize>().unwrap_or(1);
                let raw_end = self.end_input.parse::<usize>().unwrap_or(total);
                let start = raw_start.clamp(1, total);
                let end = raw_end.clamp(start, total);
                (start, end)
            }
        }
    }

    fn active_buf_mut(&mut self) -> &mut String {
        match self.active_field {
            RangeField::Start => &mut self.start_input,
            RangeField::End => &mut self.end_input,
        }
    }
}

fn norm_source_url(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

#[derive(Clone)]
enum SourceRef<'a> {
    Local(&'a LocalBookSource),
    Remote(&'a SourceSummary, bool),
    Builtin(&'a LocalBookSource, bool),
}

impl<'a> SourceRef<'a> {
    fn url(&self) -> &str {
        match self {
            SourceRef::Local(s) | SourceRef::Builtin(s, _) => &s.book_source_url,
            SourceRef::Remote(s, _) => &s.source_url,
        }
    }

    fn name(&self) -> &str {
        match self {
            SourceRef::Local(s) | SourceRef::Builtin(s, _) => &s.book_source_name,
            SourceRef::Remote(s, _) => &s.source_name,
        }
    }

    fn enabled(&self) -> bool {
        match self {
            SourceRef::Local(s) => s.enabled,
            SourceRef::Remote(_, enabled) | SourceRef::Builtin(_, enabled) => *enabled,
        }
    }

    fn is_local(&self) -> bool {
        matches!(self, SourceRef::Local(_))
    }

    fn detail(&self) -> String {
        match self {
            SourceRef::Local(s) => {
                let grp = s
                    .book_source_group
                    .as_deref()
                    .filter(|g| !g.trim().is_empty())
                    .unwrap_or("默认分组");
                format!("本地 · {grp}")
            }
            SourceRef::Remote(s, _) => {
                let grp = s
                    .source_group
                    .as_deref()
                    .filter(|g| !g.trim().is_empty())
                    .unwrap_or("默认分组");
                format!("云端 · {grp}")
            }
            SourceRef::Builtin(s, _) => {
                let grp = s
                    .book_source_group
                    .as_deref()
                    .filter(|g| !g.trim().is_empty())
                    .unwrap_or("默认分组");
                format!("内置 · {grp}")
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    page: usize,
    builtin_sources: Vec<LocalBookSource>,
    local_sources: Vec<LocalBookSource>,
    remote_sources: Vec<SourceSummary>,
    disabled_remote_sources: HashSet<String>,
    remote_rules_cache: BTreeMap<String, LocalBookSource>,
    show_source_picker: bool,
    source_picker_page: usize,
    add_source: Option<AddSourceState>,
    download_modal: Option<DownloadModalState>,
    search_input: Option<BookSourceTextInput>,
    query: String,
    results: Vec<SearchBook>,
    busy: bool,
    loaded: bool,
    retried_auth: bool,
    message_text: String,
    cache: BTreeMap<String, CachedBook>,
    transfer: Option<Transfer>,
}

impl State {
    pub(crate) fn load(dir: &Path) -> Self {
        let cache = fs::read(dir.join(MAP_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let builtin_sources = builtin_default_sources();
        let local_sources: Vec<LocalBookSource> = fs::read(dir.join(SOURCES_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let disabled_remote_sources: HashSet<String> = fs::read(dir.join(DISABLED_SOURCES_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let remote_rules_cache: BTreeMap<String, LocalBookSource> =
            fs::read(dir.join(REMOTE_RULES_FILE))
                .ok()
                .and_then(|data| serde_json::from_slice(&data).ok())
                .unwrap_or_default();
        Self {
            cache,
            builtin_sources,
            local_sources,
            disabled_remote_sources,
            remote_rules_cache,
            ..Self::default()
        }
    }

    fn save_local_sources(&self, dir: &Path) -> Result<(), Error> {
        aristotle_library::index::write_atomic(
            &dir.join(SOURCES_FILE),
            &serde_json::to_vec_pretty(&self.local_sources)?,
        )?;
        Ok(())
    }

    fn save_disabled_remote_sources(&self, dir: &Path) -> Result<(), Error> {
        aristotle_library::index::write_atomic(
            &dir.join(DISABLED_SOURCES_FILE),
            &serde_json::to_vec_pretty(&self.disabled_remote_sources)?,
        )?;
        Ok(())
    }

    fn is_source_disabled(&self, url: &str) -> bool {
        let key = norm_source_url(url);
        self.disabled_remote_sources.contains(url) || self.disabled_remote_sources.contains(key)
    }

    fn all_sources(&self) -> Vec<SourceRef<'_>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for s in &self.local_sources {
            if seen.insert(norm_source_url(&s.book_source_url)) {
                out.push(SourceRef::Local(s));
            }
        }
        for s in &self.remote_sources {
            if seen.insert(norm_source_url(&s.source_url)) {
                let enabled = s.enabled && !self.is_source_disabled(&s.source_url);
                out.push(SourceRef::Remote(s, enabled));
            }
        }
        for s in &self.builtin_sources {
            if seen.insert(norm_source_url(&s.book_source_url)) {
                let enabled = s.enabled && !self.is_source_disabled(&s.book_source_url);
                out.push(SourceRef::Builtin(s, enabled));
            }
        }
        out
    }

    fn enabled_source_count(&self) -> usize {
        self.all_sources().into_iter().filter(|s| s.enabled()).count()
    }

    fn toggle_source_at(&mut self, idx: usize, dir: &Path) -> bool {
        let target = self
            .all_sources()
            .get(idx)
            .map(|s| (s.url().to_string(), s.is_local()));
        let Some((url, is_local)) = target else {
            return false;
        };
        let key = norm_source_url(&url).to_string();
        if is_local {
            if let Some(src) = self
                .local_sources
                .iter_mut()
                .find(|s| norm_source_url(&s.book_source_url) == key)
            {
                src.enabled = !src.enabled;
                let _ = self.save_local_sources(dir);
                return true;
            }
        } else {
            let was_disabled = self.disabled_remote_sources.remove(&url)
                | self.disabled_remote_sources.remove(&key);
            if !was_disabled {
                self.disabled_remote_sources.insert(key);
            }
            let _ = self.save_disabled_remote_sources(dir);
            return true;
        }
        false
    }

    fn delete_local_source_at(&mut self, idx: usize, dir: &Path) -> bool {
        let target = self
            .all_sources()
            .get(idx)
            .filter(|s| s.is_local())
            .map(|s| norm_source_url(s.url()).to_string());
        let Some(key) = target else {
            return false;
        };
        let before = self.local_sources.len();
        self.local_sources
            .retain(|s| norm_source_url(&s.book_source_url) != key);
        if self.local_sources.len() != before {
            let _ = self.save_local_sources(dir);
            return true;
        }
        false
    }

    fn merge_local_sources(&mut self, incoming: Vec<LocalBookSource>) -> usize {
        let mut added = 0usize;
        for src in incoming {
            let key = norm_source_url(&src.book_source_url).to_string();
            if let Some(existing) = self
                .local_sources
                .iter_mut()
                .find(|s| norm_source_url(&s.book_source_url) == key)
            {
                *existing = src;
            } else {
                self.local_sources.push(src);
                added += 1;
            }
        }
        added
    }

    fn find_cached_rule(&self, url: &str) -> Option<LocalBookSource> {
        let key = norm_source_url(url);
        self.local_sources
            .iter()
            .find(|s| norm_source_url(&s.book_source_url) == key)
            .cloned()
            .or_else(|| {
                self.builtin_sources
                    .iter()
                    .find(|s| norm_source_url(&s.book_source_url) == key)
                    .cloned()
            })
            .or_else(|| {
                self.remote_rules_cache.get(url).cloned().or_else(|| {
                    self.remote_rules_cache
                        .values()
                        .find(|s| norm_source_url(&s.book_source_url) == key)
                        .cloned()
                })
            })
    }
}

fn cache_remote_rule_on_disk(data_dir: &Path, rule: &LocalBookSource) {
    let path = data_dir.join(REMOTE_RULES_FILE);
    let mut map: BTreeMap<String, LocalBookSource> = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    map.insert(rule.book_source_url.clone(), rule.clone());
    if let Ok(bytes) = serde_json::to_vec(&map) {
        let _ = aristotle_library::index::write_atomic(&path, &bytes);
    }
}

fn fetch_toc_for_book(
    cached_rule: Option<LocalBookSource>,
    config: BookSourceConfig,
    data_dir: &Path,
    book: &SearchBook,
) -> Result<FetchedToc, String> {
    let policy = Net::policy();
    if let Some(src) = cached_rule {
        fetch_legado_toc(&src, book, &policy, None).map(|chapters| FetchedToc::Legado {
            rule: src,
            chapters,
        })
    } else {
        let client = BookSourceClient::new(config, BookSourceTransport::new(policy.clone()));
        match client.get_source_rule(&book.source_url) {
            Ok(rule_val) => match serde_json::from_value::<LocalBookSource>(rule_val) {
                Ok(src) => {
                    cache_remote_rule_on_disk(data_dir, &src);
                    fetch_legado_toc(&src, book, &policy, None).map(|chapters| {
                        FetchedToc::Legado {
                            rule: src,
                            chapters,
                        }
                    })
                }
                Err(e) => Err(format!("解析云端书源规则失败: {e}")),
            },
            Err(BookSourceError::NotFound(_)) => client
                .get_book_toc(&book.source_url, &book.book_url)
                .map_err(|e| e.to_string())
                .map(|toc| FetchedToc::Gateway {
                    chapters: toc.chapters,
                }),
            Err(err) => Err(err.to_string()),
        }
    }
}

fn merge_and_rank_search_books(query: &str, books: Vec<SearchBook>) -> Vec<SearchBook> {
    let q = query.trim();
    let q_lower = q.to_lowercase();
    let mut seen = HashSet::new();
    let mut deduped = Vec::new();
    for book in books {
        let key = (book.source_url.clone(), book.book_url.clone());
        if seen.insert(key) {
            deduped.push(book);
        }
    }
    deduped.sort_by_key(|book| {
        let name = book.name.trim();
        let name_lower = name.to_lowercase();
        if name == q || name_lower == q_lower {
            0u8
        } else if name.starts_with(q) || name_lower.starts_with(&q_lower) {
            1u8
        } else if name.contains(q) || name_lower.contains(&q_lower) {
            2u8
        } else {
            3u8
        }
    });
    deduped
}

fn search_local_sources_concurrent(
    sources: &[LocalBookSource],
    query: &str,
    policy: &aristotle_net::policy::Policy,
) -> (Vec<SearchBook>, Option<String>) {
    if sources.is_empty() {
        return (Vec::new(), None);
    }
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<SearchBook>> = Mutex::new(Vec::new());
    let first_err: Mutex<Option<String>> = Mutex::new(None);
    let workers = sources.len().min(4);
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let idx = next.fetch_add(1, Ordering::Relaxed);
                let Some(src) = sources.get(idx) else {
                    break;
                };
                match search_legado_source(src, query, 1, policy) {
                    Ok(resp) => {
                        results.lock().unwrap().extend(resp.books);
                    }
                    Err(err) => {
                        let mut guard = first_err.lock().unwrap();
                        if guard.is_none() {
                            *guard = Some(err);
                        }
                    }
                }
            });
        }
    });
    (results.into_inner().unwrap(), first_err.into_inner().unwrap())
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

    fn fetch_remote_sources(&mut self) {
        if self.booksource.busy {
            return;
        }
        let config = self.booksource_config();
        if config.token().is_none() && self.net.accounts.save(&self.net.paths.state).is_err() {
            return;
        }
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.booksource.busy = self
            .net
            .spawn_booksource(move |_| {
                let client = BookSourceClient::new(config, BookSourceTransport::new(Net::policy()));
                let res = if client.config().token().is_none() {
                    client
                        .register_device("Moyue Kindle")
                        .map(|r| Response::Registered(r.device_token))
                } else {
                    client
                        .list_sources()
                        .map(|r| Response::RemoteSources(r.sources))
                };
                Done::Request(res)
            })
            .is_ok();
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
            self.fetch_remote_sources();
        }
        self.show_booksource(Refresh::Full)
    }

    fn booksource_page_size(&self) -> usize {
        ui::rows_per_page(self.ui.bounds().size(), &self.styles)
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

    fn booksource_row(&mut self, book: &SearchBook) -> ui::Row {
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
                    base: a::CANCEL,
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
                    base: a::OPEN,
                    active: true,
                });
                if self.booksource.transfer.is_none() {
                    buttons.push(ui::RowAction {
                        label: Msg::BooksourceDownload,
                        base: a::UPDATE,
                        active: false,
                    });
                }
            }
            if self.booksource.transfer.is_none() {
                buttons.push(ui::RowAction {
                    label: Msg::BooksourceDownload,
                    base: a::DOWNLOAD,
                    active: false,
                });
            }
            let downloaded_tag = local
                .then(|| self.booksource.cache.get(&book.source_book_key))
                .flatten()
                .map(|c| c.effective_end_chapter())
                .filter(|&end| end > 0)
                .map(|end| format!("已下至第{end}章"));
            let mut parts: Vec<String> = Vec::new();
            if let Some(tag) = downloaded_tag {
                parts.push(tag);
            }
            if !book.author.trim().is_empty() {
                parts.push(book.author.trim().to_string());
            }
            if let Some(latest) = book
                .latest_chapter
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(latest.to_string());
            }
            parts.join(" · ")
        };
        let cover = self
            .booksource_local_id(book)
            .and_then(|id| self.lib.book(&id).cloned())
            .and_then(|rec| self.covers.get(&self.lib, &rec));
        ui::Row {
            title: book.name.clone(),
            source_name: book.source_name.clone(),
            subtitle,
            buttons,
            cover,
        }
    }

    pub(crate) fn show_booksource(&mut self, refresh: Refresh) -> Result<(), Error> {
        self.with_library_channels(|app| app.show_booksource_with_channels(refresh))
    }

    fn show_booksource_with_channels(&mut self, refresh: Refresh) -> Result<(), Error> {
        let per_page = self.booksource_page_size();
        let pages = self.booksource.results.len().div_ceil(per_page).max(1);
        self.booksource.page = self.booksource.page.min(pages - 1);

        let visible: Vec<_> = self
            .booksource
            .results
            .iter()
            .skip(self.booksource.page * per_page)
            .take(per_page)
            .cloned()
            .collect();
        let rows: Vec<_> = visible
            .iter()
            .map(|book| self.booksource_row(book))
            .collect();

        let picker_per_page = ui::sources_per_page(self.ui.bounds().size(), &self.styles);
        let total_sources = self.booksource.all_sources().len();
        let picker_pages = total_sources.div_ceil(picker_per_page).max(1);
        self.booksource.source_picker_page = self.booksource.source_picker_page.min(picker_pages - 1);

        let state = &self.booksource;
        let all_sources = state.all_sources();
        let enabled_source_count = state.enabled_source_count();
        let source_details: Vec<(String, String, bool, bool)> = all_sources
            .iter()
            .map(|s| (s.name().to_string(), s.detail(), s.enabled(), s.is_local()))
            .collect();
        let source_choices: Vec<SourceChoice<'_>> = source_details
            .iter()
            .map(|(name, detail, enabled, is_local)| SourceChoice {
                name,
                detail,
                enabled: *enabled,
                is_local: *is_local,
            })
            .collect();
        let add_source = state.add_source.as_ref().map(|add| AddSourceModal {
            qr_url: add.server.as_ref().map(BookSourceImportServer::url),
            url_input: &add.url_input,
            busy: add.busy,
            message: &add.message,
        });
        let download_modal = state.download_modal.as_ref().map(|dl| {
            let total = dl.total_chapters();
            let (start_chapter, end_chapter) = dl.resolved_range();
            DownloadRangeModal {
                book_title: &dl.book.name,
                author: &dl.book.author,
                loading: dl.loading,
                error: dl.error.as_deref(),
                total_chapters: total,
                latest_title: dl.toc.as_ref().and_then(|t| t.title_at(total)),
                mode: dl.mode,
                active_field: dl.active_field,
                start_input: &dl.start_input,
                end_input: &dl.end_input,
                start_chapter,
                end_chapter,
                start_title: dl.toc.as_ref().and_then(|t| t.title_at(start_chapter)),
                end_title: dl.toc.as_ref().and_then(|t| t.title_at(end_chapter)),
            }
        });

        let active_banner = state.transfer.as_ref().map(|t| {
            if t.admission.is_some() {
                format!("后台入库中：《{}》", t.book.name)
            } else {
                match t.progress {
                    Progress::Building(done, total) if total > 0 => {
                        format!("后台下载中：《{}》 第 {done}/{total} 章", t.book.name)
                    }
                    Progress::Downloading(Some(p)) => {
                        format!("后台下载中：《{}》 {p}%", t.book.name)
                    }
                    _ => format!("后台下载中：《{}》", t.book.name),
                }
            }
        });
        let message = if state.busy && !state.message_text.is_empty() {
            state.message_text.clone()
        } else if state.busy {
            tr(Msg::BooksourceLoading).to_string()
        } else if let Some(banner) = active_banner {
            banner
        } else if !state.message_text.is_empty() {
            state.message_text.clone()
        } else if all_sources.is_empty() {
            "暂无书源，请点击右上角「+ 添加书源」".to_string()
        } else if rows.is_empty() {
            if state.query.is_empty() {
                "全书源统一检索书名/作者...".to_string()
            } else {
                tr(Msg::BooksourceNoBooks).to_string()
            }
        } else {
            String::new()
        };

        let facts = Facts::status(&self.battery);
        let model = ui::Shelf {
            status: facts.status_line(),
            local_count: self.lib.books().len(),
            channels: self.channel_visibility(),
            enabled_source_count,
            sources: &source_choices,
            show_source_picker: state.show_source_picker,
            source_picker_page: state.source_picker_page,
            add_source,
            download_modal,
            query: &state.query,
            search_input: state.search_input.as_ref(),
            rows: &rows,
            message: &message,
            page: state.page,
            pages,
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
        _source_urls: Vec<String>,
    ) -> Result<(), Error> {
        self.start_booksource_search(query);
        self.show_booksource(Refresh::Full)
    }

    fn start_booksource_search(&mut self, query: String) {
        let query = query.trim().to_string();
        if query.is_empty() || self.booksource.busy {
            return;
        }
        let mut local_urls: HashSet<String> = HashSet::new();
        let mut enabled_local: Vec<LocalBookSource> = self
            .booksource
            .local_sources
            .iter()
            .filter(|s| {
                local_urls.insert(norm_source_url(&s.book_source_url).to_string());
                s.enabled
            })
            .cloned()
            .collect();
        let mut remote_urls: HashSet<String> = HashSet::new();
        let enabled_remote_urls: Vec<String> = self
            .booksource
            .remote_sources
            .iter()
            .filter(|s| {
                let key = norm_source_url(&s.source_url).to_string();
                remote_urls.insert(key.clone());
                s.enabled
                    && !local_urls.contains(&key)
                    && !self.booksource.is_source_disabled(&s.source_url)
            })
            .map(|s| s.source_url.clone())
            .collect();
        // Built-in default sources not covered by remote gateway are searched directly on device.
        let mut fallback_builtin: Vec<LocalBookSource> = Vec::new();
        for s in &self.booksource.builtin_sources {
            let key = norm_source_url(&s.book_source_url);
            if local_urls.contains(key)
                || !s.enabled
                || self.booksource.is_source_disabled(&s.book_source_url)
            {
                continue;
            }
            if remote_urls.contains(key) {
                fallback_builtin.push(s.clone());
            } else {
                enabled_local.push(s.clone());
            }
        }

        if enabled_local.is_empty() && enabled_remote_urls.is_empty() {
            self.booksource.message_text = "请先在「书源管理」中启用至少一个书源".into();
            return;
        }

        self.booksource.query = query.clone();
        self.booksource.search_input = None;
        self.booksource.message_text.clear();
        self.booksource.page = 0;

        let config = self.booksource_config();
        self.net
            .reconcile_entries(self.net.accounts.booksource_allow_entries());
        self.booksource.busy = self
            .net
            .spawn_booksource(move |_| {
                let policy = Net::policy();
                let mut combined = Vec::new();
                let mut last_err: Option<BookSourceError> = None;
                let mut remote_failed = false;

                if !enabled_remote_urls.is_empty() {
                    let client =
                        BookSourceClient::new(config, BookSourceTransport::new(policy.clone()));
                    match client.search_in_sources(&query, &enabled_remote_urls, 1) {
                        Ok(resp) => combined.extend(resp.books),
                        Err(err) => {
                            last_err = Some(err);
                            remote_failed = true;
                        }
                    }
                }
                if remote_failed && !fallback_builtin.is_empty() {
                    enabled_local.extend(fallback_builtin);
                }
                let (local_books, local_err) =
                    search_local_sources_concurrent(&enabled_local, &query, &policy);
                combined.extend(local_books);
                if last_err.is_none() {
                    if let Some(err) = local_err {
                        last_err = Some(BookSourceError::Config(err));
                    }
                }

                let reply = if combined.is_empty() {
                    if let Some(err) = last_err {
                        Err(err)
                    } else {
                        Ok(Response::Books(
                            query.clone(),
                            SearchResponse {
                                ok: true,
                                query: Some(query),
                                page: 1,
                                has_more: false,
                                books: Vec::new(),
                            },
                        ))
                    }
                } else {
                    let ranked = merge_and_rank_search_books(&query, combined);
                    Ok(Response::Books(
                        query.clone(),
                        SearchResponse {
                            ok: true,
                            query: Some(query),
                            page: 1,
                            has_more: false,
                            books: ranked,
                        },
                    ))
                };
                Done::Request(reply)
            })
            .is_ok();
    }

    fn start_import_from_url(&mut self, url: String) {
        let url = url.trim().to_string();
        if url.is_empty() {
            return;
        }
        if let Some(add) = &mut self.booksource.add_source {
            add.busy = true;
            add.message = "正在获取书源...".into();
        }
        self.booksource.busy = self
            .net
            .spawn_booksource(move |_| {
                let res = fetch_legado_sources_from_url(&url, &Net::policy());
                Done::Request(Ok(Response::ImportedSources(res)))
            })
            .is_ok();
    }

    fn apply_imported_sources(&mut self, res: Result<Vec<LocalBookSource>, String>) {
        match res {
            Ok(sources) => {
                let count = sources.len();
                self.booksource.merge_local_sources(sources);
                let dir = self.lib.data_dir().to_path_buf();
                let _ = self.booksource.save_local_sources(&dir);
                self.booksource.add_source = None;
                self.booksource.message_text = format!("已导入 {count} 个书源");
            }
            Err(err) => {
                if let Some(add) = &mut self.booksource.add_source {
                    add.busy = false;
                    add.message = err;
                } else {
                    self.booksource.message_text = err;
                }
            }
        }
    }
}

fn matches_hash(id: &str, hash: &str) -> bool {
    id == hash
        || id
            .strip_prefix(hash)
            .is_some_and(|suffix| suffix.starts_with('-'))
}

impl App {
    fn open_download_modal(&mut self, book: SearchBook) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() {
            return;
        }
        let cached_rule = self.booksource.find_cached_rule(&book.source_url);
        let config = self.booksource_config();
        let data_dir = self.lib.data_dir().to_path_buf();
        let book_key = book.source_book_key.clone();
        let book_for_bg = book.clone();
        self.booksource.download_modal = Some(DownloadModalState {
            book,
            loading: true,
            error: None,
            toc: None,
            mode: DownloadMode::All,
            active_field: RangeField::Start,
            start_input: "1".into(),
            end_input: "1".into(),
        });
        let started = self.net.spawn_booksource(move |_| {
            let result = fetch_toc_for_book(cached_rule, config, &data_dir, &book_for_bg);
            Done::Request(Ok(Response::BookToc { book_key, result }))
        });
        if started.is_err() {
            if let Some(modal) = &mut self.booksource.download_modal {
                modal.loading = false;
                modal.error = Some(tr(Msg::BooksourceError).into());
            }
        }
    }

    fn start_booksource_update(&mut self, book: SearchBook) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() || self.booksource.busy {
            return;
        }
        let dir = self.booksource_dir();
        let Some(cached) = self.booksource.cache.get(&book.source_book_key).cloned() else {
            self.open_download_modal(book);
            return;
        };
        let Some(local_path) = cached.path(&dir).filter(|p| p.is_file()) else {
            self.open_download_modal(book);
            return;
        };
        let downloaded_start = cached.effective_start_chapter();
        let downloaded_end = cached.effective_end_chapter();
        let cached_rule = self.booksource.find_cached_rule(&book.source_url);
        let config = self.booksource_config();
        let data_dir = self.lib.data_dir().to_path_buf();
        self.booksource.message_text = format!("正在检查《{}》最新章节...", book.name);
        let book_for_bg = book.clone();
        self.booksource.busy = self
            .net
            .spawn_booksource(move |_| {
                let result = fetch_toc_for_book(cached_rule, config, &data_dir, &book_for_bg);
                Done::Request(Ok(Response::UpdateCheckToc {
                    book: book_for_bg,
                    local_path,
                    downloaded_start,
                    downloaded_end,
                    result,
                }))
            })
            .is_ok();
    }

    fn start_booksource_incremental_update(
        &mut self,
        book: SearchBook,
        local_path: PathBuf,
        downloaded_start: usize,
        append_range: (usize, usize),
        toc: FetchedToc,
    ) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() {
            return;
        }
        let root = scan_root(&self.root);
        let cancel = Arc::new(AtomicBool::new(false));
        let running = cancel.clone();
        let selected = book.clone();
        let (append_start, append_end) = append_range;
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
                .and_then(|staging| {
                    let policy = Net::policy();
                    let existing = read_stored_epub_chapters(&local_path).ok();
                    let res = match (toc, existing) {
                        (FetchedToc::Legado { rule, chapters }, Some(existing_chapters)) => {
                            download_legado_epub_append(
                                &rule,
                                &book,
                                existing_chapters,
                                downloaded_start,
                                append_range,
                                Some(chapters),
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                        (FetchedToc::Gateway { chapters }, Some(existing_chapters)) => {
                            download_direct_from_toc_chapters_append(
                                &book,
                                &chapters,
                                existing_chapters,
                                downloaded_start,
                                append_range,
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                        (FetchedToc::Legado { rule, chapters }, None) => {
                            download_legado_epub_range(
                                &rule,
                                &book,
                                Some((downloaded_start, append_end)),
                                Some(chapters),
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                        (FetchedToc::Gateway { chapters }, None) => {
                            download_direct_from_toc_chapters_range(
                                &book,
                                &chapters,
                                Some((downloaded_start, append_end)),
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                    };
                    if let Err(e) = aristotle_library::epub::extract(&res.0.path, false) {
                        let _ = fs::remove_file(&res.0.path);
                        return Err(e.to_string());
                    }
                    Ok(res)
                });
            Done::Download(result)
        });
        if started.is_ok() {
            let new_count = append_end.saturating_sub(append_start) + 1;
            self.booksource.message_text =
                format!("正在补齐《{}》新增 {new_count} 章（第 {append_start}-{append_end} 章）", selected.name);
            let title = format!("{} (更新+{new_count}章)", selected.name);
            self.downloads.start(
                crate::downloader::DownloadChannel::BookSource,
                selected.source_book_key.clone(),
                title,
                Some(cancel.clone()),
                Some(crate::downloader::RetryPayload::BookSource {
                    book: selected.clone(),
                    chapter_range: Some((downloaded_start, append_end)),
                }),
            );
            let _ = self.sync_download_status_bar(false);
            self.booksource.transfer = Some(Transfer {
                book: selected,
                cancel,
                progress: Progress::Building(0, new_count),
                last_progress_paint: None,
                last_painted_done: 0,
                target_range: Some((downloaded_start, append_end)),
                downloaded: None,
                admission: None,
                replaced_id: None,
            });
        } else {
            self.booksource.message_text = tr(Msg::BooksourceError).into();
        }
    }

    pub(crate) fn start_booksource_download(
        &mut self,
        book: SearchBook,
        chapter_range: Option<(usize, usize)>,
        prefetched_toc: Option<FetchedToc>,
    ) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() {
            return;
        }
        let cached_rule = self.booksource.find_cached_rule(&book.source_url);
        let config = self.booksource_config();
        let data_dir = self.lib.data_dir().to_path_buf();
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
                .and_then(|staging| {
                    let policy = Net::policy();
                    let res = match prefetched_toc {
                        Some(FetchedToc::Legado { rule, chapters }) => {
                            download_legado_epub_range(
                                &rule,
                                &book,
                                chapter_range,
                                Some(chapters),
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                        Some(FetchedToc::Gateway { chapters }) => {
                            download_direct_from_toc_chapters_range(
                                &book,
                                &chapters,
                                chapter_range,
                                &staging,
                                &policy,
                                &running,
                                &mut |done, total| {
                                    let _ =
                                        tx.send(Done::Progress(Progress::Building(done, total)));
                                },
                            )?
                        }
                        None => {
                            if let Some(src) = cached_rule {
                                download_legado_epub_range(
                                    &src,
                                    &book,
                                    chapter_range,
                                    None,
                                    &staging,
                                    &policy,
                                    &running,
                                    &mut |done, total| {
                                        let _ = tx
                                            .send(Done::Progress(Progress::Building(done, total)));
                                    },
                                )?
                            } else {
                                let client = BookSourceClient::new(
                                    config,
                                    BookSourceTransport::new(policy.clone()),
                                );
                                match client.get_source_rule(&book.source_url) {
                                    Ok(rule_val) => {
                                        let src: LocalBookSource =
                                            serde_json::from_value(rule_val)
                                                .map_err(|e| format!("解析云端书源规则失败: {e}"))?;
                                        cache_remote_rule_on_disk(&data_dir, &src);
                                        download_legado_epub_range(
                                            &src,
                                            &book,
                                            chapter_range,
                                            None,
                                            &staging,
                                            &policy,
                                            &running,
                                            &mut |done, total| {
                                                let _ = tx.send(Done::Progress(
                                                    Progress::Building(done, total),
                                                ));
                                            },
                                        )?
                                    }
                                    Err(BookSourceError::NotFound(_)) => {
                                        let toc = client
                                            .get_book_toc(&book.source_url, &book.book_url)
                                            .map_err(|e| e.to_string())?;
                                        download_direct_from_toc_chapters_range(
                                            &book,
                                            &toc.chapters,
                                            chapter_range,
                                            &staging,
                                            &policy,
                                            &running,
                                            &mut |done, total| {
                                                let _ = tx.send(Done::Progress(
                                                    Progress::Building(done, total),
                                                ));
                                            },
                                        )?
                                    }
                                    Err(err) => return Err(err.to_string()),
                                }
                            }
                        }
                    };
                    if let Err(e) = aristotle_library::epub::extract(&res.0.path, false) {
                        let _ = fs::remove_file(&res.0.path);
                        return Err(e.to_string());
                    }
                    Ok(res)
                });
            Done::Download(result)
        });
        if started.is_ok() {
            self.booksource.message_text.clear();
            let title = if let Some((s, e)) = chapter_range {
                format!("{} ({s}-{e}章)", selected.name)
            } else {
                selected.name.clone()
            };
            self.downloads.start(
                crate::downloader::DownloadChannel::BookSource,
                selected.source_book_key.clone(),
                title,
                Some(cancel.clone()),
                Some(crate::downloader::RetryPayload::BookSource {
                    book: selected.clone(),
                    chapter_range,
                }),
            );
            let _ = self.sync_download_status_bar(false);
            self.booksource.transfer = Some(Transfer {
                book: selected,
                cancel,
                progress: Progress::Building(0, 0),
                last_progress_paint: None,
                last_painted_done: 0,
                target_range: chapter_range,
                downloaded: None,
                admission: None,
                replaced_id: None,
            });
        } else {
            self.booksource.message_text = tr(Msg::BooksourceError).into();
        }
    }

    fn booksource_book_action(
        &mut self,
        id: aristotle_ui::tree::ActionId,
        book: SearchBook,
    ) -> Result<(), Error> {
        if id == a::OPEN {
            if let Some(local) = self.booksource_local_id(&book).map(str::to_owned) {
                return self.open_book(&local, None);
            }
        } else if id == a::CANCEL {
            if let Some(job) = &self.booksource.transfer {
                if job.admission.is_none() && job.book.source_book_key == book.source_book_key {
                    job.cancel.store(true, Ordering::Relaxed);
                }
            }
        } else if id == a::UPDATE {
            self.start_booksource_update(book);
            let refresh = if self.booksource.download_modal.is_some() {
                Refresh::Full
            } else {
                Refresh::Auto
            };
            return self.show_booksource(refresh);
        } else {
            self.open_download_modal(book);
            return self.show_booksource(Refresh::Full);
        }
        self.show_booksource(Refresh::Auto)
    }

    pub(crate) fn turn_booksource_page(&mut self, forward: bool) -> Result<(), Error> {
        if self.booksource_modal_active() || self.booksource.search_input.is_some() {
            return Ok(());
        }
        let pages = self
            .booksource
            .results
            .len()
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

        // Add-source modal handles its own actions and keyboard.
        if let Some(add) = &mut self.booksource.add_source {
            if id == a::CLOSE_ADD_SOURCE {
                self.booksource.add_source = None;
                return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
            }
            if !add.busy {
                match add
                    .url_input
                    .handle_action(id, a::SUBMIT_ADD_URL, a::CLOSE_ADD_SOURCE)
                {
                    TextInputOutcome::Changed => {
                        return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                    }
                    TextInputOutcome::Cancel => {
                        self.booksource.add_source = None;
                        return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                    }
                    TextInputOutcome::Submit(url) => {
                        self.start_import_from_url(url);
                        return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                    }
                    TextInputOutcome::None => {}
                }
            }
            return Ok(Flow::Continue);
        }

        // Source management modal
        if self.booksource.show_source_picker {
            let per_page = ui::sources_per_page(self.ui.bounds().size(), &self.styles);
            let total_pages = self.booksource.all_sources().len().div_ceil(per_page).max(1);
            match id {
                a::CLOSE_SOURCE_PICKER => {
                    self.booksource.show_source_picker = false;
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                a::ADD_SOURCE => {
                    self.booksource.show_source_picker = false;
                    self.open_add_booksource();
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                a::SOURCE_PICKER_PREV => {
                    self.booksource.source_picker_page =
                        self.booksource.source_picker_page.saturating_sub(1);
                    return self.show_booksource(Refresh::Clean).map(|_| Flow::Continue);
                }
                a::SOURCE_PICKER_NEXT => {
                    self.booksource.source_picker_page =
                        (self.booksource.source_picker_page + 1).min(total_pages - 1);
                    return self.show_booksource(Refresh::Clean).map(|_| Flow::Continue);
                }
                id if (a::TOGGLE_SOURCE_BASE..a::TOGGLE_SOURCE_BASE + a::MAX_SOURCE_SLOTS)
                    .contains(&id) =>
                {
                    let slot = (id - a::TOGGLE_SOURCE_BASE) as usize;
                    let idx = self.booksource.source_picker_page * per_page + slot;
                    let dir = self.lib.data_dir().to_path_buf();
                    self.booksource.toggle_source_at(idx, &dir);
                    return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                }
                id if (a::DELETE_SOURCE_BASE..a::DELETE_SOURCE_BASE + a::MAX_SOURCE_SLOTS)
                    .contains(&id) =>
                {
                    let slot = (id - a::DELETE_SOURCE_BASE) as usize;
                    let idx = self.booksource.source_picker_page * per_page + slot;
                    let dir = self.lib.data_dir().to_path_buf();
                    self.booksource.delete_local_source_at(idx, &dir);
                    return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                }
                _ => return Ok(Flow::Continue),
            }
        }

        // Pre-download chapter range picker modal (3 options + numeric keypad)
        if self.booksource.download_modal.is_some() {
            match id {
                a::CLOSE_DOWNLOAD_MODAL => {
                    self.booksource.download_modal = None;
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                a::CONFIRM_DOWNLOAD => {
                    let ready = self
                        .booksource
                        .download_modal
                        .as_ref()
                        .is_some_and(|m| !m.loading);
                    if ready {
                        if let Some(modal) = self.booksource.download_modal.take() {
                            let range = modal.toc.as_ref().map(|_| modal.resolved_range());
                            self.start_booksource_download(modal.book, range, modal.toc);
                        }
                        return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                    }
                    return Ok(Flow::Continue);
                }
                _ => {
                    if let Some(modal) = &mut self.booksource.download_modal {
                        let total = modal.total_chapters();
                        if total > 0 {
                            let mut changed = true;
                            match id {
                                a::MODE_ALL => {
                                    modal.mode = DownloadMode::All;
                                    modal.start_input = "1".into();
                                    modal.end_input = total.to_string();
                                }
                                a::MODE_LATEST => {
                                    modal.mode = DownloadMode::Latest;
                                    let latest_start = total.saturating_sub(49).max(1);
                                    modal.start_input = latest_start.to_string();
                                    modal.end_input = total.to_string();
                                }
                                a::MODE_CUSTOM => {
                                    modal.mode = DownloadMode::Custom;
                                    modal.active_field = RangeField::Start;
                                }
                                a::FOCUS_START => {
                                    modal.mode = DownloadMode::Custom;
                                    modal.active_field = RangeField::Start;
                                }
                                a::FOCUS_END => {
                                    modal.mode = DownloadMode::Custom;
                                    modal.active_field = RangeField::End;
                                }
                                a::KEY_CLEAR => {
                                    modal.mode = DownloadMode::Custom;
                                    modal.active_buf_mut().clear();
                                }
                                a::KEY_BACKSPACE => {
                                    modal.mode = DownloadMode::Custom;
                                    modal.active_buf_mut().pop();
                                }
                                _ if a::digit(id).is_some() => {
                                    modal.mode = DownloadMode::Custom;
                                    let d = a::digit(id).unwrap();
                                    let buf = modal.active_buf_mut();
                                    if buf == "0" {
                                        buf.clear();
                                    }
                                    if buf.len() < 5 {
                                        buf.push((b'0' + d) as char);
                                    }
                                }
                                _ => changed = false,
                            }
                            if changed {
                                // Use clean grayscale refresh (Auto) over the modal scrim instead of
                                // A2 Transient to prevent e-ink ghosting/smudging.
                                return self
                                    .show_booksource(Refresh::Auto)
                                    .map(|_| Flow::Continue);
                            }
                        }
                    }
                    return Ok(Flow::Continue);
                }
            }
        }

        // Inline search keyboard
        if let Some(search) = &mut self.booksource.search_input {
            match search.handle_action(id, a::SUBMIT_SEARCH, a::CLOSE_SEARCH) {
                TextInputOutcome::Changed => {
                    return self.show_booksource(Refresh::Auto).map(|_| Flow::Continue);
                }
                TextInputOutcome::Cancel => {
                    self.booksource.search_input = None;
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                TextInputOutcome::Submit(query) => {
                    self.start_booksource_search(query);
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                TextInputOutcome::None => return Ok(Flow::Continue),
            }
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
            a::OPEN_SOURCE_PICKER => {
                self.booksource.show_source_picker = true;
            }
            a::ADD_SOURCE => {
                self.open_add_booksource();
            }
            a::OPEN_SEARCH if !self.booksource.busy => {
                let zh = aristotle_i18n::language() == "zh";
                let initial = self.booksource.query.clone();
                self.booksource.search_input = Some(BookSourceTextInput::new(&initial, zh));
            }
            _ => {
                let per_page = self.booksource_page_size();
                for base in [a::OPEN, a::UPDATE, a::CANCEL, a::DOWNLOAD] {
                    if let Some(slot) = a::slot(id, base).filter(|slot| *slot < per_page) {
                        let index = self.booksource.page * per_page + slot;
                        if let Some(book) = self.booksource.results.get(index).cloned() {
                            return self
                                .booksource_book_action(base, book)
                                .map(|_| Flow::Continue);
                        }
                    }
                }
                return Ok(Flow::Continue);
            }
        }
        self.show_booksource(Refresh::Full)?;
        Ok(Flow::Continue)
    }

    fn open_add_booksource(&mut self) {
        let server = BookSourceImportServer::start().ok();
        let message = if server.is_none() {
            "局域网服务未启动，请直接填写在线书源地址".to_string()
        } else {
            String::new()
        };
        self.booksource.add_source = Some(AddSourceState {
            server,
            url_input: BookSourceTextInput::new("", false),
            busy: false,
            message,
        });
    }

    pub(crate) fn booksource_modal_active(&self) -> bool {
        matches!(self.screen, Screen::BookSource)
            && (self.booksource.show_source_picker
                || self.booksource.add_source.is_some()
                || self.booksource.download_modal.is_some())
    }

    fn apply_booksource_reply(&mut self, reply: Response) {
        match reply {
            Response::Registered(token) => {
                let mut accounts = self.net.accounts.clone();
                let settings = accounts
                    .booksource
                    .get_or_insert_with(|| BookSourceSettings::official(""));
                settings.device_token = token;
                if accounts.save(&self.net.paths.state).is_ok() {
                    self.net.accounts = accounts;
                    self.fetch_remote_sources();
                }
            }
            Response::RemoteSources(sources) => {
                self.booksource.loaded = true;
                self.booksource.remote_sources = sources;
            }
            Response::Books(query, result) => {
                self.booksource.query = query;
                self.booksource.page = 0;
                self.booksource.results = result.books;
                if self.booksource.results.is_empty() {
                    self.booksource.message_text = tr(Msg::BooksourceNoBooks).into();
                } else {
                    let source_count: HashSet<&str> = self
                        .booksource
                        .results
                        .iter()
                        .map(|b| b.source_url.as_str())
                        .collect();
                    self.booksource.message_text = format!(
                        "共找到 {} 本（来自 {} 个书源）",
                        self.booksource.results.len(),
                        source_count.len()
                    );
                }
            }
            Response::ImportedSources(res) => {
                self.apply_imported_sources(res);
            }
            Response::BookToc { book_key, result } => {
                if let Some(modal) = &mut self.booksource.download_modal {
                    if modal.book.source_book_key == book_key {
                        modal.loading = false;
                        match result {
                            Ok(toc) => {
                                let total = toc.len().max(1);
                                modal.mode = DownloadMode::All;
                                modal.start_input = "1".into();
                                modal.end_input = total.to_string();
                                modal.toc = Some(toc);
                                modal.error = None;
                            }
                            Err(err) => {
                                modal.error = Some(err);
                            }
                        }
                    }
                }
            }
            Response::UpdateCheckToc {
                book,
                local_path,
                downloaded_start,
                downloaded_end,
                result,
            } => match result {
                Ok(toc) => {
                    let total = toc.len();
                    if total <= downloaded_end {
                        self.booksource.message_text =
                            format!("《{}》已是最新（共 {total} 章）", book.name);
                    } else {
                        self.start_booksource_incremental_update(
                            book,
                            local_path,
                            downloaded_start,
                            (downloaded_end + 1, total),
                            toc,
                        );
                    }
                }
                Err(err) => {
                    self.booksource.message_text = format!("检查更新失败：{err}");
                }
            },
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
            let target_range = Some((
                entry.effective_start_chapter(),
                entry.effective_end_chapter(),
            ));
            self.booksource.transfer = Some(Transfer {
                book: entry.book.clone(),
                cancel: Arc::new(AtomicBool::new(false)),
                progress: Progress::Downloading(Some(100)),
                last_progress_paint: None,
                last_painted_done: 0,
                target_range,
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
        target_range: Option<(usize, usize)>,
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
            .filter(|entry| entry.filename == staged)
            .and_then(|entry| entry.path(&dir))
            .unwrap_or_else(|| {
                aristotle_net::download::unique_path(&dir, staged.trim_end_matches(".epub"), "epub")
            });
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| crate::format_err!("invalid Cloud BookSource filename"))?
            .to_owned();
        let (start_chapter, end_chapter) = match target_range {
            Some((s, e)) => (s.max(1), e.max(s.max(1))),
            None => (1, chapters),
        };
        let entry = CachedBook {
            book,
            filename,
            hash: downloaded.book_hash.clone(),
            chapters,
            start_chapter,
            end_chapter,
            staged: Some(staged.to_owned()),
        };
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
                self.booksource.message_text = tr(Msg::BooksourceCancelled).into();
                self.downloads.mark_cancelled(
                    crate::downloader::DownloadChannel::BookSource,
                    &transfer.book.source_book_key,
                );
                let _ = self.sync_download_status_bar(false);
                return true;
            }
            transfer.replaced_id = self.booksource_local_id(&transfer.book).map(str::to_owned);
            match self.cache_booksource_download(
                transfer.book.clone(),
                &file,
                chapters,
                transfer.target_range,
            ) {
                Ok(entry) => {
                    transfer.admission = Some(entry);
                    self.downloads.set_admitting(
                        crate::downloader::DownloadChannel::BookSource,
                        &transfer.book.source_book_key,
                    );
                    let _ = self.sync_download_status_bar(false);
                    changed = true;
                }
                Err(_) => {
                    let _ = fs::remove_file(&file.path);
                    self.booksource.message_text = tr(Msg::BooksourceError).into();
                    self.downloads.mark_failed(
                        crate::downloader::DownloadChannel::BookSource,
                        &transfer.book.source_book_key,
                        tr(Msg::BooksourceError).into(),
                    );
                    let _ = self.sync_download_status_bar(false);
                    return true;
                }
            }
        }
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
                    self.booksource.message_text = tr(Msg::BooksourceError).into();
                    self.downloads.mark_failed(
                        crate::downloader::DownloadChannel::BookSource,
                        &transfer.book.source_book_key,
                        tr(Msg::BooksourceError).into(),
                    );
                    let _ = self.sync_download_status_bar(false);
                    return true;
                }
                self.admit_explicit_file(&path);
            }
            if self.scan_task.is_none() {
                self.booksource.message_text = tr(Msg::BooksourceError).into();
                self.downloads.mark_failed(
                    crate::downloader::DownloadChannel::BookSource,
                    &transfer.book.source_book_key,
                    tr(Msg::BooksourceError).into(),
                );
                let _ = self.sync_download_status_bar(false);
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
        let book_key = entry.book.source_book_key.clone();
        if let Some(book_id) = self.booksource_local_id(&entry.book).map(str::to_owned) {
            if entry.staged.take().is_some() && self.save_booksource_entry(entry).is_err() {
                self.booksource.message_text = tr(Msg::BooksourceError).into();
                self.downloads.mark_failed(
                    crate::downloader::DownloadChannel::BookSource,
                    &book_key,
                    tr(Msg::BooksourceError).into(),
                );
            } else {
                self.downloads.mark_completed(
                    crate::downloader::DownloadChannel::BookSource,
                    &book_key,
                    Some(book_id),
                );
            }
        } else {
            self.booksource.message_text = tr(Msg::BooksourceError).into();
            self.downloads.mark_failed(
                crate::downloader::DownloadChannel::BookSource,
                &book_key,
                tr(Msg::BooksourceError).into(),
            );
        }
        self.booksource.transfer = None;
        self.sync_download_status_bar(false)?;
        if self.asleep.is_none()
            && self.ui.quick_panel_state().is_none()
            && matches!(self.screen, Screen::BookSource)
        {
            self.show_booksource(Refresh::Auto)?;
        }
        Ok(())
    }

    pub(crate) fn poll_booksource(&mut self) -> Result<(), Error> {
        let mut non_progress_changed = false;
        let mut progress_updated = false;

        // Poll LAN QR import server if Add Source modal is open.
        let payload = self
            .booksource
            .add_source
            .as_ref()
            .and_then(|add| add.server.as_ref())
            .and_then(BookSourceImportServer::try_recv);
        if let Some(payload) = payload {
            non_progress_changed = true;
            match payload {
                BookSourceImportPayload::Json(json) => {
                    let parsed = parse_legado_sources(&json);
                    self.apply_imported_sources(parsed);
                }
                BookSourceImportPayload::Url(url) => {
                    self.start_import_from_url(url);
                }
            }
        }

        let done = self.net.poll_booksource();
        for event in done {
            match event {
                Done::Request(reply) => {
                    non_progress_changed = true;
                    self.booksource.busy = false;
                    match reply {
                        Ok(reply) => {
                            self.booksource.retried_auth = false;
                            self.apply_booksource_reply(reply);
                        }
                        Err(BookSourceError::Auth(_))
                            if !self.booksource.retried_auth
                                && self
                                    .net
                                    .accounts
                                    .booksource
                                    .as_ref()
                                    .is_some_and(|s| !s.device_token.trim().is_empty()) =>
                        {
                            self.booksource.retried_auth = true;
                            if let Some(settings) = &mut self.net.accounts.booksource {
                                settings.device_token.clear();
                                let _ = self.net.accounts.save(&self.net.paths.state);
                            }
                            self.fetch_remote_sources();
                        }
                        Err(err) => {
                            // Keep built-in default sources usable even if gateway is unreachable.
                            if !self.booksource.loaded {
                                self.booksource.loaded = true;
                            } else {
                                self.booksource.message_text = err.to_string();
                            }
                        }
                    }
                }
                Done::Progress(progress) => {
                    if let Some(transfer) = &mut self.booksource.transfer {
                        transfer.progress = progress;
                        let key = transfer.book.source_book_key.clone();
                        let dl_prog = match progress {
                            Progress::Building(done, total) => {
                                crate::downloader::DownloadProgress::Chapters { done, total }
                            }
                            Progress::Downloading(Some(p)) => {
                                crate::downloader::DownloadProgress::Percent(p.min(100) as u8)
                            }
                            Progress::Downloading(None) => {
                                crate::downloader::DownloadProgress::None
                            }
                        };
                        self.downloads.update_progress(
                            crate::downloader::DownloadChannel::BookSource,
                            &key,
                            dl_prog,
                        );
                        progress_updated = true;
                    }
                }
                Done::Download(result) => {
                    non_progress_changed = true;
                    if let Some(transfer) = &mut self.booksource.transfer {
                        match result {
                            Ok(file) => transfer.downloaded = Some(file),
                            Err(err) => {
                                let key = transfer.book.source_book_key.clone();
                                let cancelled = transfer.cancel.load(Ordering::Relaxed);
                                self.booksource.message_text = if cancelled {
                                    tr(Msg::BooksourceCancelled).into()
                                } else {
                                    err.clone()
                                };
                                self.booksource.transfer = None;
                                if cancelled {
                                    self.downloads.mark_cancelled(
                                        crate::downloader::DownloadChannel::BookSource,
                                        &key,
                                    );
                                } else {
                                    self.downloads.mark_failed(
                                        crate::downloader::DownloadChannel::BookSource,
                                        &key,
                                        err,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        if non_progress_changed {
            self.sync_download_status_bar(false)?;
        } else if progress_updated {
            self.sync_download_status_bar(true)?;
        }
        if self.asleep.is_none() {
            non_progress_changed |= self.advance_booksource_admission();
            if self.ui.quick_panel_state().is_none() && matches!(self.screen, Screen::BookSource) {
                if non_progress_changed {
                    self.show_booksource(Refresh::Auto)?;
                } else if progress_updated {
                    let should_paint = self.booksource.transfer.as_mut().is_some_and(|t| {
                        let (done_n, is_final) = match t.progress {
                            Progress::Building(d, total) => (d, total > 0 && d >= total),
                            Progress::Downloading(Some(p)) => (p as usize, p >= 100),
                            Progress::Downloading(None) => (0, false),
                        };
                        let now = Instant::now();
                        let paint = t.last_progress_paint.is_none()
                            || is_final
                            || (done_n != t.last_painted_done
                                && t.last_progress_paint
                                    .is_some_and(|prev| now.duration_since(prev) >= PROGRESS_PAINT_INTERVAL));
                        if paint {
                            t.last_progress_paint = Some(now);
                            t.last_painted_done = done_n;
                        }
                        paint
                    });
                    if should_paint && self.booksource.download_modal.is_none() {
                        // Use non-flashing A2 transient refresh for in-flight chapter progress ticks.
                        self.show_booksource(Refresh::Transient)?;
                    }
                }
            }
        }
        Ok(())
    }
}
