// SPDX-License-Identifier: AGPL-3.0-or-later
//! The primary cloud account and source-independent local uploads.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aristotle_i18n::{tr, Msg};
use aristotle_library::index::{BookRecord, Progress};
use aristotle_library::Format;
use aristotle_net::cloud::{download_book, DownloadError};
use aristotle_net::moyue::{self, Failure, MoyueClient};
use aristotle_net::store::{Accounts, ReadestSettings};
use aristotle_net::ReadestTransport;
use aristotle_render::book::Position;
use aristotle_render::plato_core::anyhow::Error;
use aristotle_ui::screens::cloud::{action as shelf_action, CloudFilter};
use aristotle_ui::screens::moyue::text;
use aristotle_ui::tree::{NodeId, Refresh};
use aristotle_ui::ui::UiEvent;
use inkread_core::sync::{DbBook, DbBookConfig, Session, SessionStore, SyncClient};
use serde::{Deserialize, Serialize};

use crate::cloud::{self, CloudListResult, CloudRequest, CloudState};
use crate::net::{Done as NetDone, Net};
use crate::{App, Flow, Screen};

const RECEIPTS_FILE: &str = "moyue-sync-receipts.json";
const BOOK_PATHS_FILE: &str = "moyue-book-paths.json";
const AUTO_INTERVAL: Duration = Duration::from_secs(30);
const PAIR_POLL_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Default)]
pub(crate) struct State {
    pub shelf: CloudState,
    pub quota: Option<moyue::Quota>,
    quota_loading: bool,
    pub pairing: Option<moyue::Pairing>,
    pub pair_loading: bool,
    pub pair_message: Option<String>,
    pair_attempt: u64,
    next_pair_poll: Option<Instant>,
    book_paths: moyue::BookPathMap,
    book_paths_loaded: bool,
    login_attempt: u64,
    // A single writer handles all uploads. Pushes requested during automatic
    // sync are queued instead of racing with older snapshots of a book.
    pub writing: Option<bool>,
    upload_cancel: Arc<AtomicBool>,
    pending: HashMap<String, bool>,
    sent: HashMap<String, Sent>,
    sent_loaded: bool,
    next_auto: Option<Instant>,
    pulling: bool,
    /// A cloud-only book the reader opened from the shelf: the download
    /// finishes, the scan admits the file, and then the book opens.
    pending_open: Option<(String, Option<NodeId>)>,
    /// When the merged shelf last asked the cloud for its book list, so a
    /// failing network is not asked again on every redraw.
    last_list_attempt: Option<Instant>,
    pub library_message: Option<String>,
    #[cfg(test)]
    pub(crate) test_config: Option<inkread_core::sync::SyncConfig>,
}

#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Sent {
    file: bool,
    progress: Option<Progress>,
}

#[derive(Deserialize, Serialize)]
struct Receipts {
    email: String,
    api: String,
    books: HashMap<String, Sent>,
}

struct Upload {
    book: DbBook,
    // The tuple is present even when the file has disappeared from disk.
    file: Option<Option<PathBuf>>,
    progress: Option<Progress>,
    config: Option<DbBookConfig>,
}

/// Convert a 1-based cloud progress pair `(cur, total)` into a 0-based book
/// fraction `[0.0, 1.0]` without the +1 off-by-one shift.
pub(crate) fn progress_pair_to_fraction(cur: u32, total: u32) -> f32 {
    if total <= 1 || cur <= 1 {
        0.0
    } else if cur >= total {
        1.0
    } else {
        (cur.saturating_sub(1) as f32 / total as f32).clamp(0.0, 1.0)
    }
}

fn is_moyue_anchor(xpointer: &str) -> bool {
    xpointer
        .trim()
        .strip_prefix("moyue:")
        .map(str::trim)
        .is_some_and(|body| body.starts_with('/') && body.len() > 1)
}

fn moyue_anchor_for(book: &aristotle_render::book::Book, location: usize) -> Option<String> {
    match book.reflow_position_at(location) {
        Position::XPointer { xpointer } if is_moyue_anchor(&xpointer) => Some(xpointer),
        _ => None,
    }
}

impl Upload {
    fn new(rec: &BookRecord, file: Option<Option<PathBuf>>, moyue_anchor: Option<&str>) -> Self {
        let progress = rec.progress.as_ref().filter(|p| p.fraction.is_finite());
        let config = progress.map(|p| {
            let pages = (
                ((p.fraction.clamp(0.0, 1.0) * 9_999.0).round() as u32 + 1).min(10_000),
                10_000,
            );
            let mut cfg = crate::readest::progress_to_db_book_config(&rec.id, p, Some(pages));
            if cfg.xpointer.is_none() {
                if let Some(anchor) = moyue_anchor.filter(|xp| is_moyue_anchor(xp)) {
                    cfg.xpointer = Some(anchor.to_string());
                }
            }
            // Legacy crengine TXT XPointers are relative to a local generated EPUB,
            // whereas `moyue:/...` anchors are deterministic across devices.
            if rec.format == Format::Txt && !cfg.xpointer.as_deref().is_some_and(is_moyue_anchor) {
                cfg.xpointer = None;
            }
            cfg
        });
        let book = DbBook {
            book_hash: rec.id.clone(),
            title: rec.meta.title.clone(),
            author: rec
                .meta
                .authors
                .iter()
                .map(|a| a.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            format: rec.format.label().into(),
            progress: config.as_ref().and_then(|cfg| cfg.to_model().progress),
            created_at: Some(inkread_core::sync::time::format_iso8601(rec.added * 1000)),
            // A new book row starts with the local fraction. Existing rows
            // use the independently timestamped config for progress updates.
            updated_at: Some(inkread_core::sync::time::format_iso8601(rec.added * 1000)),
            ..DbBook::default()
        };
        Self {
            book,
            file,
            progress: progress.cloned(),
            config,
        }
    }

    fn send(self, client: &MoyueClient) -> (String, Result<Sent, Failure>) {
        let hash = self.book.book_hash.clone();
        let result = (|| {
            let path = self
                .file
                .as_ref()
                .map(|path| path.as_deref().ok_or(Failure::File))
                .transpose()?;
            client.push(self.book, path, self.config)?;
            Ok(Sent {
                file: path.is_some(),
                progress: self.progress,
            })
        })();
        (hash, result)
    }
}

pub(crate) enum Done {
    Login {
        attempt: u64,
        email: String,
        result: Result<Session, Failure>,
    },
    PairStarted {
        attempt: u64,
        result: Result<moyue::Pairing, Failure>,
    },
    PairPolled {
        attempt: u64,
        result: Result<Option<moyue::PairedAccount>, Failure>,
    },
    QuotaFetched {
        epoch: u64,
        result: Result<moyue::Quota, Failure>,
    },
    Listed {
        epoch: u64,
        result: CloudListResult,
    },
    Downloaded {
        epoch: u64,
        hash: String,
        result: Result<PathBuf, DownloadError>,
    },
    Uploaded {
        epoch: u64,
        manual: bool,
        results: Vec<(String, Result<Sent, Failure>)>,
    },
    Pulled {
        epoch: u64,
        hash: String,
        manual: bool,
        result: Box<Result<Option<DbBookConfig>, Failure>>,
    },
    /// The account is gone; the server was told, or could not be reached.
    SignedOut,
}

fn failure_text(failure: Failure) -> &'static str {
    match failure {
        Failure::NotSignedIn => text("请先登录墨阅云", "Sign in to Moyue Cloud first"),
        Failure::Auth => text("请重新登录墨阅云", "Sign in to Moyue Cloud again"),
        Failure::AlreadyRegistered => text(
            "该邮箱已注册，请直接登录",
            "Email is already registered, sign in instead",
        ),
        Failure::InvalidCredentials => text(
            "邮箱格式或密码长度无效（密码至少 6 位）",
            "Invalid email or password (at least 6 characters)",
        ),
        Failure::PairExpired => text(
            "配对码已过期，请重新获取",
            "Pairing code expired, request a new one",
        ),
        Failure::Quota => tr(Msg::CloudErrQuota),
        Failure::File => text(
            "本地书籍文件已丢失或发生变化",
            "The local book is missing or has changed",
        ),
        Failure::Network => text("墨阅云请求失败", "Moyue Cloud request failed"),
    }
}

