// SPDX-License-Identifier: AGPL-3.0-or-later
//! Unified App-level Download Manager: tracks downloads across all channels
//! (Cloud BookSource, Z-Library, Readest, Jianguoyun, Moyue Cloud) independent
//! of which screen is active, drives the global status bar, and powers
//! `Screen::Downloads`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aristotle_net::zlibrary::ZLibraryBook;
use aristotle_ui::screens::downloads::{self as ui, action as a, DownloadRow, DownloadsScreen, RowStatus};
use aristotle_ui::status::Loading;
use aristotle_ui::tree::Refresh;
use inkread_core::booksource::SearchBook;

use crate::{App, Direction, Error, Facts, Flow, LoadingSource, Screen, SoonBack, UiEvent};

const PROGRESS_PAINT_INTERVAL: Duration = Duration::from_millis(1200);
const MAX_HISTORY_TASKS: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DownloadChannel {
    BookSource,
    ZLibrary,
    Readest,
    Jianguoyun,
    Moyue,
}

impl DownloadChannel {
    pub(crate) fn label(self) -> &'static str {
        match self {
            DownloadChannel::BookSource => "云书源",
            DownloadChannel::ZLibrary => "Z-Library",
            DownloadChannel::Readest => "Readest",
            DownloadChannel::Jianguoyun => "坚果云",
            DownloadChannel::Moyue => "墨阅云",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DownloadStatus {
    Downloading,
    Admitting,
    Completed,
    Failed(String),
    Cancelled,
}

#[derive(Clone, Debug)]
pub(crate) enum DownloadProgress {
    None,
    Chapters { done: usize, total: usize },
    Bytes { received: u64, total: Option<u64> },
    Percent(u8),
}

impl DownloadProgress {
    fn fraction(&self) -> Option<f32> {
        match *self {
            DownloadProgress::None => None,
            DownloadProgress::Chapters { done, total } if total > 0 => {
                Some((done as f32 / total as f32).clamp(0.0, 1.0))
            }
            DownloadProgress::Chapters { .. } => None,
            DownloadProgress::Bytes {
                received,
                total: Some(total),
            } if total > 0 => Some((received as f32 / total as f32).clamp(0.0, 1.0)),
            DownloadProgress::Bytes { .. } => None,
            DownloadProgress::Percent(p) => Some((p.min(100) as f32) / 100.0),
        }
    }

    fn percent(&self) -> Option<u8> {
        self.fraction().map(|f| (f * 100.0).round().clamp(0.0, 100.0) as u8)
    }

    fn describe(&self) -> String {
        match *self {
            DownloadProgress::None => "正在下载...".into(),
            DownloadProgress::Chapters { done, total } if total > 0 => {
                format!("正在下载 · 第 {done}/{total} 章")
            }
            DownloadProgress::Chapters { done, .. } if done > 0 => {
                format!("正在下载 · 已下载 {done} 章")
            }
            DownloadProgress::Chapters { .. } => "正在准备章节...".into(),
            DownloadProgress::Bytes {
                received,
                total: Some(total),
            } if total > 0 => {
                let pct = ((received as f64 / total as f64) * 100.0).round() as u64;
                format!(
                    "正在下载 · {}% ({} / {})",
                    pct.min(100),
                    fmt_bytes(received),
                    fmt_bytes(total)
                )
            }
            DownloadProgress::Bytes { received, .. } if received > 0 => {
                format!("正在下载 · {}", fmt_bytes(received))
            }
            DownloadProgress::Bytes { .. } => "正在下载...".into(),
            DownloadProgress::Percent(p) => format!("正在下载 · {}%", p.min(100)),
        }
    }
}

fn fmt_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else {
        format!("{:.0} KB", (bytes as f64 / 1024.0).max(1.0))
    }
}

#[derive(Clone)]
pub(crate) enum RetryPayload {
    BookSource {
        book: SearchBook,
        chapter_range: Option<(usize, usize)>,
    },
    ZLibrary {
        book: ZLibraryBook,
    },
    Readest {
        hash: String,
    },
    Jianguoyun {
        rel: String,
    },
    Moyue {
        hash: String,
    },
}

pub(crate) struct DownloadTask {
    pub(crate) id: u64,
    pub(crate) channel: DownloadChannel,
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) status: DownloadStatus,
    pub(crate) progress: DownloadProgress,
    pub(crate) cancel: Option<Arc<AtomicBool>>,
    pub(crate) book_id: Option<String>,
    pub(crate) retry: Option<RetryPayload>,
}

