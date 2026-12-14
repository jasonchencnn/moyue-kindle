// SPDX-License-Identifier: AGPL-3.0-or-later
//! Cloud BookSource controller: default source selection, keyword search,
//! EPUB download + library admission, and QR JSON / URL source import.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aristotle_i18n::{tf, tr, Msg};
use aristotle_net::booksource::{
    download_epub_from_task, download_legado_epub, fetch_legado_sources_from_url,
    parse_legado_sources, search_legado_source, BookSourceImportPayload, BookSourceImportServer,
    BookSourceTransport, DownloadedEpub, LocalBookSource, MAX_DOWNLOAD,
};
use aristotle_net::store::BookSourceSettings;
use aristotle_ui::screens::booksource_shelf::{
    self as ui, action as a, AddSourceModal, BookSourceTextInput, SourceChoice, TextInputOutcome,
};
use inkread_core::booksource::{
    BookSourceClient, BookSourceConfig, BookSourceError, BuildEpubRequest, BuildTaskStatus,
    SearchBook, SearchResponse, SourceSummary,
};
use serde::{Deserialize, Serialize};

use crate::net::{BookSourceDone as Done, Net};
use crate::{scan_root, App, Direction, Error, Facts, Flow, Refresh, Screen, UiEvent};

const FOLDER: &str = "booksource";
const MAP_FILE: &str = "booksource-channel.json";
const SOURCES_FILE: &str = "booksource-sources.json";
const DEFAULT_SOURCE_FILE: &str = "booksource-default.json";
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