impl State {
    /// The books waiting for their upload: the queue, plus every local book
    /// of a reader that syncs everything to the cloud automatically.
    pub(crate) fn pending_hashes(
        &self,
        auto_sync: bool,
        local: &[String],
    ) -> std::collections::HashSet<String> {
        let mut out: std::collections::HashSet<String> = self.pending.keys().cloned().collect();
        if auto_sync {
            out.extend(local.iter().cloned());
        }
        out
    }

    pub(crate) fn config(&self) -> inkread_core::sync::SyncConfig {
        #[cfg(test)]
        if let Some(config) = &self.test_config {
            return config.clone();
        }
        moyue::config()
    }

    pub(crate) fn origin_label(&self) -> String {
        let origin = self.config().supabase_url;
        aristotle_net::Url::parse(&origin)
            .ok()
            .map(|url| url.host().to_string())
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| "me.chen-cn.top".to_string())
    }
}

impl App {
    pub(crate) fn open_moyue_cloud(&mut self) -> Result<(), Error> {
        self.cancel_cloud_on_leave();
        self.section = aristotle_ui::nav::Tab::Library;
        self.load_moyue_book_paths();
        self.refresh_moyue_cloud();
        self.refresh_moyue_quota();
        self.render_moyue_cloud(Refresh::Clean, 0)
    }

    pub(crate) fn render_moyue_cloud(
        &mut self,
        refresh: Refresh,
        page: usize,
    ) -> Result<(), Error> {
        self.with_library_channels(|app| app.render_cloud_shelf(refresh, page, true))
    }

    fn refresh_moyue_quota(&mut self) {
        if self.net.accounts.moyue_cloud.is_none() || self.moyue.quota_loading {
            return;
        }
        self.moyue.quota_loading = true;
        self.net.reconcile_entries(Accounts::moyue_allow_entries());
        let config = self.moyue.config();
        let session = self.net.moyue_session.clone();
        let epoch = session.epoch();
        let policy = Net::policy();
        self.net.spawn("moyue-quota", move |_| {
            let client = MoyueClient::new(config, policy, session);
            NetDone::Moyue(Done::QuotaFetched {
                epoch,
                result: client.quota(),
            })
        });
    }

    fn is_moyue_pair_screen(&self) -> bool {
        matches!(self.screen, Screen::MoyueCloud(_))
            || matches!(&self.screen, Screen::ReadestLogin(s) if s.moyue && s.pair_mode)
    }

    fn sync_and_redraw_moyue_pairing(&mut self, refresh: Refresh) -> Result<(), Error> {
        if let Screen::ReadestLogin(state) = &mut self.screen {
            if state.moyue {
                state.pair_code = self.moyue.pairing.as_ref().map(|p| p.pair_code.clone());
                state.pair_loading = self.moyue.pair_loading;
                state.pair_message = self.moyue.pair_message.clone();
                return self.redraw_account_login(refresh);
            }
        }
        if matches!(self.screen, Screen::MoyueCloud(_)) {
            return self.render_moyue_cloud(refresh, self.list_page());
        }
        Ok(())
    }

    pub(crate) fn start_moyue_pairing(&mut self) -> Result<(), Error> {
        self.moyue.pair_attempt = self.moyue.pair_attempt.wrapping_add(1);
        let attempt = self.moyue.pair_attempt;
        self.moyue.pairing = None;
        self.moyue.pair_loading = true;
        self.moyue.pair_message = None;
        self.moyue.next_pair_poll = None;
        self.net.reconcile_entries(Accounts::moyue_allow_entries());
        let config = self.moyue.config();
        let policy = Net::policy();
        self.net.spawn("moyue-pair-start", move |_| {
            let client = MoyueClient::new(config, policy, SessionStore::default());
            NetDone::Moyue(Done::PairStarted {
                attempt,
                result: client.start_pairing(),
            })
        });
        self.sync_and_redraw_moyue_pairing(Refresh::Auto)
    }

    pub(crate) fn poll_moyue_pairing(&mut self) -> Result<(), Error> {
        let Some(pairing) = self.moyue.pairing.clone() else {
            return Ok(());
        };
        if self.moyue.pair_loading {
            return Ok(());
        }
        self.moyue.pair_loading = true;
        self.moyue.next_pair_poll = Some(Instant::now() + PAIR_POLL_INTERVAL);
        let attempt = self.moyue.pair_attempt;
        let config = self.moyue.config();
        let policy = Net::policy();
        self.net.spawn("moyue-pair-poll", move |_| {
            let client = MoyueClient::new(config, policy, SessionStore::default());
            NetDone::Moyue(Done::PairPolled {
                attempt,
                result: client.poll_pairing(&pairing),
            })
        });
        Ok(())
    }

    pub(crate) fn cancel_moyue_pairing(&mut self) -> Result<(), Error> {
        self.moyue.pair_attempt = self.moyue.pair_attempt.wrapping_add(1);
        self.moyue.pairing = None;
        self.moyue.pair_loading = false;
        self.moyue.pair_message = None;
        self.moyue.next_pair_poll = None;
        self.sync_and_redraw_moyue_pairing(Refresh::Auto)
    }

    fn moyue_sync_progress_now(&mut self) -> Result<(), Error> {
        if self.net.accounts.moyue_cloud.is_none() {
            return self.show_moyue_login(Refresh::Full);
        }
        for rec in self.lib.books() {
            if rec.progress.is_some() {
                self.moyue.pending.entry(rec.id.clone()).or_insert(false);
            }
        }
        self.kick_moyue_uploads(false);
        self.refresh_moyue_cloud();
        self.refresh_moyue_quota();
        self.render_moyue_cloud(Refresh::Auto, self.list_page())
    }

    fn load_moyue_book_paths(&mut self) {
        if self.moyue.book_paths_loaded {
            return;
        }
        self.moyue.book_paths_loaded = true;
        let path = self.lib.data_dir().join(BOOK_PATHS_FILE);
        self.moyue.book_paths = moyue::BookPathMap::load(&path);
    }

    fn record_moyue_book_path(&mut self, hash: &str, path: &std::path::Path) {
        self.load_moyue_book_paths();
        self.moyue.book_paths.record(hash, path);
        let store = self.lib.data_dir().join(BOOK_PATHS_FILE);
        let _ = self.moyue.book_paths.save(&store);
    }

    /// Every book hash known to be on the cloud: uploaded files, recorded
    /// download paths, and cloud-shelf entries of the currently signed-in account.
    pub(crate) fn moyue_synced_hashes(&mut self) -> std::collections::HashSet<String> {
        if self.net.accounts.moyue_cloud.is_none() {
            return std::collections::HashSet::new();
        }
        self.load_moyue_book_paths();
        self.load_moyue_receipts();
        let mut out = std::collections::HashSet::new();
        out.extend(self.moyue.sent.keys().cloned());
        out.extend(self.moyue.book_paths.hashes().map(str::to_string));
        out.extend(
            self.moyue
                .shelf
                .books
                .iter()
                .map(|book| book.book_hash.clone()),
        );
        out
    }

    fn is_moyue_synced_book(&mut self, book_id: &str) -> bool {
        if self.net.accounts.moyue_cloud.is_none() {
            return false;
        }
        self.load_moyue_book_paths();
        if self.moyue.book_paths.path_of(book_id).is_some() {
            return true;
        }
        self.moyue
            .shelf
            .books
            .iter()
            .any(|book| book.book_hash == book_id)
    }

