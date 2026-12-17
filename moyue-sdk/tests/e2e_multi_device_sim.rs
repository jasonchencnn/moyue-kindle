//! Stateful Desktop → Mobile → Kindle simulation over the real moyue-cloud HTTP API.

#![cfg(any(feature = "crengine", feature = "moyue-engine"))]

use std::{
    env, fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use moyue_sdk::{
    api::{
        auth::{
            auth_current_session, auth_login, auth_logout, auth_register, pair_confirm, pair_poll,
            pair_start, AuthSession, PairPollResult, RegisterResult,
        },
        library::{library_import_file, library_list, LibraryBook},
        reader::{
            reader_close, reader_delete_note, reader_list_notes, reader_open, reader_render_page,
            reader_save_note, ReaderNote, ReaderNoteEdit, ReaderNoteKind, ReaderOpenResult,
            ReaderPaperTheme, ReaderStyle,
        },
        sdk_open,
        storage::{storage_download_book, storage_quota, storage_upload_book},
        sync::{sync_build_push_payload, sync_now},
        SdkOptions,
    },
    Sdk, SdkError,
};
use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

const QUOTA_BYTES: u64 = 100 * 1024 * 1024;
const EMAIL: &str = "multi-device@example.invalid";
const OTHER_EMAIL: &str = "other-device@example.invalid";
const PASSWORD: &str = "Local-fixture-only-Aa1";

struct Cloud {
    process: Child,
    temp: TempDir,
    origin: String,
}

impl Cloud {
    fn start() -> Self {
        let executable = cloud_binary();
        let temp = tempfile::tempdir().expect("create isolated cloud and SDK data directory");
        let log_path = temp.path().join("cloud.log");
        let log = fs::File::create(&log_path).expect("create cloud log");
        let process = Command::new(executable)
            .current_dir(temp.path())
            .env("DATABASE_URL", "sqlite://cloud.sqlite3?mode=rwc")
            .env("MOYUE_BIND", "127.0.0.1:0")
            .env_remove("MOYUE_PUBLIC_ORIGIN")
            .env("MOYUE_OBJECT_ROOT", temp.path().join("objects"))
            .env_remove("MOYUE_QUOTA_BYTES")
            .env(
                "MOYUE_JWT_SECRET",
                uuid::Uuid::new_v4().simple().to_string(),
            )
            .env(
                "MOYUE_STORAGE_SECRET",
                uuid::Uuid::new_v4().simple().to_string(),
            )
            .stderr(Stdio::from(log))
            .spawn()
            .expect("start real moyue-cloud binary");
        let mut cloud = Self {
            process,
            temp,
            origin: String::new(),
        };

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let status = cloud.process.try_wait().expect("check cloud process");
            let log = fs::read_to_string(&log_path).expect("read cloud log");
            assert!(
                status.is_none() && Instant::now() < deadline,
                "moyue-cloud failed to start ({status:?}): {log}"
            );
            if let Some(address) = log.lines().find_map(|line| {
                line.strip_prefix("moyue-cloud listening on ")
                    .and_then(|address| address.parse::<SocketAddr>().ok())
            }) {
                assert!(address.ip().is_loopback());
                cloud.origin = format!("http://{address}");
                return cloud;
            }
            thread::sleep(Duration::from_millis(25));
        }
    }

    fn open_sdk(&self, device: &str) -> Sdk {
        sdk_open(
            path_string(&self.temp.path().join(format!("{device}.sqlite3"))),
            SdkOptions {
                api_base: format!("{}/api", self.origin),
                auth_base: self.origin.clone(),
                anon_key: None,
            },
        )
        .unwrap_or_else(|error| panic!("open {device} SDK: {error}"))
    }

    fn database(&self) -> Connection {
        Connection::open(self.temp.path().join("cloud.sqlite3")).expect("open test cloud database")
    }
}

impl Drop for Cloud {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn cloud_binary() -> PathBuf {
    if let Some(path) = env::var_os("MOYUE_SIM_CLOUD_BIN") {
        return fs::canonicalize(path).expect("resolve MOYUE_SIM_CLOUD_BIN");
    }