#[derive(Default)]
pub(crate) struct DownloadManager {
    next_id: u64,
    tasks: Vec<DownloadTask>,
    page: usize,
    last_progress_paint: Option<Instant>,
}

impl DownloadManager {
    pub(crate) fn start(
        &mut self,
        channel: DownloadChannel,
        key: String,
        title: String,
        cancel: Option<Arc<AtomicBool>>,
        retry: Option<RetryPayload>,
    ) -> u64 {
        self.tasks
            .retain(|t| !(t.channel == channel && t.key == key && matches!(t.status, DownloadStatus::Failed(_) | DownloadStatus::Cancelled)));
        self.next_id = self.next_id.wrapping_add(1);
        let id = self.next_id;
        self.tasks.insert(
            0,
            DownloadTask {
                id,
                channel,
                key,
                title,
                status: DownloadStatus::Downloading,
                progress: DownloadProgress::None,
                cancel,
                book_id: None,
                retry,
            },
        );
        self.trim_history();
        id
    }

    pub(crate) fn update_progress(
        &mut self,
        channel: DownloadChannel,
        key: &str,
        progress: DownloadProgress,
    ) {
        if let Some(task) = self.tasks.iter_mut().find(|t| {
            t.channel == channel
                && t.key == key
                && matches!(t.status, DownloadStatus::Downloading)
        }) {
            task.progress = progress;
        }
    }