    pub(crate) fn moyue_auto_pull_on_open(&mut self, book_id: &str) {
        if self.net.accounts.moyue_cloud.is_none() || self.moyue.pulling {
            return;
        }
        if !self.prefs.auto_sync_any_source_progress_to_moyue_cloud
            && !self.is_moyue_synced_book(book_id)
        {
            return;
        }
        self.net.reconcile_entries(Accounts::moyue_allow_entries());
        let session = self.net.moyue_session.clone();
        let policy = Net::policy();
        let config = self.moyue.config();
        let epoch = session.epoch();
        let hash = book_id.to_string();
        self.moyue.pulling = true;
        self.net.spawn("moyue-auto-pull", move |_| {
            let client = MoyueClient::new(config, policy, session);
            let result = Box::new(client.pull(&hash));
            NetDone::Moyue(Done::Pulled {
                epoch,
                hash,
                manual: false,
                result,
            })
        });
    }

    pub(crate) fn moyue_on_page_turn(&mut self, book_id: &str) {
        if self.net.accounts.moyue_cloud.is_none() {
            return;
        }
        if !self.prefs.auto_sync_any_source_progress_to_moyue_cloud
            && !self.is_moyue_synced_book(book_id)
        {
            return;
        }
        self.moyue
            .pending
            .entry(book_id.to_string())
            .or_insert(false);
        self.moyue.next_auto = Some(Instant::now() + AUTO_INTERVAL);
    }

    pub(crate) fn moyue_auto_push_on_leave(&mut self, book_id: &str) {
        if self.net.accounts.moyue_cloud.is_none() {
            return;
        }
        if !self.prefs.auto_sync_any_source_progress_to_moyue_cloud
            && !self.is_moyue_synced_book(book_id)
        {
            return;
        }
        self.moyue
            .pending
            .entry(book_id.to_string())
            .or_insert(false);
        self.kick_moyue_uploads(false);
    }

    fn refresh_moyue_cloud(&mut self) {
        if self.net.accounts.moyue_cloud.is_none() || self.moyue.shelf.loading {
            return;
        }
        self.moyue.shelf.loading = true;
        self.moyue.shelf.message = None;
        self.net.reconcile_allow_entries();
        let request = CloudRequest {
            local_hashes: self.lib.books().iter().map(|b| b.id.clone()).collect(),
            config: self.moyue.config(),
            session: self.net.moyue_session.clone(),
            policy: Net::policy(),
        };
        self.net.spawn("moyue-list", move |_| {
            let (result, epoch) = cloud::fetch_list(request);
            NetDone::Moyue(Done::Listed { epoch, result })
        });
    }

    /// Refresh the cloud list behind the merged shelf, at most once a
    /// minute, so a signed-in reader's shelf carries the books the cloud
    /// knows without a second screen to visit.
    pub(crate) fn refresh_moyue_cloud_if_stale(&mut self) {
        const FRESH: Duration = Duration::from_secs(60);
        if self.net.accounts.moyue_cloud.is_none() || self.moyue.shelf.loading {
            return;
        }
        let now = cloud::now_secs();
        if self
            .moyue
            .shelf
            .last_sync
            .is_some_and(|at| now.saturating_sub(at) < FRESH.as_secs() as i64)
        {
            return;
        }
        if self
            .moyue
            .last_list_attempt
            .is_some_and(|at| at.elapsed() < FRESH)
        {
            return;
        }
        self.moyue.last_list_attempt = Some(Instant::now());
        self.refresh_moyue_cloud();
    }

    /// The hashes of the books waiting for their upload, for the cover badge.
    pub(crate) fn moyue_pending_hashes(&self) -> std::collections::HashSet<String> {
        let local: Vec<String> = self.lib.books().iter().map(|b| b.id.clone()).collect();
        self.moyue.pending_hashes(
            self.net.accounts.moyue_cloud.is_some() && self.prefs.auto_sync_to_moyue_cloud,
            &local,
        )
    }

    /// Open a card of the merged shelf: a local book opens at once, a
    /// cloud-only one downloads its file first and then opens.
    pub(crate) fn open_moyue_book_or_download(
        &mut self,
        hash: String,
        node: Option<NodeId>,
        card: NodeId,
    ) -> Result<(), Error> {
        if self.lib.book(&hash).is_some() {
            return self.open_book(&hash, node);
        }
        if self.net.accounts.moyue_cloud.is_none() {
            return self.show_moyue_login(Refresh::Full);
        }
        if self.moyue.shelf.downloading.is_some() {
            self.moyue.library_message = Some(
                text(
                    "另一本云端书正在下载，请稍候",
                    "Another cloud book is downloading, please wait",
                )
                .into(),
            );
            return self.show_library_at(Refresh::Auto, self.list_page());
        }
        self.moyue.pending_open = Some((hash.clone(), node));
        self.start_moyue_download(hash, card)
    }

    /// A scan finished: seed any cloud progress, clear the transient banner,
    /// and open the cloud book that was waiting for its file.
    pub(crate) fn moyue_open_pending(&mut self) -> Result<(), Error> {
        let Some((hash, node)) = self.moyue.pending_open.take() else {
            return Ok(());
        };
        if !matches!(self.screen, Screen::Library { .. }) {
            return Ok(());
        }
        if self.lib.book(&hash).is_none() {
            self.moyue.library_message = Some(
                text(
                    "下载完成，但未能加入书库",
                    "Downloaded, but the shelf could not add the book",
                )
                .into(),
            );
            return self.show_library_at(Refresh::Auto, self.list_page());
        }
        if let Some(cloud_book) = self
            .moyue
            .shelf
            .books
            .iter()
            .find(|b| b.book_hash == hash)
            .cloned()
        {
            if let Some((cur, total)) = cloud_book.progress.filter(|&(_, t)| t > 0) {
                if self
                    .lib
                    .book(&hash)
                    .is_some_and(|rec| rec.progress.is_none())
                {
                    let fraction = progress_pair_to_fraction(cur, total);
                    let progress = Progress {
                        // The cloud only reports a fraction; a page locator is
                        // the placeholder the engine cannot place, so the next
                        // open falls back to the fraction.
                        locator: aristotle_library::Locator::Page { index: 0 },
                        fraction,
                        page: Some(format!("{cur}/{total}")),
                        updated: aristotle_library::library::now(),
                        source: Some("moyue-cloud".into()),
                    };
                    self.lib.set_progress(&hash, progress);
                    self.saver.save(&self.lib);
                }
            }
        }
        self.moyue.library_message = None;
        self.open_book(&hash, node)
    }

    pub(crate) fn show_moyue_login(&mut self, refresh: Refresh) -> Result<(), Error> {
        self.moyue.login_attempt = self.moyue.login_attempt.wrapping_add(1);
        self.net.reconcile_entries(Accounts::moyue_allow_entries());
        self.render_account_login(refresh, true)
    }

    pub(crate) fn cancel_moyue_login(&mut self) -> Result<(), Error> {
        // Leaving the account screen returns to the one shelf, where the
        // cloud books live beside the local ones; the cloud management page
        // is still reachable from "Mine".
        self.moyue.pending.clear();
        self.show_library(Refresh::Clean)
    }

    pub(crate) fn login_moyue(&mut self, email: String, password: String) {
        let attempt = self.moyue.login_attempt;
        let register = matches!(
            &self.screen,
            Screen::ReadestLogin(state) if state.moyue && state.register_mode
        );
        let policy = Net::policy();
        let config = self.moyue.config();
        self.net.spawn("moyue-login", move |_| {
            let client = MoyueClient::new(config, policy, SessionStore::default());
            let result = if register {
                client.register(&email, &password)
            } else {
                client.login(&email, &password)
            };
            NetDone::Moyue(Done::Login {
                attempt,
                email,
                result,
            })
        });
    }