    // Standalone cargo test also works. Use the server's independent build directory.
    let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("../server/moyue-cloud");
    let target = server.join("target");
    let status = Command::new(env!("CARGO"))
        .current_dir(&server)
        .args(["build", "--locked", "--bin", "moyue-cloud", "--target-dir"])
        .arg(&target)
        .status()
        .expect("build moyue-cloud with cargo");
    assert!(status.success(), "moyue-cloud build failed: {status}");
    target
        .join("debug")
        .join(format!("moyue-cloud{}", env::consts::EXE_SUFFIX))
}

fn path_string(path: &Path) -> String {
    path.to_str().expect("UTF-8 test path").to_owned()
}

fn case<T>(id: &str, name: &str, run: impl FnOnce() -> T) -> T {
    println!("[RUN] {id} {name}");
    let start = Instant::now();
    let output = run();
    println!("[PASS] {id} {name} ({:.3}s)", start.elapsed().as_secs_f64());
    output
}

fn login(sdk: &Sdk) -> AuthSession {
    auth_login(sdk, EMAIL.into(), PASSWORD.into()).expect("password login")
}

fn assert_current_session(sdk: &Sdk, user_id: &str) {
    let session = auth_current_session(sdk)
        .unwrap()
        .expect("persisted session");
    assert_eq!(session.user_id, user_id);
    assert_eq!(session.email.as_deref(), Some(EMAIL));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    assert!(Duration::from_millis(session.expires_at_ms.try_into().unwrap()) > now);
}

fn open_book(sdk: &Sdk, book: &LibraryBook, width: u32) -> ReaderOpenResult {
    reader_open(
        sdk,
        book.book_hash.clone(),
        ReaderStyle {
            width,
            height: 740,
            font_size_px: 32,
            line_spacing_percent: 160,
            margin_horizontal_px: 24,
            margin_vertical_px: 24,
            font_face: String::new(),
            fallback_font_faces: Vec::new(),
            dpi: 160,
            user_css: None,
            theme: ReaderPaperTheme::XuanWhite,
            ..ReaderStyle::default()
        },
        Vec::new(),
    )
    .expect("open EPUB with the selected reader backend")
}

fn save_annotation(sdk: &Sdk, handle: u64, anchor: &str, comment: &str) -> ReaderNote {
    reader_save_note(
        sdk,
        handle,
        ReaderNoteEdit {
            id: None,
            kind: ReaderNoteKind::Annotation,
            xpointer0: anchor.into(),
            xpointer1: Some(anchor.into()),
            text: None,
            style: Some("highlight".into()),
            color: Some("yellow".into()),
            note: comment.into(),
        },
    )
    .expect("save annotation")
}

fn assert_notes(sdk: &Sdk, handle: u64, expected: &[&ReaderNote]) {
    let mut actual = reader_list_notes(sdk, handle).unwrap();
    let mut expected: Vec<_> = expected.iter().map(|note| (*note).clone()).collect();
    actual.sort_by(|a, b| a.id.cmp(&b.id));
    expected.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(
        actual, expected,
        "annotation IDs and fields must match exactly"
    );
}

fn assert_shelf(sdk: &Sdk, book: &LibraryBook, page: u32, pages: u32) {
    let shelf = library_list(sdk).unwrap();
    assert_eq!(shelf.len(), 1);
    let synced = &shelf[0];
    assert_eq!(synced.book_hash, book.book_hash);
    assert_eq!(synced.title, book.title);
    assert_eq!(synced.author, book.author);
    assert_eq!(synced.format, "EPUB");
    assert_eq!(synced.current_page, Some(page + 1));
    assert_eq!(synced.total_pages, Some(pages));
}

fn download(sdk: &Sdk, _cloud: &Cloud, book: &LibraryBook, key: &str, _device: &str, bytes: &[u8]) {
    assert!(library_list(sdk).unwrap()[0].local_path.is_none());
    let path = storage_download_book(sdk, book.book_hash.clone(), Some(key.into()))
        .expect("download the signed cloud object");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(
        library_list(sdk).unwrap()[0].local_path.as_deref(),
        Some(path.as_str())
    );
}

fn assert_resume(reader: &ReaderOpenResult, anchor: &str) {
    assert!(!reader.resume_failed);
    assert_eq!(reader.xpointer, anchor);
}

#[test]
fn e2e_multi_device_sim() {
    let cloud = Cloud::start();
    let mobile = cloud.open_sdk("mobile");
    let kindle = cloud.open_sdk("kindle");

    let (desktop, account) = case("TC-01", "signup, login and session persistence", || {
        let desktop = cloud.open_sdk("desktop");
        assert_eq!(auth_current_session(&desktop).unwrap(), None);
        let RegisterResult::SignedIn { user_id, email, .. } =
            auth_register(&desktop, EMAIL.into(), PASSWORD.into()).expect("register desktop")
        else {
            panic!("moyue-cloud signup should return a session");
        };
        assert_eq!(email.as_deref(), Some(EMAIL));
        assert_current_session(&desktop, &user_id);
        let account = login(&desktop);
        assert_eq!(account.user_id, user_id);
        drop(desktop);

        let restarted = cloud.open_sdk("desktop");
        assert_eq!(
            auth_current_session(&restarted).unwrap(),
            Some(account.clone())
        );
        assert_eq!(storage_quota(&restarted).unwrap().usage, 0);
        (restarted, account)
    });

    case("TC-02", "Kindle pairing with both code formats", || {
        assert_eq!(auth_current_session(&kindle).unwrap(), None);
        for with_hyphen in [false, true] {
            let challenge =
                pair_start(&kindle, "Kindle simulator".into(), "Kindle".into()).unwrap();
            let (first, second) = challenge.pair_code.split_once('-').expect("XXXX-XXXX");
            assert_eq!((first.len(), second.len()), (4, 4));
            assert_eq!(challenge.expires_in, 600);
            assert_eq!(
                pair_poll(&kindle, challenge.poll_token.clone()).unwrap(),
                PairPollResult::Pending
            );
            let input = if with_hyphen {
                challenge.pair_code
            } else {
                format!("{first}{second}")
            };
            pair_confirm(&desktop, input).expect("confirm with Desktop account");
            assert!(matches!(
                pair_poll(&kindle, challenge.poll_token.clone()).unwrap(),
                PairPollResult::SignedIn { user_id, .. } if user_id == account.user_id
            ));
            assert_current_session(&kindle, &account.user_id);
            assert_eq!(
                pair_poll(&kindle, challenge.poll_token).unwrap(),
                PairPollResult::Expired,
                "a confirmed challenge can only issue one session"
            );
        }
        assert_eq!(storage_quota(&kindle).unwrap().quota, QUOTA_BYTES);
    });

    let (book, source, key, desktop_page, first, second) = case(
        "TC-03",
        "Desktop imports, reads, annotates, uploads and syncs",
        || {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fixtures/alice.epub");
            let source = fs::read(&path).expect("read EPUB fixture");
            let book = library_import_file(&desktop, path_string(&path)).unwrap();
            let reader = open_book(&desktop, &book, 560);
            let page = reader_render_page(&desktop, reader.handle, Some(1)).unwrap();
            assert_ne!(page.xpointer, reader.xpointer);
            assert!(!page.rgba.is_empty());
            let first = save_annotation(&desktop, reader.handle, &reader.xpointer, "Desktop first");
            let second = save_annotation(&desktop, reader.handle, &page.xpointer, "Desktop second");
            assert_notes(&desktop, reader.handle, &[&first, &second]);
            reader_close(&desktop, reader.handle).unwrap();
            let key = storage_upload_book(&desktop, book.book_hash.clone()).unwrap();
            assert!(!key.is_empty());
            let pushed = sync_now(&desktop).expect("sync Desktop changes");
            assert_eq!((pushed.books, pushed.configs, pushed.notes), (1, 1, 2));
            (book, source, key, page, first, second)
        },
    );

    let (mobile_page, third) = case(
        "TC-04",
        "Mobile pulls, checks quota and syncs edits",
        || {
            assert_eq!(login(&mobile).user_id, account.user_id);
            let pulled = sync_now(&mobile).expect("pull Desktop changes on Mobile");
            assert_eq!((pulled.books, pulled.configs, pulled.notes), (1, 1, 2));
            assert_shelf(&mobile, &book, desktop_page.page, desktop_page.page_count);
            let quota = storage_quota(&mobile).unwrap();
            assert_eq!(quota.usage, source.len() as u64);
            assert_eq!(quota.quota, QUOTA_BYTES);
            assert!(quota.quota > quota.usage && quota.usage > 0);
            println!(
                "[DATA] TC-04 usedBytes={} quotaBytes={}",
                quota.usage, quota.quota
            );

            download(&mobile, &cloud, &book, &key, "mobile", &source);
            let reader = open_book(&mobile, &book, 393);
            assert_resume(&reader, &desktop_page.xpointer);
            assert_notes(&mobile, reader.handle, &[&first, &second]);
            let page = reader_render_page(&mobile, reader.handle, Some(reader.page + 1)).unwrap();
            assert_ne!(page.xpointer, desktop_page.xpointer);
            let third = save_annotation(&mobile, reader.handle, &page.xpointer, "Mobile third");
            reader_close(&mobile, reader.handle).unwrap();
            let pushed = sync_now(&mobile).expect("sync Mobile changes");
            assert_eq!((pushed.configs, pushed.notes), (1, 1));
            (page, third)
        },
    );

    case(
        "TC-05",
        "Kindle deletes and all three devices converge",
        || {
            let pulled = sync_now(&kindle).expect("pull Mobile changes on Kindle");
            assert_eq!((pulled.books, pulled.configs, pulled.notes), (1, 1, 3));
            assert_shelf(&kindle, &book, mobile_page.page, mobile_page.page_count);
            download(&kindle, &cloud, &book, &key, "kindle", &source);
            let reader = open_book(&kindle, &book, 480);
            assert_resume(&reader, &mobile_page.xpointer);
            assert_notes(&kindle, reader.handle, &[&first, &second, &third]);

            reader_delete_note(&kindle, reader.handle, first.id.clone()).unwrap();
            let payload: Value =
                serde_json::from_str(&sync_build_push_payload(&kindle).unwrap()).unwrap();
            let pending = payload["notes"].as_array().unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0]["id"], first.id);
            assert!(pending[0]["deletedAt"].is_string());
            assert_eq!(sync_now(&kindle).unwrap().notes, 1);
            reader_close(&kindle, reader.handle).unwrap();

            // Desktop still has its old location and Mobile still has the deleted note.
            let pulled = sync_now(&desktop).expect("converge stale Desktop");
            assert_eq!(pulled.configs, 1);
            assert!(pulled.notes >= 2);
            assert!(sync_now(&mobile).unwrap().notes >= 1);

            for (sdk, width) in [(&desktop, 560), (&mobile, 393), (&kindle, 480)] {
                assert_shelf(sdk, &book, mobile_page.page, mobile_page.page_count);
                let reader = open_book(sdk, &book, width);
                assert_resume(&reader, &mobile_page.xpointer);
                assert_notes(sdk, reader.handle, &[&second, &third]);
                reader_close(sdk, reader.handle).unwrap();
                sync_now(sdk).expect("repeat sync without resurrecting or duplicating notes");
                let reopened = open_book(sdk, &book, width);
                assert_resume(&reopened, &mobile_page.xpointer);
                assert_notes(sdk, reopened.handle, &[&second, &third]);
                reader_close(sdk, reopened.handle).unwrap();
            }

            let cloud_notes: (i64, i64) = cloud.database().query_row(
            "SELECT count(*), count(CASE WHEN id = ?3 AND json_extract(record, '$.deleted_at') IS NOT NULL THEN 1 END)
             FROM book_notes WHERE user_id = ?1 AND book_hash = ?2",
            (&account.user_id, &book.book_hash, &first.id),
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
            assert_eq!(cloud_notes, (3, 1), "cloud retains exactly one tombstone");
        },
    );