pub(crate) enum Response {
    RemoteSources(Vec<SourceSummary>),
    Registered(String),
    Books(String, SearchResponse),
    ImportedSources(Result<Vec<LocalBookSource>, String>),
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

struct AddSourceState {
    server: Option<BookSourceImportServer>,
    url_input: BookSourceTextInput,
    busy: bool,
    message: String,
}

#[derive(Clone)]
enum SourceRef<'a> {
    Local(&'a LocalBookSource),
    Remote(&'a SourceSummary),
}

impl<'a> SourceRef<'a> {
    fn url(&self) -> &str {
        match self {
            SourceRef::Local(s) => &s.book_source_url,
            SourceRef::Remote(s) => &s.source_url,
        }
    }

    fn name(&self) -> &str {
        match self {
            SourceRef::Local(s) => &s.book_source_name,
            SourceRef::Remote(s) => &s.source_name,
        }
    }

    fn detail(&self) -> String {
        match self {
            SourceRef::Local(s) => {
                let grp = s.book_source_group.as_deref().unwrap_or("本地书源");
                format!("{grp} · {}", s.book_source_url)
            }
            SourceRef::Remote(s) => {
                let grp = s.source_group.as_deref().unwrap_or("云端书源");
                format!("{grp} · {}", s.source_url)
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    page: usize,
    local_sources: Vec<LocalBookSource>,
    remote_sources: Vec<SourceSummary>,
    default_source: Option<String>,
    show_source_picker: bool,
    add_source: Option<AddSourceState>,
    search_input: Option<BookSourceTextInput>,
    query: String,
    results: Vec<SearchBook>,
    busy: bool,
    loaded: bool,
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
        let local_sources: Vec<LocalBookSource> = fs::read(dir.join(SOURCES_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        let default_source: Option<String> = fs::read(dir.join(DEFAULT_SOURCE_FILE))
            .ok()
            .and_then(|data| serde_json::from_slice::<String>(&data).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut state = Self {
            cache,
            local_sources,
            default_source,
            ..Self::default()
        };
        state.ensure_default_source();
        state
    }

    fn save_local_sources(&self, dir: &Path) -> Result<(), Error> {
        aristotle_library::index::write_atomic(
            &dir.join(SOURCES_FILE),
            &serde_json::to_vec_pretty(&self.local_sources)?,
        )?;
        Ok(())
    }

    fn save_default_source(&self, dir: &Path) -> Result<(), Error> {
        let val = self.default_source.as_deref().unwrap_or("");
        aristotle_library::index::write_atomic(
            &dir.join(DEFAULT_SOURCE_FILE),
            &serde_json::to_vec(val)?,
        )?;
        Ok(())
    }

    fn all_sources(&self) -> Vec<SourceRef<'_>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for s in &self.local_sources {
            if s.enabled && seen.insert(s.book_source_url.as_str()) {
                out.push(SourceRef::Local(s));
            }
        }
        for s in &self.remote_sources {
            if s.enabled && seen.insert(s.source_url.as_str()) {
                out.push(SourceRef::Remote(s));
            }
        }
        out
    }

    fn ensure_default_source(&mut self) {
        let all = self.all_sources();
        if all.is_empty() {
            self.default_source = None;
            return;
        }
        let valid = self
            .default_source
            .as_deref()
            .is_some_and(|url| all.iter().any(|s| s.url() == url));
        if !valid {
            self.default_source = Some(all[0].url().to_string());
        }
    }

    fn default_source_name(&self) -> String {
        let all = self.all_sources();
        self.default_source
            .as_deref()
            .and_then(|url| all.iter().find(|s| s.url() == url))
            .map(|s| s.name().to_string())
            .unwrap_or_default()
    }

    fn merge_local_sources(&mut self, incoming: Vec<LocalBookSource>) -> usize {
        let mut added = 0usize;
        for src in incoming {
            if let Some(existing) = self
                .local_sources
                .iter_mut()
                .find(|s| s.book_source_url == src.book_source_url)
            {
                *existing = src;
            } else {
                self.local_sources.push(src);
                added += 1;
            }
        }
        self.ensure_default_source();
        added
    }

    fn find_local_source(&self, url: &str) -> Option<LocalBookSource> {
        self.local_sources
            .iter()
            .find(|s| s.book_source_url == url)
            .cloned()
    }
}

fn download_remote(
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
        self.booksource.ensure_default_source();
        if !self.booksource.loaded && self.booksource.local_sources.is_empty() {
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

    fn booksource_row(&self, book: &SearchBook) -> ui::Row {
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
            } else if self.booksource.transfer.is_none() {
                buttons.push(ui::RowAction {
                    label: Msg::BooksourceDownload,
                    base: a::DOWNLOAD,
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
            buttons,
        }
    }

    pub(crate) fn show_booksource(&mut self, refresh: Refresh) -> Result<(), Error> {
        let per_page = self.booksource_page_size();
        let pages = self.booksource.results.len().div_ceil(per_page).max(1);
        self.booksource.page = self.booksource.page.min(pages - 1);

        let rows: Vec<_> = self
            .booksource
            .results
            .iter()
            .skip(self.booksource.page * per_page)
            .take(per_page)
            .map(|book| self.booksource_row(book))
            .collect();

        let state = &self.booksource;
        let all_sources = state.all_sources();
        let source_details: Vec<(String, String, bool)> = all_sources
            .iter()
            .map(|s| {
                (
                    s.name().to_string(),
                    s.detail(),
                    state.default_source.as_deref() == Some(s.url()),
                )
            })
            .collect();
        let source_choices: Vec<SourceChoice<'_>> = source_details
            .iter()
            .map(|(name, detail, selected)| SourceChoice {
                name,
                detail,
                selected: *selected,
            })
            .collect();
        let default_source_name = state.default_source_name();
        let add_source = state.add_source.as_ref().map(|add| AddSourceModal {
            qr_url: add.server.as_ref().map(BookSourceImportServer::url),
            url_input: &add.url_input,
            busy: add.busy,
            message: &add.message,
        });

        let message = if state.busy {
            tr(Msg::BooksourceLoading).to_string()
        } else if !state.message_text.is_empty() {
            state.message_text.clone()
        } else if all_sources.is_empty() {
            "暂无书源，请点击右上角「+ 添加书源」".to_string()
        } else if rows.is_empty() {
            if state.query.is_empty() {
                "输入关键词搜索当前默认书源".to_string()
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
            default_source_name: &default_source_name,
            sources: &source_choices,
            show_source_picker: state.show_source_picker,
            add_source,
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
        self.booksource.ensure_default_source();
        let Some(default_url) = self.booksource.default_source.clone() else {
            self.booksource.message_text = "请先添加并选择默认书源".into();
            return;
        };
        self.booksource.query = query.clone();
        self.booksource.search_input = None;
        self.booksource.message_text.clear();
        self.booksource.page = 0;

        if let Some(local) = self.booksource.find_local_source(&default_url) {
            let q = query.clone();
            self.booksource.busy = self
                .net
                .spawn_booksource(move |_| {
                    let reply = search_legado_source(&local, &q, 1, &Net::policy())
                        .map(|res| Response::Books(q, res))
                        .map_err(BookSourceError::Config);
                    Done::Request(reply)
                })
                .is_ok();
        } else {
            let config = self.booksource_config();
            self.net
                .reconcile_entries(self.net.accounts.booksource_allow_entries());
            self.booksource.busy = self
                .net
                .spawn_booksource(move |_| {
                    let client =
                        BookSourceClient::new(config, BookSourceTransport::new(Net::policy()));
                    let reply = client
                        .search_in_sources(&query, &[default_url], 1)
                        .map(|res| Response::Books(query, res));
                    Done::Request(reply)
                })
                .is_ok();
        }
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
                let _ = self.booksource.save_default_source(&dir);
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
    fn start_booksource_download(&mut self, book: SearchBook) {
        self.restore_booksource_admission();
        if self.booksource.transfer.is_some() {
            return;
        }
        let local_source = self.booksource.find_local_source(&book.source_url);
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
                .and_then(|staging| {
                    if let Some(src) = local_source {
                        let res = download_legado_epub(
                            &src,
                            &book,
                            &staging,
                            &Net::policy(),
                            &running,
                            &mut |done, total| {
                                let _ = tx.send(Done::Progress(Progress::Building(done, total)));
                            },
                        )?;
                        if let Err(e) = aristotle_library::epub::extract(&res.0.path, false) {
                            let _ = fs::remove_file(&res.0.path);
                            return Err(e.to_string());
                        }
                        Ok(res)
                    } else {
                        download_remote(config, book, staging, &running, tx)
                    }
                });
            Done::Download(result)
        });
        if started.is_ok() {
            self.booksource.message_text.clear();
            self.booksource.transfer = Some(Transfer {
                book: selected,
                cancel,
                progress: Progress::Building(0, 0),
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
        } else {
            self.start_booksource_download(book);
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

        // Default source picker modal
        if self.booksource.show_source_picker {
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
                id if (a::SELECT_SOURCE_BASE..a::SELECT_SOURCE_BASE + a::MAX_SOURCE_SLOTS)
                    .contains(&id) =>
                {
                    let idx = (id - a::SELECT_SOURCE_BASE) as usize;
                    if let Some(url) = self
                        .booksource
                        .all_sources()
                        .get(idx)
                        .map(|s| s.url().to_string())
                    {
                        self.booksource.default_source = Some(url);
                        let _ = self.booksource.save_default_source(self.lib.data_dir());
                    }
                    self.booksource.show_source_picker = false;
                    return self.show_booksource(Refresh::Full).map(|_| Flow::Continue);
                }
                _ => return Ok(Flow::Continue),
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
                for base in [a::OPEN, a::CANCEL, a::DOWNLOAD] {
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
            && (self.booksource.show_source_picker || self.booksource.add_source.is_some())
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
                self.booksource.ensure_default_source();
            }
            Response::Books(query, result) => {
                self.booksource.query = query;
                self.booksource.page = 0;
                self.booksource.results = result.books;
                if self.booksource.results.is_empty() {
                    self.booksource.message_text = tr(Msg::BooksourceNoBooks).into();
                } else {
                    self.booksource.message_text =
                        format!("共找到 {} 本", self.booksource.results.len());
                }
            }
            Response::ImportedSources(res) => {
                self.apply_imported_sources(res);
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
                    self.booksource.message_text = tr(Msg::BooksourceError).into();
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
                    return true;
                }
                self.admit_explicit_file(&path);
            }
            if self.scan_task.is_none() {
                self.booksource.message_text = tr(Msg::BooksourceError).into();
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
        if self.booksource_local_id(&entry.book).is_some() {
            if entry.staged.take().is_some() && self.save_booksource_entry(entry).is_err() {
                self.booksource.message_text = tr(Msg::BooksourceError).into();
            }
        } else {
            self.booksource.message_text = tr(Msg::BooksourceError).into();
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
        let mut changed = false;

        // Poll LAN QR import server if Add Source modal is open.
        let payload = self
            .booksource
            .add_source
            .as_ref()
            .and_then(|add| add.server.as_ref())
            .and_then(BookSourceImportServer::try_recv);
        if let Some(payload) = payload {
            changed = true;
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
        changed |= !done.is_empty();
        for event in done {
            match event {
                Done::Request(reply) => {
                    self.booksource.busy = false;
                    match reply {
                        Ok(reply) => self.apply_booksource_reply(reply),
                        Err(err) => {
                            self.booksource.message_text = err.to_string();
                        }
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
                            Err(err) => {
                                self.booksource.message_text =
                                    if transfer.cancel.load(Ordering::Relaxed) {
                                        tr(Msg::BooksourceCancelled).into()
                                    } else {
                                        err
                                    };
                                self.booksource.transfer = None;
                            }
                        }
                    }
                }
            }
        }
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