    /// The sign-out button: forget the account and redraw the screen the
    /// reader is on, so signing in again is one tap away and zero residual
    /// cloud books remain visible.
    pub(crate) fn sign_out_moyue(&mut self) -> Result<(), Error> {
        self.clear_moyue_account();
        if matches!(self.screen, Screen::Mine) {
            return self.show_mine(Refresh::Full);
        }
        if matches!(self.screen, Screen::Library { .. }) {
            return self.show_library(Refresh::Full);
        }
        self.render_moyue_cloud(Refresh::Full, 0)
    }

    /// Forget the Moyue Cloud account completely: the server-side session,
    /// the saved email and tokens, the receipts and downloaded-path caches on
    /// disk, and all cloud book list / sync / error state kept in memory.
    fn clear_moyue_account(&mut self) {
        let before = self.net.accounts.allow_entries();
        // Stop the workers first, so nothing writes once the account goes.
        self.moyue.upload_cancel.store(true, Ordering::Relaxed);
        if let Some(cancel) = &self.moyue.shelf.cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        // Revoking the refresh token on the server needs the old session, so
        // it is copied out before the account forgets it: the worker gets its
        // own store, or the sign-out below would clear the token under it.
        let previous = self.net.moyue_session.current();
        if let Some(session) = previous {
            let config = self.moyue.config();
            let policy = Net::policy();
            self.net.spawn("moyue-logout", move |_| {
                let store = SessionStore::with_session(Some(session));
                let client = MoyueClient::new(config, policy, store);
                let _ = client.logout();
                NetDone::Moyue(Done::SignedOut)
            });
        }
        // The account and the shared session go; the store is replaced so a
        // result of the account before carries another epoch and is dropped.
        self.net.accounts.sign_out_moyue(&self.net.moyue_session);
        self.net.moyue_session = SessionStore::default();
        let attempt = self.moyue.login_attempt;
        let pair_attempt = self.moyue.pair_attempt.wrapping_add(1);
        self.moyue = State {
            login_attempt: attempt,
            pair_attempt,
            ..State::default()
        };
        // Clear any Moyue-originated reader sync hints and reset the shelf lens
        // so the unified library immediately reflects local-only books.
        self.readest.manual_message = None;
        self.readest.offer = None;
        self.nav.lens = aristotle_ui::screens::library::LibraryLens::All;
        self.net.save();
        let _ = std::fs::remove_file(self.net.paths.state.join(RECEIPTS_FILE));
        let _ = std::fs::remove_file(self.lib.data_dir().join(BOOK_PATHS_FILE));
        self.net.update_allowlist(&before);
    }

    pub(crate) fn moyue_push_local(&mut self, book: Option<String>) -> Result<(), Error> {
        // A signed-out reader uploads nothing: the tap asks for the account
        // first, and the shelf's upload is still there when it comes back.
        if self.net.accounts.moyue_cloud.is_none() {
            return self.show_moyue_login(Refresh::Full);
        }
        if let Some(hash) = book {
            self.moyue.pending.insert(hash, true);
        } else {
            self.moyue
                .pending
                .extend(self.lib.books().iter().map(|b| (b.id.clone(), true)));
        }
        self.kick_moyue_uploads(false);
        self.redraw_moyue_upload_status()
    }

    pub(crate) fn poll_moyue_auto(&mut self) {
        let now = Instant::now();
        if self.moyue.pairing.is_some()
            && !self.moyue.pair_loading
            && self.is_moyue_pair_screen()
            && self.moyue.next_pair_poll.is_none_or(|at| now >= at)
        {
            let _ = self.poll_moyue_pairing();
        }
        if self.moyue.next_auto.is_none_or(|at| now >= at) {
            self.kick_moyue_uploads(true);
        }
    }