    case(
        "TC-06",
        "expired/invalid pairing and account boundaries",
        || {
            assert!(matches!(
                pair_confirm(&desktop, "invalid".into()),
                Err(SdkError::Data(message)) if message.contains("8-character pairing code")
            ));
            let challenge = pair_start(&kindle, "Expired Kindle".into(), "Kindle".into()).unwrap();
            // Backdate the real challenge so the expiry path is deterministic.
            assert_eq!(
            cloud.database().execute(
                "UPDATE device_pairs SET expires_at = 0 WHERE pair_code = ?1 AND user_id IS NULL",
                [&challenge.pair_code],
            ).unwrap(),
            1
        );
            assert!(matches!(
                pair_confirm(&desktop, challenge.pair_code),
                Err(SdkError::HttpStatus(410))
            ));
            assert_eq!(
                pair_poll(&kindle, challenge.poll_token).unwrap(),
                PairPollResult::Expired
            );

            // Signup creates a second account on the service, while the SDK rejects saving its session.
            assert!(matches!(
                auth_register(&desktop, OTHER_EMAIL.into(), PASSWORD.into()),
                Err(SdkError::AccountMismatch)
            ));
            assert!(matches!(
                auth_login(&desktop, OTHER_EMAIL.into(), PASSWORD.into()),
                Err(SdkError::AccountMismatch)
            ));
            assert_current_session(&desktop, &account.user_id);

            auth_logout(&desktop).unwrap();
            assert_eq!(auth_current_session(&desktop).unwrap(), None);
            assert!(matches!(
                sync_now(&desktop),
                Err(SdkError::NotAuthenticated)
            ));
            assert!(matches!(
                storage_quota(&desktop),
                Err(SdkError::NotAuthenticated)
            ));
            assert!(matches!(
                auth_login(&desktop, OTHER_EMAIL.into(), PASSWORD.into()),
                Err(SdkError::AccountMismatch)
            ));
            assert_eq!(login(&desktop).user_id, account.user_id);
        },
    );
}