    pub(crate) fn set_admitting(&mut self, channel: DownloadChannel, key: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| {
            t.channel == channel
                && t.key == key
                && matches!(t.status, DownloadStatus::Downloading | DownloadStatus::Admitting)
        }) {
            task.status = DownloadStatus::Admitting;
            task.cancel = None;
        }
    }

    pub(crate) fn mark_completed(
        &mut self,
        channel: DownloadChannel,
        key: &str,
        book_id: Option<String>,
    ) {
        if let Some(task) = self.tasks.iter_mut().find(|t| {
            t.channel == channel
                && t.key == key
                && matches!(
                    t.status,
                    DownloadStatus::Downloading | DownloadStatus::Admitting
                )
        }) {
            task.status = DownloadStatus::Completed;
            task.cancel = None;
            if book_id.is_some() {
                task.book_id = book_id;
            }
        }
    }

    pub(crate) fn mark_failed(&mut self, channel: DownloadChannel, key: &str, error: String) {
        if let Some(task) = self.tasks.iter_mut().find(|t| {
            t.channel == channel
                && t.key == key
                && matches!(
                    t.status,
                    DownloadStatus::Downloading | DownloadStatus::Admitting
                )
        }) {
            task.status = DownloadStatus::Failed(error);
            task.cancel = None;
        }
    }

    pub(crate) fn mark_cancelled(&mut self, channel: DownloadChannel, key: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| {
            t.channel == channel
                && t.key == key
                && matches!(
                    t.status,
                    DownloadStatus::Downloading | DownloadStatus::Admitting
                )
        }) {
            task.status = DownloadStatus::Cancelled;
            task.cancel = None;
        }
    }

    pub(crate) fn finish_admitting_for(
        &mut self,
        channel: DownloadChannel,
        resolve_book_id: impl Fn(&str) -> Option<String>,
    ) -> bool {
        let mut changed = false;
        for task in &mut self.tasks {
            if task.channel == channel && matches!(task.status, DownloadStatus::Admitting) {
                task.book_id = resolve_book_id(&task.key);
                task.status = DownloadStatus::Completed;
                task.cancel = None;
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn clear_finished(&mut self) {
        self.tasks.retain(|t| {
            matches!(
                t.status,
                DownloadStatus::Downloading | DownloadStatus::Admitting
            )
        });
        self.page = 0;
    }

    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        let mut active = 0;
        let mut completed = 0;
        let mut failed = 0;
        for t in &self.tasks {
            match t.status {
                DownloadStatus::Downloading | DownloadStatus::Admitting => active += 1,
                DownloadStatus::Completed => completed += 1,
                DownloadStatus::Failed(_) | DownloadStatus::Cancelled => failed += 1,
            }
        }
        (active, completed, failed)
    }

    pub(crate) fn active_loading(&self) -> Option<Loading> {
        let active: Vec<&DownloadTask> = self
            .tasks
            .iter()
            .filter(|t| {
                matches!(
                    t.status,
                    DownloadStatus::Downloading | DownloadStatus::Admitting
                )
            })
            .collect();
        let first = active.first()?;
        let short_title: String = first.title.chars().take(10).collect();
        let suffix = if active.len() > 1 {
            format!(" 等{}本", active.len())
        } else {
            String::new()
        };
        match first.status {
            DownloadStatus::Admitting => {
                Some(Loading::without_percent(format!("入库中《{short_title}》{suffix}")))
            }
            DownloadStatus::Downloading => match first.progress {
                DownloadProgress::Chapters { done, total } if total > 0 => {
                    let pct = ((done * 100) / total).min(100) as u8;
                    Some(Loading::with_percent(
                        format!("下载《{short_title}》 {done}/{total}{suffix}"),
                        pct,
                    ))
                }
                _ => match first.progress.percent() {
                    Some(pct) => Some(Loading::with_percent(
                        format!("下载《{short_title}》{suffix}"),
                        pct,
                    )),
                    None => Some(Loading::without_percent(format!(
                        "下载中《{short_title}》{suffix}"
                    ))),
                },
            },
            _ => None,
        }
    }

    pub(crate) fn should_paint_progress(&mut self) -> bool {
        let now = Instant::now();
        let due = self
            .last_progress_paint
            .is_none_or(|prev| now.duration_since(prev) >= PROGRESS_PAINT_INTERVAL);
        if due {
            self.last_progress_paint = Some(now);
        }
        due
    }

    fn trim_history(&mut self) {
        let mut finished = 0usize;
        self.tasks.retain(|t| {
            if matches!(
                t.status,
                DownloadStatus::Downloading | DownloadStatus::Admitting
            ) {
                true
            } else {
                finished += 1;
                finished <= MAX_HISTORY_TASKS
            }
        });
    }
}

impl App {
    pub(crate) fn sync_download_status_bar(&mut self, progress_only: bool) -> Result<(), Error> {
        let loading = self.downloads.active_loading();
        self.set_loading(LoadingSource::Network, loading);
        if self.asleep.is_some() || self.ui.quick_panel_state().is_some() {
            return Ok(());
        }
        if matches!(self.screen, Screen::Downloads { .. }) {
            if !progress_only {
                self.repaint_downloads(Refresh::Auto)?;
            } else if self.downloads.should_paint_progress() {
                self.repaint_downloads(Refresh::Transient)?;
            }
        }
        Ok(())
    }

    pub(crate) fn show_downloads(
        &mut self,
        refresh: Refresh,
        back: SoonBack,
    ) -> Result<(), Error> {
        let size = self.ui.bounds().size();
        let per_page = ui::rows_per_page(size, &self.styles);
        let pages = self.downloads.tasks.len().div_ceil(per_page).max(1);
        self.downloads.page = self.downloads.page.min(pages - 1);

        let (active_count, completed_count, failed_count) = self.downloads.counts();
        let rows: Vec<DownloadRow> = self
            .downloads
            .tasks
            .iter()
            .skip(self.downloads.page * per_page)
            .take(per_page)
            .map(|t| {
                let (status, status_text, progress) = match &t.status {
                    DownloadStatus::Downloading => (
                        RowStatus::Downloading,
                        t.progress.describe(),
                        t.progress.fraction(),
                    ),
                    DownloadStatus::Admitting => {
                        (RowStatus::Admitting, "正在入库...".into(), Some(1.0))
                    }
                    DownloadStatus::Completed => (
                        RowStatus::Completed {
                            can_open: t
                                .book_id
                                .as_deref()
                                .is_some_and(|id| self.lib.book(id).is_some()),
                        },
                        "已完成".into(),
                        None,
                    ),
                    DownloadStatus::Failed(err) => {
                        (RowStatus::Failed, format!("失败：{err}"), None)
                    }
                    DownloadStatus::Cancelled => (RowStatus::Cancelled, "已取消".into(), None),
                };
                DownloadRow {
                    title: t.title.clone(),
                    channel_label: t.channel.label().into(),
                    status_text,
                    status,
                    progress,
                }
            })
            .collect();

        let facts = Facts::status(&self.battery);
        let model = DownloadsScreen {
            status: facts.status_line(),
            rows: &rows,
            active_count,
            completed_count,
            failed_count,
            has_finished: completed_count + failed_count > 0,
            page: self.downloads.page,
            pages,
        };
        let (tree, view) = ui::build(&self.styles, size, &model);
        self.ui.set_tree_with(tree, refresh);
        self.ui.layout();
        self.screen = Screen::Downloads { back, view };
        self.render_ui()
    }

    pub(crate) fn repaint_downloads(&mut self, refresh: Refresh) -> Result<(), Error> {
        if let Screen::Downloads { back, .. } = self.screen {
            self.show_downloads(refresh, back)?;
        }
        Ok(())
    }

    fn leave_downloads(&mut self) -> Result<(), Error> {
        let Screen::Downloads { back, .. } = self.screen else {
            return Ok(());
        };
        match back {
            SoonBack::Mine => self.show_mine(Refresh::Full),
            SoonBack::Library { page } => self.show_library_at(Refresh::Full, page),
            _ => self.show_library(Refresh::Full),
        }
    }

    pub(crate) fn on_downloads_event(&mut self, ev: UiEvent) -> Result<Flow, Error> {
        let id = match ev {
            UiEvent::Action { id, .. } => id,
            UiEvent::Swipe(Direction::Left | Direction::Up) => {
                let per_page = ui::rows_per_page(self.ui.bounds().size(), &self.styles);
                let pages = self.downloads.tasks.len().div_ceil(per_page).max(1);
                if self.downloads.page + 1 < pages {
                    self.downloads.page += 1;
                    self.repaint_downloads(Refresh::Clean)?;
                }
                return Ok(Flow::Continue);
            }
            UiEvent::Swipe(Direction::Right | Direction::Down) => {
                if self.downloads.page > 0 {
                    self.downloads.page -= 1;
                    self.repaint_downloads(Refresh::Clean)?;
                }
                return Ok(Flow::Continue);
            }
            _ => return Ok(Flow::Continue),
        };

        match id {
            a::BACK => {
                self.leave_downloads()?;
                return Ok(Flow::Continue);
            }
            a::CLEAR_FINISHED => {
                self.downloads.clear_finished();
                self.repaint_downloads(Refresh::Auto)?;
                return Ok(Flow::Continue);
            }
            a::PREV => {
                if self.downloads.page > 0 {
                    self.downloads.page -= 1;
                    self.repaint_downloads(Refresh::Clean)?;
                }
                return Ok(Flow::Continue);
            }
            a::NEXT => {
                let per_page = ui::rows_per_page(self.ui.bounds().size(), &self.styles);
                let pages = self.downloads.tasks.len().div_ceil(per_page).max(1);
                if self.downloads.page + 1 < pages {
                    self.downloads.page += 1;
                    self.repaint_downloads(Refresh::Clean)?;
                }
                return Ok(Flow::Continue);
            }
            _ => {}
        }

        let per_page = ui::rows_per_page(self.ui.bounds().size(), &self.styles);
        if let Some(slot) = a::slot(id, a::CANCEL_BASE).filter(|s| *s < per_page) {
            let idx = self.downloads.page * per_page + slot;
            if let Some(task) = self.downloads.tasks.get(idx) {
                if let Some(cancel) = &task.cancel {
                    cancel.store(true, Ordering::SeqCst);
                }
            }
            self.repaint_downloads(Refresh::Auto)?;
            return Ok(Flow::Continue);
        }
        if let Some(slot) = a::slot(id, a::OPEN_BASE).filter(|s| *s < per_page) {
            let idx = self.downloads.page * per_page + slot;
            if let Some(book_id) = self
                .downloads
                .tasks
                .get(idx)
                .and_then(|t| t.book_id.clone())
            {
                if self.lib.book(&book_id).is_some() {
                    self.open_book(&book_id, None)?;
                }
            }
            return Ok(Flow::Continue);
        }
        if let Some(slot) = a::slot(id, a::RETRY_BASE).filter(|s| *s < per_page) {
            let idx = self.downloads.page * per_page + slot;
            if let Some(payload) = self.downloads.tasks.get(idx).and_then(|t| t.retry.clone()) {
                self.retry_download_payload(payload)?;
                self.repaint_downloads(Refresh::Auto)?;
            }
            return Ok(Flow::Continue);
        }
        Ok(Flow::Continue)
    }

    fn retry_download_payload(&mut self, payload: RetryPayload) -> Result<(), Error> {
        match payload {
            RetryPayload::BookSource {
                book,
                chapter_range,
            } => {
                self.start_booksource_download(book, chapter_range, None);
            }
            RetryPayload::ZLibrary { book } => {
                self.start_zlibrary_download(book);
            }
            RetryPayload::Readest { hash } => {
                self.start_cloud_download(hash, None)?;
            }
            RetryPayload::Jianguoyun { rel } => {
                self.start_jianguoyun_download(&rel)?;
            }
            RetryPayload::Moyue { hash } => {
                self.retry_moyue_download(hash)?;
            }
        }
        Ok(())
    }
}