    pub(crate) fn moyue_auto_deadline(&self, now: Instant) -> Option<Instant> {
        let pair_deadline = (self.moyue.pairing.is_some()
            && !self.moyue.pair_loading
            && self.is_moyue_pair_screen())
        .then(|| self.moyue.next_pair_poll.unwrap_or(now));
        let upload_deadline = (self.moyue.writing.is_none()
            && self.net.accounts.moyue_cloud.is_some()
            && (self.prefs.auto_sync_any_source_progress_to_moyue_cloud
                || !self.moyue.pending.is_empty()))
        .then(|| self.moyue.next_auto.unwrap_or(now));
        match (pair_deadline, upload_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub(crate) fn schedule_moyue_auto(&mut self) {
        self.moyue.next_auto = None;
    }

    pub(crate) fn moyue_auto_settings_changed(&mut self) {
        if self.moyue.writing == Some(false) {
            self.moyue.upload_cancel.store(true, Ordering::Relaxed);
        }
        self.schedule_moyue_auto();
    }

    fn load_moyue_receipts(&mut self) {
        if self.moyue.sent_loaded {
            return;
        }
        if aristotle_net::store::private_dir(&self.net.paths.state).is_err() {
            return;
        }
        self.moyue.sent_loaded = true;
        let Some(account) = &self.net.accounts.moyue_cloud else {
            return;
        };
        let path = self.net.paths.state.join(RECEIPTS_FILE);
        if let Ok(data) = std::fs::read(path) {
            if let Ok(receipts) = serde_json::from_slice::<Receipts>(&data) {
                if receipts.email == account.email && receipts.api == self.moyue.config().api_base {
                    self.moyue.sent = receipts.books;
                }
            }
        }
    }

    fn save_moyue_receipts(&mut self) {
        if aristotle_net::store::private_dir(&self.net.paths.state).is_err() {
            return;
        }
        let Some(account) = &self.net.accounts.moyue_cloud else {
            return;
        };
        self.moyue
            .sent
            .retain(|hash, _| self.lib.book(hash).is_some());
        let receipts = Receipts {
            email: account.email.clone(),
            api: self.moyue.config().api_base,
            books: std::mem::take(&mut self.moyue.sent),
        };
        let path = self.net.paths.state.join(RECEIPTS_FILE);
        if let Ok(data) = serde_json::to_vec(&receipts) {
            let _ = aristotle_library::index::write_atomic(&path, &data);
        }
        self.moyue.sent = receipts.books;
    }

    fn kick_moyue_uploads(&mut self, automatic: bool) {
        if self.moyue.writing.is_some() || self.net.accounts.moyue_cloud.is_none() {
            return;
        }
        let manual = !self.moyue.pending.is_empty();
        if automatic && !manual {
            self.moyue.next_auto = Some(Instant::now() + AUTO_INTERVAL);
            if !self.prefs.auto_sync_any_source_progress_to_moyue_cloud {
                return;
            }
        } else if !manual {
            return;
        }
        self.load_moyue_receipts();
        let open_moyue_anchor = match &mut self.screen {
            Screen::Reader(r) if r.session.has_book() => {
                let current = r.session.current;
                moyue_anchor_for(r.session.book(), current)
                    .map(|xp| (r.session.id.clone(), xp))
            }
            _ => None,
        };
        let requested = std::mem::take(&mut self.moyue.pending);
        let jobs: Vec<_> = self
            .lib
            .books()
            .iter()
            .filter_map(|rec| {
                let sent = self.moyue.sent.get(&rec.id);
                let file = if manual {
                    *requested.get(&rec.id)?
                } else {
                    self.prefs.auto_sync_to_moyue_cloud && !sent.is_some_and(|s| s.file)
                };
                let changed = rec.progress.is_some()
                    && (manual || sent.and_then(|s| s.progress.as_ref()) != rec.progress.as_ref());
                let anchor = open_moyue_anchor
                    .as_ref()
                    .filter(|(id, _)| id == &rec.id)
                    .map(|(_, xp)| xp.as_str());
                (file || changed)
                    .then(|| Upload::new(rec, file.then(|| self.lib.absolute_path(rec)), anchor))
            })
            .collect();
        if jobs.is_empty() {
            return;
        }

        self.moyue.writing = Some(manual);
        let cancel = Arc::new(AtomicBool::new(false));
        self.moyue.upload_cancel = cancel.clone();
        if manual {
            self.moyue.library_message =
                Some(text("正在同步至墨阅云…", "Syncing to Moyue Cloud…").into());
        }
        self.net.reconcile_entries(Accounts::moyue_allow_entries());
        let session = self.net.moyue_session.clone();
        let policy = Net::policy();
        let config = self.moyue.config();
        let epoch = session.epoch();
        self.net.spawn("moyue-upload", move |_| {
            let client = MoyueClient::new(config, policy, session);
            let results = jobs
                .into_iter()
                .take_while(|_| !cancel.load(Ordering::Relaxed))
                .map(|job| job.send(&client))
                .collect();
            NetDone::Moyue(Done::Uploaded {
                epoch,
                manual,
                results,
            })
        });
    }

    fn redraw_moyue_upload_status(&mut self) -> Result<(), Error> {
        if self.asleep.is_some() {
            return Ok(());
        }
        if matches!(self.screen, Screen::Library { .. }) {
            self.show_library_at(Refresh::Auto, self.list_page())?;
        }
        Ok(())
    }

    pub(crate) fn moyue_reader_sync(&mut self, push: bool) -> Result<(), Error> {
        let (hash, progress_opt) = match &mut self.screen {
            Screen::Reader(r) => {
                let hash = r.session.id.clone();
                let progress = if push {
                    let mut p = r.session.progress(aristotle_library::library::now());
                    if r.session.has_book() {
                        let current = r.session.current;
                        if let Some(xpointer) = moyue_anchor_for(r.session.book(), current) {
                            p.locator = aristotle_library::Locator::XPointer { xpointer };
                        }
                    }
                    Some(p)
                } else {
                    None
                };
                (hash, progress)
            }
            _ => return Ok(()),
        };
        if self.net.accounts.moyue_cloud.is_none() {
            self.readest.manual_message = Some(
                text(
                    "请在书库的墨阅云入口登录",
                    "Sign in through Moyue Cloud in the library",
                )
                .into(),
            );
        } else if let Some(progress) = progress_opt {
            self.lib.set_progress(&hash, progress);
            self.moyue.pending.entry(hash).or_insert(false);
            self.kick_moyue_uploads(false);
            self.readest.manual_message = Some(tr(Msg::ReaderSyncPushRunning).into());
        } else if !self.moyue.pulling {
            self.net.reconcile_entries(Accounts::moyue_allow_entries());
            let session = self.net.moyue_session.clone();
            let policy = Net::policy();
            let config = self.moyue.config();
            let epoch = session.epoch();
            self.moyue.pulling = true;
            self.readest.manual_message = Some(tr(Msg::ReaderSyncPullRunning).into());
            self.net.spawn("moyue-pull", move |_| {
                let client = MoyueClient::new(config, policy, session);
                let result = Box::new(client.pull(&hash));
                NetDone::Moyue(Done::Pulled {
                    epoch,
                    hash,
                    manual: true,
                    result,
                })
            });
        }
        self.refresh_reader_sync_status()
    }

    pub(crate) fn retry_moyue_download(&mut self, hash: String) -> Result<(), Error> {
        self.start_moyue_download(hash, NodeId(0))
    }

    fn start_moyue_download(&mut self, hash: String, node: NodeId) -> Result<(), Error> {
        if self.lib.book(&hash).is_some() {
            return self.open_book(&hash, Some(node));
        }
        let config = self.moyue.config();
        let on_library = matches!(self.screen, Screen::Library { .. });
        let (book, user) = {
            let shelf = &self.moyue.shelf;
            if shelf.downloading.is_some() {
                return Ok(());
            }
            let book = shelf.books.iter().find(|b| b.book_hash == hash).cloned();
            let user = shelf.user_id.clone();
            (book, user)
        };
        let (Some(book), Some(user)) = (book, user) else {
            if self
                .moyue
                .pending_open
                .as_ref()
                .is_some_and(|(waiting, _)| *waiting == hash)
            {
                self.moyue.pending_open = None;
            }
            let msg = text(
                "无法获取云端书籍信息，请先刷新同步",
                "Cloud book metadata unavailable, please sync first",
            )
            .to_string();
            self.moyue.shelf.message = Some(msg.clone());
            self.moyue.library_message = Some(msg);
            return if on_library {
                self.show_library_at(Refresh::Auto, self.list_page())
            } else {
                self.render_moyue_cloud(Refresh::Auto, self.list_page())
            };
        };
        let session = self.net.moyue_session.clone();
        let epoch = session.epoch();
        let policy = Net::policy();
        let dir = self.root.join("moyue-cloud");
        let free = aristotle_hal::system::storage(&self.root).map_or(cloud::MAX_BOOK, |s| s.free);
        let limit = cloud::MAX_BOOK.min(free.saturating_sub(cloud::KEEP_FREE));
        let cancel = Arc::new(AtomicBool::new(false));
        let title = book.title.clone();
        self.moyue.shelf.cancel = Some(cancel.clone());
        self.moyue.shelf.downloading = Some(hash.clone());
        self.downloads.start(
            crate::downloader::DownloadChannel::Moyue,
            hash.clone(),
            title.clone(),
            Some(cancel.clone()),
            Some(crate::downloader::RetryPayload::Moyue { hash: hash.clone() }),
        );
        let _ = self.sync_download_status_bar(false);
        self.moyue.shelf.failed = None;
        self.moyue.library_message = Some(format!(
            "{}《{}》…",
            text("正在下载云端书籍", "Downloading cloud book"),
            title
        ));
        self.net.spawn("moyue-download", move |_| {
            let api = config.api_base.clone();
            let client = SyncClient::with_session_store(
                ReadestTransport::new(policy.clone()),
                config,
                session,
            );
            let result = (|| {
                let token = client
                    .ensure_token()
                    .map_err(inkread_core::cloud::CloudError::Sync)
                    .map_err(DownloadError::Cloud)?;
                download_book(
                    policy,
                    &api,
                    &token,
                    &user,
                    &book,
                    &dir,
                    limit,
                    &cancel,
                    &mut |_, _| {},
                )
            })();
            NetDone::Moyue(Done::Downloaded {
                epoch,
                hash,
                result,
            })
        });
        if matches!(self.screen, Screen::Library { .. }) {
            self.show_library_at(Refresh::Auto, self.list_page())
        } else if matches!(self.screen, Screen::MoyueCloud(_)) {
            self.render_moyue_cloud(Refresh::Auto, self.list_page())
        } else {
            Ok(())
        }
    }

    pub(crate) fn on_moyue_shelf_event(&mut self, event: UiEvent) -> Result<Flow, Error> {
        let Screen::MoyueCloud(view) = &mut self.screen else {
            return Ok(Flow::Continue);
        };
        match event {
            UiEvent::Action { id, node, .. } => match id {
                shelf_action::LOGIN => self.show_moyue_login(Refresh::Full)?,
                shelf_action::MOYUE_PAIR => self.start_moyue_pairing()?,
                shelf_action::MOYUE_PAIR_POLL => self.poll_moyue_pairing()?,
                shelf_action::MOYUE_PAIR_CANCEL => self.cancel_moyue_pairing()?,
                shelf_action::MOYUE_SYNC_PROGRESS => self.moyue_sync_progress_now()?,
                shelf_action::MOYUE_UPLOAD_LOCAL => self.moyue_push_local(None)?,
                shelf_action::MOYUE_SIGN_OUT => self.sign_out_moyue()?,
                shelf_action::MOYUE_TO_READEST => self.open_cloud()?,
                shelf_action::LOCAL => self.show_library(Refresh::Clean)?,
                shelf_action::WEREAD => self.open_weread()?,
                shelf_action::JIANGUOYUN => self.open_jianguoyun()?,
                shelf_action::SYNC => {
                    self.refresh_moyue_cloud();
                    self.refresh_moyue_quota();
                    self.render_moyue_cloud(Refresh::Auto, self.list_page())?;
                }
                shelf_action::ALPHA_ALL => {
                    self.moyue.shelf.alpha_filter = None;
                    self.render_moyue_cloud(Refresh::Auto, 0)?;
                }
                id if (shelf_action::ALPHA_BASE..shelf_action::ALPHA_BASE + 27).contains(&id) => {
                    let idx = (id - shelf_action::ALPHA_BASE) as usize;
                    let letter = aristotle_ui::screens::search::ALPHA_BUCKETS[idx];
                    let active = &mut self.moyue.shelf.alpha_filter;
                    *active = (*active != Some(letter)).then_some(letter);
                    self.render_moyue_cloud(Refresh::Auto, 0)?;
                }
                id if (shelf_action::FILTER
                    ..shelf_action::FILTER + CloudFilter::ALL.len() as u32)
                    .contains(&id) =>
                {
                    self.moyue.shelf.filter =
                        CloudFilter::ALL[(id - shelf_action::FILTER) as usize];
                    self.render_moyue_cloud(Refresh::Auto, 0)?;
                }
                id => {
                    if let Some(hash) = view
                        .book_for_action(shelf_action::ITEM, id)
                        .map(str::to_owned)
                    {
                        self.start_moyue_download(hash, node)?;
                    } else if view.book_for_action(shelf_action::CANCEL, id).is_some() {
                        if let Some(cancel) = &self.moyue.shelf.cancel {
                            cancel.store(true, Ordering::Relaxed);
                        }
                    } else if view.handle(&mut self.ui.tree, id) {
                        self.ui.layout();
                        view.sync(&mut self.ui.tree);
                        self.render_ui()?;
                    }
                }
            },
            UiEvent::Swipe(dir) if view.handle_swipe(&mut self.ui.tree, dir) => {
                self.ui.layout();
                view.sync(&mut self.ui.tree);
                self.ui.request_clean_refresh();
                self.render_ui()?;
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }

    pub(crate) fn on_moyue_done(&mut self, done: Done) -> Result<(), Error> {
        let epoch = match &done {
            Done::Login { .. }
            | Done::PairStarted { .. }
            | Done::PairPolled { .. }
            | Done::SignedOut => None,
            Done::QuotaFetched { epoch, .. }
            | Done::Listed { epoch, .. }
            | Done::Downloaded { epoch, .. }
            | Done::Uploaded { epoch, .. }
            | Done::Pulled { epoch, .. } => Some(*epoch),
        };
        if let Some(epoch) = epoch {
            if epoch != self.net.moyue_session.epoch() {
                return Ok(());
            }
            let mut save = false;
            if let (Some(session), Some(account)) = (
                self.net.moyue_session.current(),
                self.net.accounts.moyue_cloud.as_mut(),
            ) {
                save = account.refresh_token != session.refresh_token
                    || account.expires_at != session.expires_at;
                account.update_session(&session);
            }
            if save {
                self.net.save();
            }
        }
        match done {
            // The account is gone and the screen already says so; a failure
            // to reach the server changes nothing the reader can act on.
            Done::SignedOut => return Ok(()),
            Done::Login {
                attempt,
                email,
                result,
            } => {
                if attempt != self.moyue.login_attempt
                    || !matches!(&self.screen, Screen::ReadestLogin(s) if s.moyue)
                {
                    return Ok(());
                }
                match result {
                    Ok(session) => {
                        self.net.accounts.moyue_cloud =
                            Some(ReadestSettings::after_login(&email, &session, None));
                        self.net.moyue_session = SessionStore::with_session(Some(session));
                        self.net.save();
                        // The cloud book list merges into the one shelf:
                        // signing in lands on the library, not on a second
                        // shelf for the cloud.
                        let automatic = self.moyue.pending.is_empty();
                        self.kick_moyue_uploads(automatic);
                        self.refresh_moyue_cloud();
                        self.show_library(Refresh::Full)?;
                    }
                    Err(error) => {
                        let message = if error == Failure::Auth {
                            text("邮箱或密码错误", "Check your email and password")
                        } else {
                            failure_text(error)
                        };
                        if let Screen::ReadestLogin(state) = &mut self.screen {
                            state.is_logging_in = false;
                            state.error_message = Some(message.into());
                        }
                        self.redraw_account_login(Refresh::Auto)?;
                    }
                }
                return Ok(());
            }
            Done::PairStarted { attempt, result } => {
                if attempt != self.moyue.pair_attempt {
                    return Ok(());
                }
                self.moyue.pair_loading = false;
                match result {
                    Ok(pairing) => {
                        self.moyue.pairing = Some(pairing);
                        self.moyue.pair_message = None;
                        self.moyue.next_pair_poll = Some(Instant::now() + PAIR_POLL_INTERVAL);
                    }
                    Err(error) => {
                        self.moyue.pairing = None;
                        self.moyue.pair_message = Some(failure_text(error).into());
                    }
                }
            }
            Done::PairPolled { attempt, result } => {
                if attempt != self.moyue.pair_attempt {
                    return Ok(());
                }
                self.moyue.pair_loading = false;
                match result {
                    Ok(Some(paired)) => {
                        self.lan_input = None;
                        self.moyue.pairing = None;
                        self.moyue.pair_message = None;
                        self.moyue.next_pair_poll = None;
                        self.net.accounts.moyue_cloud = Some(ReadestSettings::after_login(
                            &paired.email,
                            &paired.session,
                            None,
                        ));
                        self.net.moyue_session = SessionStore::with_session(Some(paired.session));
                        self.net.save();
                        let automatic = self.moyue.pending.is_empty();
                        self.kick_moyue_uploads(automatic);
                        self.refresh_moyue_cloud();
                        self.show_library(Refresh::Full)?;
                        return Ok(());
                    }
                    Ok(None) => {
                        self.moyue.pair_message = Some(
                            text("等待手机或电脑端确认配对…", "Waiting for confirmation…").into(),
                        );
                        self.moyue.next_pair_poll = Some(Instant::now() + PAIR_POLL_INTERVAL);
                    }
                    Err(Failure::PairExpired) => {
                        self.moyue.pairing = None;
                        self.moyue.next_pair_poll = None;
                        self.moyue.pair_message = Some(failure_text(Failure::PairExpired).into());
                    }
                    Err(error) => {
                        self.moyue.pair_message = Some(failure_text(error).into());
                        self.moyue.next_pair_poll = Some(Instant::now() + PAIR_POLL_INTERVAL);
                    }
                }
            }
            Done::QuotaFetched { result, .. } => {
                self.moyue.quota_loading = false;
                if let Ok(quota) = result {
                    self.moyue.quota = Some(quota);
                }
            }
            Done::Listed { result, .. } => {
                self.moyue.shelf.loading = false;
                match result {
                    Ok((books, user_id)) => {
                        self.moyue.shelf.books = books;
                        self.moyue.shelf.user_id = user_id;
                        self.moyue.shelf.last_sync = Some(cloud::now_secs());
                        self.moyue.shelf.message = None;
                        self.moyue.shelf.offline = false;
                    }
                    Err(error) => {
                        let cached = !self.moyue.shelf.books.is_empty();
                        self.moyue.shelf.message = Some(cloud::list_error_message(&error, cached));
                        self.moyue.shelf.offline = cached;
                    }
                }
            }
            Done::Downloaded { hash, result, .. } => {
                self.moyue.shelf.downloading = None;
                self.moyue.shelf.cancel = None;
                match result {
                    Ok(path) => {
                        self.record_moyue_book_path(&hash, &path);
                        self.downloads
                            .set_admitting(crate::downloader::DownloadChannel::Moyue, &hash);
                        if self
                            .moyue
                            .pending_open
                            .as_ref()
                            .is_some_and(|(waiting, _)| *waiting == hash)
                        {
                            self.moyue.library_message = Some(
                                text(
                                    "下载完成，正在同步进度并打开…",
                                    "Downloaded, syncing progress and opening…",
                                )
                                .into(),
                            );
                        }
                        // The scan admits the file; `moyue_open_pending`
                        // opens the book once it is in the index.
                        self.admit_explicit_file(&path);
                    }
                    Err(DownloadError::Http(aristotle_net::http::Error::Cancelled)) => {
                        self.downloads
                            .mark_cancelled(crate::downloader::DownloadChannel::Moyue, &hash);
                        if self
                            .moyue
                            .pending_open
                            .as_ref()
                            .is_some_and(|(waiting, _)| *waiting == hash)
                        {
                            self.moyue.pending_open = None;
                        }
                        self.moyue.library_message = None;
                    }
                    Err(error) => {
                        let message = cloud::download_error_message(&error);
                        self.downloads.mark_failed(
                            crate::downloader::DownloadChannel::Moyue,
                            &hash,
                            message.clone(),
                        );
                        if self
                            .moyue
                            .pending_open
                            .as_ref()
                            .is_some_and(|(waiting, _)| *waiting == hash)
                        {
                            self.moyue.pending_open = None;
                        }
                        self.moyue.shelf.failed = Some((hash, message.clone()));
                        self.moyue.shelf.message = Some(message.clone());
                        self.moyue.library_message = Some(message);
                    }
                }
                let _ = self.sync_download_status_bar(false);
            }
            Done::Uploaded {
                manual, results, ..
            } => {
                self.moyue.writing = None;
                let mut success = 0;
                let mut failed = 0;
                let mut last_failure = None;
                for (hash, result) in results {
                    let error = match result {
                        Ok(sent) => {
                            let ack = self.moyue.sent.entry(hash.clone()).or_default();
                            ack.file |= sent.file;
                            ack.progress = sent.progress;
                            success += 1;
                            None
                        }
                        Err(error) => {
                            failed += 1;
                            last_failure = Some(error);
                            Some(error)
                        }
                    };
                    if manual && matches!(&self.screen, Screen::Reader(r) if r.session.id == hash) {
                        self.readest.manual_message = Some(
                            error
                                .map_or_else(|| tr(Msg::ReaderSyncPushDone), failure_text)
                                .into(),
                        );
                        self.refresh_reader_sync_status()?;
                    }
                }
                if success > 0 {
                    self.save_moyue_receipts();
                    if let Some(account) = self.net.accounts.moyue_cloud.as_mut() {
                        account.last_sync_time = Some(cloud::now_secs() * 1000);
                        self.net.save();
                    }
                }
                if manual {
                    let summary = if failed == 0 {
                        format!(
                            "{} {success}",
                            text("已同步至墨阅云", "Synced to Moyue Cloud")
                        )
                    } else {
                        let reason = last_failure.map(failure_text).unwrap_or_default();
                        format!(
                            "{} {success} · {} {failed} · {reason}",
                            text("已同步", "Synced"),
                            text("失败", "Failed")
                        )
                    };
                    self.moyue.library_message = Some(summary);
                }
                self.kick_moyue_uploads(false);
                self.redraw_moyue_upload_status()?;
                if success > 0 && matches!(self.screen, Screen::MoyueCloud(_)) {
                    self.refresh_moyue_cloud();
                    self.refresh_moyue_quota();
                }
            }
            Done::Pulled {
                hash,
                manual,
                result,
                ..
            } => {
                self.moyue.pulling = false;
                if let Screen::Reader(r) = &mut self.screen {
                    if r.session.id == hash {
                        let status_message: Option<&str> = match *result {
                            Ok(Some(cfg)) => {
                                if r.session.has_book() {
                                    let book = r.session.book();
                                    let target = cfg
                                        .xpointer
                                        .as_deref()
                                        .and_then(|xp| book.page_of_xpointer(xp))
                                        .or_else(|| {
                                            cfg.to_model()
                                                .progress
                                                .filter(|(_, total)| *total > 0)
                                                .and_then(|(cur, total)| {
                                                    book.location_of(&Position::Fraction(
                                                        progress_pair_to_fraction(cur, total),
                                                    ))
                                                })
                                        });
                                    if let Some(target) = target.and_then(|at| book.page_start(at))
                                    {
                                        if target != r.session.current {
                                            self.readest.offer = Some((
                                                hash,
                                                target,
                                                text(
                                                    "跳转至墨阅云的阅读进度？",
                                                    "Go to the position from Moyue Cloud?",
                                                )
                                                .into(),
                                            ));
                                        }
                                    }
                                }
                                manual.then(|| tr(Msg::ReaderSyncPullDone))
                            }
                            Ok(None) => manual
                                .then(|| text("墨阅云暂无本书进度", "No progress in Moyue Cloud")),
                            Err(error) => manual.then(|| failure_text(error)),
                        };
                        if let Some(msg) = status_message {
                            self.readest.manual_message = Some(msg.into());
                            return self.refresh_reader_sync_status();
                        }
                        if self.readest.offer.is_some() {
                            return self.refresh_reader_sync_status();
                        }
                        return Ok(());
                    }
                }
            }
        }
        if self.asleep.is_none() {
            if matches!(self.screen, Screen::MoyueCloud(_)) {
                self.render_moyue_cloud(Refresh::Auto, self.list_page())?;
            } else if matches!(self.screen, Screen::Library { .. }) {
                // A fresh cloud list, a finished download or a finished
                // upload re-draws the one shelf that shows them all.
                self.show_library_at(Refresh::Auto, self.list_page())?;
            } else if matches!(&self.screen, Screen::ReadestLogin(s) if s.moyue && s.pair_mode) {
                self.sync_and_redraw_moyue_pairing(Refresh::Auto)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aristotle_library::{Library, ScanOptions};
    use aristotle_ui::geom::Screen as ScreenProfile;
    use aristotle_ui::screens::library::LibraryLens;
    use inkread_core::cloud::CloudBook;

    fn make_app(tag: &str) -> App {
        let dir = crate::testdir(tag);
        let root = dir.join("books");
        let library = dir.join("index");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("local.txt"), b"local book content").unwrap();
        let mut lib = Library::open(&library).unwrap();
        lib.scan(&root, &ScanOptions::default()).unwrap();
        lib.save().unwrap();
        crate::memory_app_profile(
            &library,
            &root,
            ScreenProfile::new(1264, 1680, 300).unwrap(),
        )
    }

    #[test]
    fn sign_out_clears_memory_and_disk_cloud_caches() {
        let mut app = make_app("moyue-signout-clean");
        let session = Session::new("access-tok", "refresh-tok", i64::MAX);
        app.net.accounts.moyue_cloud = Some(ReadestSettings::after_login(
            "prev@example.invalid",
            &session,
            None,
        ));
        app.net.moyue_session = SessionStore::with_session(Some(session));
        app.moyue.shelf.books.push(CloudBook {
            book_hash: "cloud-book-hash".into(),
            title: "云端旧书".into(),
            author: "旧作者".into(),
            format: "EPUB".into(),
            file_key: None,
            progress: Some((2, 10)),
            reading_status: None,
            updated_at: 100,
            deleted_at: None,
            is_local: false,
        });
        app.moyue.shelf.user_id = Some("user-prev".into());
        app.moyue.quota = Some(moyue::Quota {
            used_bytes: 1024,
            quota_bytes: 10240,
            file_count: 1,
        });
        app.moyue.library_message = Some("old message".into());
        app.readest.manual_message = Some("old reader sync msg".into());
        app.nav.lens = LibraryLens::Downloaded;

        // Persist both receipts and book-paths caches on disk.
        let receipts_path = app.net.paths.state.join(RECEIPTS_FILE);
        std::fs::create_dir_all(&app.net.paths.state).unwrap();
        std::fs::write(&receipts_path, b"{}").unwrap();
        app.record_moyue_book_path("cloud-book-hash", &app.root.join("moyue-cloud/old.epub"));
        let book_paths_file = app.lib.data_dir().join(BOOK_PATHS_FILE);
        assert!(receipts_path.exists());
        assert!(book_paths_file.exists());
        assert!(!app.moyue_synced_hashes().is_empty());

        app.show_library(Refresh::Full).unwrap();
        app.sign_out_moyue().unwrap();

        assert!(app.net.accounts.moyue_cloud.is_none());
        assert!(app.net.moyue_session.current().is_none());
        assert!(app.moyue.shelf.books.is_empty());
        assert!(app.moyue.shelf.user_id.is_none());
        assert!(app.moyue.quota.is_none());
        assert!(app.moyue.library_message.is_none());
        assert!(app.readest.manual_message.is_none());
        assert!(app.readest.offer.is_none());
        assert_eq!(app.nav.lens, LibraryLens::All);
        assert!(!receipts_path.exists(), "receipts file must be removed");
        assert!(!book_paths_file.exists(), "book paths file must be removed");
        assert!(
            app.moyue_synced_hashes().is_empty(),
            "signed-out state must report zero synced cloud hashes"
        );
        assert!(matches!(app.screen, Screen::Library { .. }));
    }

    #[test]
    fn cloud_only_book_tap_stays_on_library_and_handles_missing_metadata() {
        let mut app = make_app("moyue-cloud-open-fsm");
        let session = Session::new("access-tok", "refresh-tok", i64::MAX);
        app.net.accounts.moyue_cloud = Some(ReadestSettings::after_login(
            "reader@example.invalid",
            &session,
            None,
        ));
        app.net.moyue_session = SessionStore::with_session(Some(session));
        app.moyue.shelf.books.push(CloudBook {
            book_hash: "cloud-only-1".into(),
            title: "云端测试书".into(),
            author: "作者".into(),
            format: "EPUB".into(),
            file_key: None,
            progress: Some((4, 10)),
            reading_status: None,
            updated_at: 200,
            deleted_at: None,
            is_local: false,
        });
        // Missing user_id should fail gracefully with feedback and clear pending_open.
        app.moyue.shelf.user_id = None;
        app.show_library(Refresh::Full).unwrap();
        app.open_moyue_book_or_download("cloud-only-1".into(), None, NodeId(0))
            .unwrap();
        assert!(matches!(app.screen, Screen::Library { .. }));
        assert!(app.moyue.pending_open.is_none());
        assert!(app.moyue.library_message.is_some());

        // With user_id present, tapping a cloud-only book starts download and
        // stays on the unified Library screen with downloading feedback.
        app.moyue.shelf.user_id = Some("user-1".into());
        app.open_moyue_book_or_download("cloud-only-1".into(), None, NodeId(0))
            .unwrap();
        assert!(
            matches!(app.screen, Screen::Library { .. }),
            "must stay on unified library screen while downloading"
        );
        assert_eq!(app.moyue.shelf.downloading.as_deref(), Some("cloud-only-1"));
        assert_eq!(
            app.moyue.pending_open.as_ref().map(|(h, _)| h.as_str()),
            Some("cloud-only-1")
        );
        assert!(app.moyue.library_message.is_some());
    }

    #[test]
    fn register_done_persists_session_and_maps_signup_errors() {
        let mut app = make_app("moyue-register-done");
        app.show_moyue_login(Refresh::Full).unwrap();
        let attempt = app.moyue.login_attempt;

        app.on_moyue_done(Done::Login {
            attempt,
            email: "dup@example.com".into(),
            result: Err(Failure::AlreadyRegistered),
        })
        .unwrap();
        if let Screen::ReadestLogin(state) = &app.screen {
            assert!(!state.is_logging_in);
            assert_eq!(
                state.error_message.as_deref(),
                Some(failure_text(Failure::AlreadyRegistered))
            );
        } else {
            panic!("expected ReadestLogin screen");
        }

        app.on_moyue_done(Done::Login {
            attempt,
            email: "bad@example.com".into(),
            result: Err(Failure::InvalidCredentials),
        })
        .unwrap();
        if let Screen::ReadestLogin(state) = &app.screen {
            assert_eq!(
                state.error_message.as_deref(),
                Some(failure_text(Failure::InvalidCredentials))
            );
        } else {
            panic!("expected ReadestLogin screen");
        }

        let session = Session::new("new-access", "new-refresh", i64::MAX);
        app.on_moyue_done(Done::Login {
            attempt,
            email: "newuser@example.com".into(),
            result: Ok(session),
        })
        .unwrap();
        assert_eq!(
            app.net
                .accounts
                .moyue_cloud
                .as_ref()
                .map(|a| a.email.as_str()),
            Some("newuser@example.com")
        );
        assert_eq!(
            app.net
                .moyue_session
                .current()
                .map(|s| s.access_token.clone()),
            Some("new-access".to_string())
        );
        assert!(matches!(app.screen, Screen::Library { .. }));
    }

    #[test]
    fn progress_pair_to_fraction_maps_1_based_pairs_without_off_by_one() {
        assert_eq!(progress_pair_to_fraction(1, 1), 0.0);
        assert_eq!(progress_pair_to_fraction(1, 160), 0.0);
        assert_eq!(progress_pair_to_fraction(160, 160), 1.0);
        let ch150 = progress_pair_to_fraction(150, 160);
        assert_eq!((ch150 * 160.0).round() as usize, 149);
        assert_eq!(
            (progress_pair_to_fraction(1, 160) * 160.0).round() as usize,
            0
        );
        assert_eq!(
            (progress_pair_to_fraction(160, 160) * 160.0)
                .round()
                .min(159.0) as usize,
            159
        );
    }

    #[test]
    fn upload_preserves_moyue_txt_anchor_and_drops_legacy_crengine_txt_xpointer() {
        let mut rec = BookRecord {
            id: "txt-hash-1".into(),
            path: "novel.txt".into(),
            size: 1024,
            mtime: 100,
            added: 100,
            format: Format::Txt,
            meta: Default::default(),
            progress: Some(Progress {
                locator: aristotle_library::Locator::XPointer {
                    xpointer: "moyue:/body/DocFragment[150]/p[1]/text().0".into(),
                },
                fraction: 149.0 / 160.0,
                page: None,
                updated: 200,
                source: Some("aristotle".into()),
            }),
            annotations: Vec::new(),
            annotation_tombstones: Vec::new(),
        };
        let upload = Upload::new(&rec, None, None);
        let cfg = upload.config.expect("config");
        assert_eq!(
            cfg.xpointer.as_deref(),
            Some("moyue:/body/DocFragment[150]/p[1]/text().0")
        );
        assert_eq!(cfg.progress.as_deref(), Some("[9313, 10000]"));

        // Legacy crengine TXT XPointer (without `moyue:` prefix) must still be stripped.
        rec.progress.as_mut().unwrap().locator = aristotle_library::Locator::XPointer {
            xpointer: "/body/DocFragment[150]/p[1]/text().0".into(),
        };
        let legacy = Upload::new(&rec, None, None);
        assert_eq!(legacy.config.expect("config").xpointer, None);
    }
}
