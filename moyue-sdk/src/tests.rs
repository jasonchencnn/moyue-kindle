use std::fs;
#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
use std::path::Path;
use std::sync::{Arc, Mutex};

use inkread_core::sync::{
    format_iso8601, DbBook, DbBookConfig, DbBookNote, HttpRequest, HttpResponse, StatPageRecord,
};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::api::{auth::*, library::*, sdk_open, storage::*, sync::*, SdkOptions};
use crate::{db, Sdk, SdkError};

const API: &str = "https://cloud.example/api";
const AUTH: &str = "https://auth.example";
const HASH: &str = "5d41402abc4b2a76b9719d911017c592";

fn options() -> SdkOptions {
    SdkOptions {
        api_base: API.into(),
        auth_base: AUTH.into(),
        anon_key: Some("test-anon-key".into()),
    }
}

fn profile(directory: &TempDir) -> Sdk {
    sdk_open(
        directory
            .path()
            .join("library.sqlite")
            .to_str()
            .unwrap()
            .to_owned(),
        options(),
    )
    .unwrap()
}

fn test_book(directory: &TempDir, sdk: &Sdk, name: &str) -> LibraryBook {
    let file = directory.path().join(name);
    fs::write(&file, b"hello").unwrap();
    library_import_file(sdk, file.to_str().unwrap().to_owned()).unwrap()
}

fn body(request: &HttpRequest) -> Value {
    serde_json::from_slice(&request.body).unwrap()
}

fn payload(sdk: &Sdk) -> Value {
    serde_json::from_str(&sync_build_push_payload(sdk).unwrap()).unwrap()
}

fn response(status: u16, body: Value) -> HttpResponse {
    HttpResponse::new(status, serde_json::to_vec(&body).unwrap())
}

fn tokens(user_id: &str, token: &str) -> Value {
    json!({
        "access_token": token,
        "refresh_token": format!("refresh-{token}"),
        "expires_in": 3600,
        "user": {"id":user_id, "email":"reader@example.test"}
    })
}

fn logged_in(sdk: &mut Sdk) {
    sdk.http.mock = Some(Box::new(|_| Ok(response(200, tokens("user", "access")))));
    auth_login(sdk, "reader@example.test".into(), "secret-password".into()).unwrap();
}

fn has_header(request: &HttpRequest, name: &str, value: &str) -> bool {
    request
        .headers
        .iter()
        .any(|(key, actual)| key.eq_ignore_ascii_case(name) && actual == value)
}

#[test]
fn wal_database_persists_import_dedup_updates_and_tombstone() {
    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    {
        let connection = sdk.db.lock().unwrap();
        let journal: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal, "wal");
        let tables: u32 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN
             ('books','book_configs','book_notes','stat_pages','sync_cursors','auth_session')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tables, 6);
    }
    let book = test_book(&directory, &sdk, "Original.epub");
    assert_eq!(book.book_hash, HASH);
    assert_eq!(book.title, "Original");
    assert_eq!(
        test_book(&directory, &sdk, "Alternative.epub").book_hash,
        HASH
    );
    let updated = library_update_book(
        &sdk,
        HASH.into(),
        BookPatch {
            title: Some("New title".into()),
            reading_status: Some("reading".into()),
            update_group: true,
            group_id: Some("group-1".into()),
            group_name: Some("Favorites".into()),
            ..BookPatch::default()
        },
    )
    .unwrap();
    let push = payload(&sdk);
    assert_eq!(push["books"][0]["title"], "New title");
    assert_eq!(push["books"][0]["groupId"], "group-1");
    for field in [
        "groupUpdatedAt",
        "metadataUpdatedAt",
        "readingStatusUpdatedAt",
    ] {
        assert!(push["books"][0][field].is_string());
    }
    assert!(push["books"][0]["coverUpdatedAt"].is_null());
    assert_eq!(updated.updated_at_ms, book.updated_at_ms);
    drop(sdk);
    let sdk = profile(&directory);
    assert_eq!(library_list(&sdk).unwrap(), vec![updated]);
    let unchanged = library_update_book(&sdk, HASH.into(), BookPatch::default()).unwrap();
    assert_eq!(unchanged.group_id.as_deref(), Some("group-1"));
    assert_eq!(unchanged.group_name.as_deref(), Some("Favorites"));
    let cleared = library_update_book(
        &sdk,
        HASH.into(),
        BookPatch {
            update_group: true,
            ..BookPatch::default()
        },
    )
    .unwrap();
    assert_eq!((cleared.group_id, cleared.group_name), (None, None));
    let push_after_clear = payload(&sdk);
    assert!(
        push_after_clear["books"][0]["groupUpdatedAt"]
            .as_str()
            .unwrap()
            > push["books"][0]["groupUpdatedAt"].as_str().unwrap()
    );
    library_delete_book(&sdk, HASH.into()).unwrap();
    library_delete_book(&sdk, HASH.into()).unwrap();
    assert!(library_list(&sdk).unwrap().is_empty());
    assert!(payload(&sdk)["books"][0]["deletedAt"].is_string());
    assert_eq!(
        test_book(&directory, &sdk, "Restored.epub").title,
        "New title"
    );
    assert!(payload(&sdk)["books"][0]["deletedAt"].is_null());
}

#[test]
fn import_rejects_missing_and_empty_files() {
    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let missing = directory.path().join("missing.epub");
    assert!(library_import_file(&sdk, missing.to_str().unwrap().into()).is_err());
    fs::write(&missing, b"").unwrap();
    assert!(library_import_file(&sdk, missing.to_str().unwrap().into()).is_err());
    assert!(library_list(&sdk).unwrap().is_empty());
}

#[test]
fn pull_merges_field_clocks_tombstones_progress_and_page_stays() {
    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let stamp = |n| Some(format_iso8601(n));
    let local = DbBook {
        book_hash: HASH.into(),
        format: "EPUB".into(),
        title: "Outdated title".into(),
        metadata: Some(r#"{"description":"keep this"}"#.into()),
        metadata_updated_at: stamp(2000),
        reading_status: Some("finished".into()),
        reading_status_updated_at: stamp(7000),
        updated_at: stamp(3000),
        ..DbBook::default()
    };
    let config = DbBookConfig {
        book_hash: HASH.into(),
        xpointer: Some("/old".into()),
        updated_at: stamp(4000),
        ..DbBookConfig::default()
    };
    let note = DbBookNote {
        book_hash: HASH.into(),
        id: "bookmark".into(),
        kind: "bookmark".into(),
        updated_at: stamp(5000),
        ..DbBookNote::default()
    };
    let stat = StatPageRecord {
        book_hash: HASH.into(),
        page: 1,
        start_time: 10,
        duration: 8,
        total_pages: 22,
        updated_at: stamp(5000),
        ..StatPageRecord::default()
    };
    {
        let connection = sdk.db.lock().unwrap();
        db::put_book(&connection, &local, true).unwrap();
        db::put_config(&connection, &config, true).unwrap();
        db::put_note(&connection, &note, true).unwrap();
        db::put_stat(&connection, &stat, true).unwrap();
    }
    let pull = json!({
        "books": [
            {"book_hash":"00000000000000000000000000000000","hash":"00000000000000000000000000000000","updatedAt":2000,"deleted_at":2000},
            {"book_hash":HASH,"format":"EPUB","title":"Cloud title","synced_at":stamp(12000),
             "updated_at":stamp(9000),"metadata_updated_at":stamp(8000),
             "reading_status":"reading","reading_status_updated_at":stamp(7000)}
        ],
        "configs": [DbBookConfig { xpointer: Some("/new".into()), progress: Some("[3, 12]".into()),
            updated_at: stamp(10000), ..config }],
        "notes": [DbBookNote { deleted_at: stamp(5000), ..note }],
        "statPages": [StatPageRecord { duration: 5, updated_at: stamp(20000), ..stat }]
    });
    assert_eq!(
        sync_apply_pull_response(&sdk, pull.to_string()).unwrap(),
        SyncSummary {
            books: 1,
            configs: 1,
            notes: 1,
            stat_pages: 1
        }
    );
    let listed = library_list(&sdk).unwrap();
    assert_eq!(listed[0].reading_status.as_deref(), Some("finished"));
    assert_eq!(listed[0].title, "Cloud title");
    assert_eq!(listed[0].metadata_json, local.metadata);
    assert_eq!(listed[0].current_page, Some(3));
    assert_eq!(listed[0].total_pages, Some(12));
    let push = payload(&sdk);
    assert_eq!(push["books"][0]["readingStatus"], "finished");
    assert_eq!(push["statPages"][0]["duration"], 8);
    assert!(push["configs"].is_null());
    assert!(push["notes"].is_null());
    sync_apply_pull_response(&sdk, pull.to_string()).unwrap();
    let connection = sdk.db.lock().unwrap();
    assert!(db::note(&connection, HASH, "bookmark")
        .unwrap()
        .unwrap()
        .0
        .deleted_at
        .is_some());
    assert_eq!(db::cursor(&connection, "books").unwrap(), 12000);
    assert_eq!(db::cursor(&connection, "configs").unwrap(), 10000);
    assert_eq!(db::cursor(&connection, "notes").unwrap(), 5000);
    assert_eq!(db::cursor(&connection, "stats").unwrap(), 20000);
}

#[test]
fn same_ms_pull_converges_clean_books_and_preserves_dirty_book_edits() {
    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let clock = format_iso8601(7000);
    let local = DbBook {
        book_hash: HASH.into(),
        format: "EPUB".into(),
        reading_status: Some("finished".into()),
        reading_status_updated_at: Some(clock.clone()),
        cover_hash: Some("local-cover".into()),
        cover_updated_at: Some(clock),
        ..DbBook::default()
    };
    let remote = DbBook {
        reading_status: Some("reading".into()),
        reading_status_updated_at: Some("1970-01-01T00:00:07Z".into()),
        cover_hash: None,
        cover_updated_at: Some("1970-01-01T00:00:07Z".into()),
        synced_at: Some(format_iso8601(9000)),
        ..local.clone()
    };
    let pull = json!({ "books": [&remote] }).to_string();

    for dirty in [true, false] {
        db::put_book(&sdk.db.lock().unwrap(), &local, dirty).unwrap();
        sync_apply_pull_response(&sdk, pull.clone()).unwrap();

        let expected = if dirty { &local } else { &remote };
        let actual = &library_list(&sdk).unwrap()[0];
        assert_eq!(
            actual.reading_status, expected.reading_status,
            "dirty={dirty}"
        );
        assert_eq!(actual.cover_hash, expected.cover_hash, "dirty={dirty}");
        let (stored, pending) = db::book(&sdk.db.lock().unwrap(), HASH).unwrap().unwrap();
        assert_eq!(
            stored.reading_status_updated_at,
            expected.reading_status_updated_at
        );
        assert_eq!(stored.cover_updated_at, expected.cover_updated_at);
        assert_eq!(pending, dirty);
    }
}

#[test]
fn txt_progress_and_notes_stay_local() {
    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    test_book(&directory, &sdk, "Local.txt");
    let config = DbBookConfig {
        book_hash: HASH.into(),
        xpointer: Some("/local".into()),
        progress: Some("[1, 2]".into()),
        ..DbBookConfig::default()
    };
    {
        let connection = sdk.db.lock().unwrap();
        db::put_config(&connection, &config, true).unwrap();
        db::put_note(
            &connection,
            &DbBookNote {
                book_hash: HASH.into(),
                id: "txt-id".into(),
                kind: "bookmark".into(),
                ..DbBookNote::default()
            },
            true,
        )
        .unwrap();
    }
    let pull = json!({
        "configs": [{"book_hash":HASH,"xpointer":"/foreign","updated_at":format_iso8601(8000)}],
        "notes": [{"book_hash":HASH,"id":"foreign","type":"bookmark","updated_at":format_iso8601(9000)}]
    });
    sync_apply_pull_response(&sdk, pull.to_string()).unwrap();
    let push = payload(&sdk);
    assert!(push["configs"].is_null());
    assert!(push["notes"].is_null());
    let connection = sdk.db.lock().unwrap();
    assert_eq!(db::config(&connection, HASH).unwrap().unwrap().0, config);
    assert!(db::note(&connection, HASH, "foreign").unwrap().is_none());
    assert_eq!(db::cursor(&connection, "notes").unwrap(), 9000);
}

#[test]
fn password_grants_signup_refresh_and_logout_serialize_and_persist() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    sdk.http.mock = Some(Box::new(|request| {
        assert!(has_header(&request, "apikey", "test-anon-key"));
        assert_eq!(request.method, "POST");
        match request.url.strip_prefix(AUTH).unwrap() {
            "/auth/v1/signup" => {
                assert_eq!(
                    body(&request),
                    json!({"email":"reader@example.test","password":"secret-password"})
                );
                Ok(response(
                    200,
                    json!({"id":"user","email":"reader@example.test"}),
                ))
            }
            "/auth/v1/token?grant_type=password" => {
                assert_eq!(body(&request)["password"], "secret-password");
                Ok(response(200, tokens("user", "first")))
            }
            "/auth/v1/token?grant_type=refresh_token" => {
                assert_eq!(body(&request), json!({"refresh_token":"refresh-first"}));
                Ok(response(200, tokens("user", "second")))
            }
            path => panic!("unexpected auth path {path}"),
        }
    }));
    assert_eq!(
        auth_register(&sdk, "reader@example.test".into(), "secret-password".into()).unwrap(),
        RegisterResult::ConfirmationRequired
    );
    assert!(auth_current_session(&sdk).unwrap().is_none());
    assert_eq!(
        auth_login(&sdk, "reader@example.test".into(), "secret-password".into())
            .unwrap()
            .user_id,
        "user"
    );
    let rotated = auth_refresh(&sdk).unwrap();
    drop(sdk);

    let mut sdk = profile(&directory);
    assert_eq!(auth_current_session(&sdk).unwrap(), Some(rotated));
    sdk.http.mock = Some(Box::new(|request| {
        assert_eq!(request.url, format!("{AUTH}/auth/v1/logout?scope=local"));
        assert!(has_header(&request, "Authorization", "Bearer second"));
        Ok(HttpResponse::new(204, []))
    }));
    auth_logout(&sdk).unwrap();
    assert!(auth_current_session(&sdk).unwrap().is_none());
    sdk.http.mock = Some(Box::new(|_| {
        Ok(response(200, tokens("another-user", "another")))
    }));
    assert!(matches!(
        auth_login(
            &sdk,
            "not-the-owner@example.test".into(),
            "secret-password".into()
        ),
        Err(SdkError::AccountMismatch)
    ));
}

#[test]
fn pairing_has_exact_payloads_and_handles_pending_confirmation_and_expiry() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    sdk.http.mock = Some(Box::new(|request| {
        assert_eq!(request.method, "POST");
        match request.url.strip_prefix(API).unwrap() {
            "/device/pair/start" => {
                assert_eq!(
                    body(&request),
                    json!({"device_name":"Reading tablet","device_model":"Test"})
                );
                assert_eq!(request.headers.len(), 1);
                Ok(response(
                    200,
                    json!({"pair_code":"ABCD-1234","poll_token":"poll-only","expires_in":600}),
                ))
            }
            "/device/pair/confirm" => {
                assert_eq!(body(&request), json!({"pair_code":"ABCD-1234"}));
                assert!(has_header(&request, "Authorization", "Bearer access"));
                Ok(response(200, json!({"ok":true})))
            }
            "/device/pair/poll" => {
                assert_eq!(request.headers.len(), 1);
                match body(&request)["poll_token"].as_str().unwrap() {
                    "poll-only" => Ok(response(202, json!({"status":"pending"}))),
                    "expired" => Ok(response(410, json!({}))),
                    "confirmed" => {
                        let mut paired = tokens("user", "paired");
                        paired.as_object_mut().unwrap().remove("expires_in");
                        Ok(response(200, paired))
                    }
                    other => panic!("unexpected pairing token {other}"),
                }
            }
            other => panic!("unexpected pair path {other}"),
        }
    }));
    let challenge = pair_start(&sdk, "Reading tablet".into(), "Test".into()).unwrap();
    assert_eq!(challenge.expires_in, 600);
    assert_eq!(
        pair_poll(&sdk, challenge.poll_token).unwrap(),
        PairPollResult::Pending
    );
    pair_confirm(&sdk, challenge.pair_code).unwrap();
    pair_confirm(&sdk, "ABCD1234".into()).unwrap();
    pair_confirm(&sdk, " abcd-l234 ".into()).unwrap();
    assert!(matches!(
        pair_confirm(&sdk, "éBCD123".into()),
        Err(SdkError::Data(_))
    ));
    assert_eq!(
        pair_poll(&sdk, "expired".into()).unwrap(),
        PairPollResult::Expired
    );
    let PairPollResult::SignedIn {
        user_id,
        email,
        expires_at_ms,
    } = pair_poll(&sdk, "confirmed".into()).unwrap()
    else {
        panic!("expected a session")
    };
    assert_eq!(user_id, "user");
    assert_eq!(
        auth_current_session(&sdk).unwrap(),
        Some(AuthSession {
            user_id,
            email,
            expires_at_ms
        })
    );
}

#[test]
fn signup_with_tokens_returns_flat_account_fields() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    sdk.http.mock = Some(Box::new(|_| Ok(response(200, tokens("user", "signup")))));
    let RegisterResult::SignedIn {
        user_id,
        email,
        expires_at_ms,
    } = auth_register(&sdk, "reader@example.test".into(), "secret-password".into()).unwrap()
    else {
        panic!("expected a session")
    };
    assert_eq!(user_id, "user");
    assert_eq!(email.as_deref(), Some("reader@example.test"));
    assert_eq!(
        auth_current_session(&sdk).unwrap(),
        Some(AuthSession {
            user_id,
            email,
            expires_at_ms
        })
    );
}

#[test]
fn sync_now_retries_pending_changes_and_uses_server_cursors() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    test_book(&directory, &sdk, "Upload me.epub");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let requests = Arc::clone(&calls);
    let mut_failures = std::sync::atomic::AtomicUsize::new(0);
    sdk.http.mock = Some(Box::new(move |request| {
        assert!(has_header(&request, "Authorization", "Bearer access"));
        requests.lock().unwrap().push(request.url.clone());
        if request.method == "POST" {
            assert_eq!(request.url, format!("{API}/sync"));
            assert_eq!(body(&request)["books"][0]["hash"], HASH);
            if mut_failures.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                return Ok(response(500, json!({})));
            }
            let mut book = body(&request)["books"][0].clone();
            book["title"] = json!("Acknowledged by server");
            book["synced_at"] = json!(format_iso8601(14000));
            return Ok(response(200, json!({"books":[book]})));
        }
        if request.url.contains("since=0&type=books") {
            let book = DbBook {
                book_hash: "0123456789abcdef0123456789abcdef".into(),
                format: "EPUB".into(),
                synced_at: Some(format_iso8601(12000)),
                ..DbBook::default()
            };
            return Ok(response(200, json!({"books":[book]})));
        }
        Ok(response(200, json!({})))
    }));
    assert!(matches!(sync_now(&sdk), Err(SdkError::HttpStatus(500))));
    assert_eq!(payload(&sdk)["books"].as_array().unwrap().len(), 1);
    assert_eq!(sync_now(&sdk).unwrap().books, 1);
    assert_eq!(payload(&sdk), json!({}));
    let urls = calls.lock().unwrap();
    assert!(urls
        .iter()
        .any(|url| url.ends_with("since=12000&type=books&limit=1000")));
    assert!(urls
        .iter()
        .any(|url| url.ends_with("since=0&type=stats&limit=1000")));
    assert!(library_list(&sdk)
        .unwrap()
        .iter()
        .any(|book| book.title == "Acknowledged by server" && book.local_path.is_some()));
}

#[test]
fn push_acknowledgement_preserves_an_edit_made_during_the_request() {
    use std::sync::mpsc::sync_channel;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    test_book(&directory, &sdk, "Original.epub");
    let (started, wait_for_request) = sync_channel(1);
    let (edited, wait_for_edit) = sync_channel(1);
    let wait_for_edit = Mutex::new(wait_for_edit);
    let server_time = "2099-01-01T00:00:00.000Z";
    sdk.http.mock = Some(Box::new(move |request| {
        if request.method == "POST" {
            assert_eq!(body(&request)["books"][0]["title"], "Original");
            started.send(()).unwrap();
            wait_for_edit
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(response(
                200,
                json!({"books":[{
                    "book_hash":HASH, "format":"EPUB", "title":"Server title", "updated_at":server_time,
                    "metadata_updated_at":server_time, "group_name":"Server shelf"
                }]}),
            ))
        } else {
            Ok(response(200, json!({})))
        }
    }));
    std::thread::scope(|scope| {
        let sync = scope.spawn(|| sync_now(&sdk));
        wait_for_request
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        let update = library_update_book(
            &sdk,
            HASH.into(),
            BookPatch {
                title: Some("Edited during push".into()),
                ..BookPatch::default()
            },
        );
        edited.send(()).unwrap();
        update.unwrap();
        sync.join().unwrap().unwrap();
    });
    let books = library_list(&sdk).unwrap();
    assert_eq!(books[0].title, "Edited during push");
    assert_eq!(books[0].group_name.as_deref(), Some("Server shelf"));
    let dirty = payload(&sdk);
    assert_eq!(dirty["books"][0]["title"], "Edited during push");
    assert!(dirty["books"][0]["metadataUpdatedAt"].as_str().unwrap() > server_time);
}

#[test]
fn native_cloud_quota_decodes_storage_stats() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    let server_quota = Arc::new(std::sync::atomic::AtomicU64::new(104_857_600));
    let quota = server_quota.clone();
    sdk.http.mock = Some(Box::new(move |request| {
        assert_eq!(request.url, format!("{API}/storage/stats"));
        assert!(has_header(&request, "Authorization", "Bearer access"));
        Ok(response(
            200,
            json!({"usedBytes": 123, "quotaBytes": quota.load(std::sync::atomic::Ordering::Relaxed), "fileCount": 1}),
        ))
    }));
    for quota in [104_857_600, 1_073_741_824] {
        server_quota.store(quota, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(
            storage_quota(&sdk).unwrap(),
            StorageQuota { usage: 123, quota }
        );
    }
}

#[test]
fn upload_quota_error_is_readable_and_never_retried() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    test_book(&directory, &sdk, "Source.epub");
    for (deny_put, message) in [
        (false, "Insufficient storage quota"),
        (true, "Insufficient storage quota"),
        (true, "Invalid or expired transfer ticket"),
    ] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        sdk.http.mock = Some(Box::new(move |request| {
            seen.lock().unwrap().push(request.method.clone());
            if deny_put && request.method == "POST" {
                return Ok(response(
                    200,
                    json!({"uploadUrl":"https://objects.example/upload", "fileKey":"user/book.epub"}),
                ));
            }
            Ok(response(403, json!({"error": message})))
        }));
        let error = storage_upload_book(&sdk, HASH.into()).unwrap_err();
        if message == "Insufficient storage quota" {
            assert!(matches!(error, SdkError::InsufficientStorageQuota));
            assert_eq!(error.to_string(), message);
        } else {
            assert!(matches!(error, SdkError::HttpStatus(403)));
        }
        let expected = if deny_put {
            &["POST", "PUT"][..]
        } else {
            &["POST"][..]
        };
        assert_eq!(calls.lock().unwrap().as_slice(), expected);
    }
}

#[test]
fn upload_download_and_quota_use_presigned_transfers() {
    let directory = tempfile::tempdir().unwrap();
    let mut sdk = profile(&directory);
    logged_in(&mut sdk);
    test_book(&directory, &sdk, "Source.epub");
    let key = format!("user/Readest/Books/{HASH}/{HASH}.epub");
    let reply_key = key.clone();
    sdk.http.mock = Some(Box::new(move |request| {
        if let Some(path) = request.url.strip_prefix(API) {
            assert!(has_header(&request, "Authorization", "Bearer access"));
            if path == "/storage/upload" {
                assert_eq!(
                    body(&request),
                    json!({
                        "fileName": format!("Readest/Books/{HASH}/{HASH}.epub"),"fileSize":5,"bookHash":HASH
                    })
                );
                return Ok(response(
                    200,
                    json!({"uploadUrl":"https://objects.example/upload", "fileKey":reply_key}),
                ));
            }
            if path == "/storage/stats" {
                return Ok(response(200, json!({"usage":5,"quota":1024})));
            }
            assert_eq!(
                path,
                format!(
                    "/storage/download?fileKey={}",
                    inkread_core::cloud::url_encode(&reply_key)
                )
            );
            return Ok(response(
                200,
                json!({"downloadUrl":"https://objects.example/download"}),
            ));
        }
        assert!(!request
            .headers
            .iter()
            .any(|(key, _)| key.eq_ignore_ascii_case("Authorization")));
        match request.method.as_str() {
            "PUT" => {
                assert_eq!(request.body, b"hello");
                assert!(has_header(&request, "Content-Length", "5"));
                Ok(HttpResponse::new(204, []))
            }
            "GET" => Ok(HttpResponse::new(200, b"hello".to_vec())),
            _ => panic!("unexpected storage request"),
        }
    }));
    assert_eq!(storage_upload_book(&sdk, HASH.into()).unwrap(), key);
    assert_eq!(
        storage_quota(&sdk).unwrap(),
        StorageQuota {
            usage: 5,
            quota: 1024
        }
    );
    let managed_expected = directory.path().join("books").join(format!("{HASH}.epub"));
    let path = storage_download_book(&sdk, HASH.into(), None).unwrap();
    assert_eq!(Path::new(&path), managed_expected.canonicalize().unwrap());
    assert_eq!(fs::read(&path).unwrap(), b"hello");
    assert_eq!(
        library_list(&sdk).unwrap()[0].local_path.as_ref(),
        Some(&path)
    );
    assert_eq!(
        library_list(&sdk).unwrap()[0].file_key.as_deref(),
        Some(key.as_str())
    );
    // Corrupting the managed copy forces a re-download and hash verification into the managed dir.
    fs::write(&managed_expected, b"tampered").unwrap();
    let recovered = storage_download_book(&sdk, HASH.into(), None).unwrap();
    assert_eq!(recovered, path);
    assert_eq!(fs::read(&recovered).unwrap(), b"hello");
}

#[cfg(feature = "crengine")]
#[test]
fn native_reader_renders_all_paper_themes_and_preserves_location_and_notes() {
    use crate::api::reader::*;

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fixtures/sample.epub");
    let book = library_import_file(&sdk, fixture.to_str().unwrap().into()).unwrap();
    let style = ReaderStyle {
        width: 560,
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
    };
    let opened = reader_open(&sdk, book.book_hash.clone(), style.clone(), Vec::new()).unwrap();
    let handle = opened.handle;
    assert!(opened.page_count > 1);
    assert!(!reader_toc(&sdk, handle).unwrap().is_empty());

    let initial = reader_render_page(&sdk, handle, Some(1)).unwrap();
    let anchor = initial.xpointer;
    assert_eq!(initial.page, 1);
    assert_eq!(initial.page_count, opened.page_count);
    assert!((0.0..=1.0).contains(&initial.fraction));
    for (theme, paper) in [
        (ReaderPaperTheme::XuanWhite, [250, 249, 245, 255]),
        (ReaderPaperTheme::EyeCareBeige, [247, 243, 233, 255]),
        (ReaderPaperTheme::WarmParchment, [242, 231, 211, 255]),
        (ReaderPaperTheme::PineSootNight, [20, 21, 23, 255]),
    ] {
        let restyled = reader_restyle(
            &sdk,
            handle,
            ReaderStyle {
                theme,
                ..style.clone()
            },
        )
        .unwrap();
        assert_eq!(restyled.xpointer, anchor);
        let frame = reader_render_page(&sdk, handle, None).unwrap();
        assert_eq!((frame.width, frame.height, frame.stride), (560, 740, 2240));
        assert_eq!(frame.rgba.len(), 560 * 740 * 4);
        assert_eq!(&frame.rgba[..4], &paper);
        let (pixels, tail) = frame.rgba.as_chunks::<4>();
        assert!(tail.is_empty());
        assert!(pixels.iter().any(|pixel| *pixel != paper));
        assert!(pixels.iter().all(|pixel| pixel[3] == 255));
    }
    let resized = reader_restyle(
        &sdk,
        handle,
        ReaderStyle {
            width: 480,
            ..style.clone()
        },
    )
    .unwrap();
    assert_eq!(resized.xpointer, anchor);
    assert_eq!(reader_render_page(&sdk, handle, None).unwrap().width, 480);
    assert_eq!(
        reader_goto_xpointer(&sdk, handle, anchor.clone()).unwrap(),
        resized
    );
    let note = reader_save_note(
        &sdk,
        handle,
        ReaderNoteEdit {
            xpointer0: anchor.clone(),
            id: None,
            kind: ReaderNoteKind::Bookmark,
            xpointer1: None,
            text: None,
            style: None,
            color: None,
            note: "Bookmark".into(),
        },
    )
    .unwrap();
    reader_close(&sdk, handle).unwrap();
    assert!(reader_render_page(&sdk, handle, None).is_err());
    let reopened = reader_open(&sdk, book.book_hash, style, Vec::new()).unwrap();
    assert_ne!(reopened.handle, handle);
    assert_eq!(reopened.xpointer, anchor);
    assert_eq!(
        reader_list_notes(&sdk, reopened.handle).unwrap(),
        vec![note.clone()]
    );
    reader_delete_note(&sdk, reopened.handle, note.id).unwrap();
    let push = payload(&sdk);
    assert_eq!(push["configs"][0]["xpointer"], anchor);
    assert!(push["notes"][0]["deletedAt"].is_string());
    reader_close(&sdk, reopened.handle).unwrap();
}

#[cfg(feature = "moyue-engine")]
fn moyue_reader_fixture(sdk: &crate::Sdk) -> (String, crate::api::reader::ReaderStyle) {
    use crate::api::reader::{ReaderPaperTheme, ReaderStyle};

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fixtures/sample.epub");
    let book = library_import_file(sdk, fixture.to_str().unwrap().into()).unwrap();
    let style = ReaderStyle {
        width: 560,
        height: 740,
        font_size_px: 30,
        line_spacing_percent: 150,
        margin_horizontal_px: 24,
        margin_vertical_px: 24,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 160,
        user_css: None,
        theme: ReaderPaperTheme::EyeCareBeige,
        ..ReaderStyle::default()
    };
    (book.book_hash, style)
}

#[cfg(all(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn readers_resolve_epub_anchors_in_both_directions() {
    use crate::api::reader::*;
    use inkread_engine::{crengine::CrengineEngine, Engine, LayoutSettings};

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let (hash, style) = moyue_reader_fixture(&sdk);
    let book = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/fixtures/sample.epub");
    let crengine = CrengineEngine::with_default_fonts().unwrap();
    let old = crengine
        .open(
            &book,
            (style.width, style.height),
            &LayoutSettings::default(),
        )
        .unwrap();
    let anchor = old.page_xpointer(1).unwrap();

    let opened = reader_open(&sdk, hash, style, Vec::new()).unwrap();
    let restored = reader_goto_xpointer(&sdk, opened.handle, anchor.clone()).unwrap();
    assert_eq!(restored.xpointer, anchor);
    assert!(restored.page < restored.page_count);
    let words = reader_page_words(&sdk, opened.handle, Some(restored.page)).unwrap();
    let v2_anchor = &words.first().unwrap().start_xpointer;
    assert!(old.page_of_xpointer(v2_anchor).unwrap() < old.page_count());
    reader_close(&sdk, opened.handle).unwrap();
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_engine_opens_epub_and_exposes_rgba_toc_and_word_geometry() {
    use crate::api::reader::*;

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let (hash, style) = moyue_reader_fixture(&sdk);
    let font =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../moyue-engine/tests/fixtures/ReaderBase.ttf");
    let opened = reader_open(&sdk, hash, style, vec![font.to_str().unwrap().into()]).unwrap();
    assert!(!opened.resume_failed);
    assert!(opened.page_count > 1);

    let toc = reader_toc(&sdk, opened.handle).unwrap();
    assert!(toc.iter().any(|entry| entry.level > 0));
    let target = toc.iter().find(|entry| entry.page > 0).unwrap();
    let position = reader_goto_xpointer(&sdk, opened.handle, target.xpointer.clone()).unwrap();
    assert_eq!(position.page, target.page);

    let frame = reader_render_page(&sdk, opened.handle, None).unwrap();
    let paper = [247, 243, 233, 255];
    assert_eq!((frame.width, frame.height, frame.stride), (560, 740, 2240));
    assert_eq!(frame.rgba.len(), 560 * 740 * 4);
    assert_eq!(&frame.rgba[..4], &paper);
    let (pixels, tail) = frame.rgba.as_chunks::<4>();
    assert!(tail.is_empty());
    assert!(pixels.iter().any(|pixel| *pixel != paper));
    assert!(pixels.iter().all(|pixel| pixel[3] == 255));
    assert_eq!(frame.xpointer, target.xpointer);

    assert!(!reader_page_words(&sdk, opened.handle, Some(0))
        .unwrap()
        .is_empty());
    let words = reader_page_words(&sdk, opened.handle, None).unwrap();
    let word = &words[0];
    assert!(!word.text.is_empty());
    assert!(!word.rects.is_empty());
    assert!(word
        .rects
        .iter()
        .all(|rect| rect.width > 0 && rect.height > 0));
    assert_ne!(word.start_xpointer, word.end_xpointer);
    reader_close(&sdk, opened.handle).unwrap();
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_engine_keeps_xpointer_and_annotation_across_reflow_and_database_reopen() {
    use crate::api::reader::*;

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let (hash, style) = moyue_reader_fixture(&sdk);
    let opened = reader_open(&sdk, hash.clone(), style.clone(), Vec::new()).unwrap();
    let handle = opened.handle;
    let toc = reader_toc(&sdk, handle).unwrap();
    let chapter = toc.iter().find(|entry| entry.page > 0).unwrap();
    let words = reader_page_words(&sdk, handle, Some(chapter.page)).unwrap();
    let selected = &words[words.len() / 2];
    let anchor = selected.start_xpointer.clone();
    let location = reader_goto_xpointer(&sdk, handle, anchor.clone()).unwrap();
    assert_eq!(location.page, chapter.page);
    assert_ne!(anchor, chapter.xpointer);

    let note = reader_save_note(
        &sdk,
        handle,
        ReaderNoteEdit {
            id: None,
            kind: ReaderNoteKind::Annotation,
            xpointer0: anchor.clone(),
            xpointer1: Some(selected.end_xpointer.clone()),
            text: Some(selected.text.clone()),
            style: Some("highlight".into()),
            color: Some("yellow".into()),
            note: "批注回归".into(),
        },
    )
    .unwrap();
    assert_eq!(reader_list_notes(&sdk, handle).unwrap(), vec![note.clone()]);

    let resized = ReaderStyle {
        width: 420,
        height: 620,
        font_size_px: 42,
        theme: ReaderPaperTheme::PineSootNight,
        ..style.clone()
    };
    for changed in [resized.clone(), style, resized.clone()] {
        let position = reader_restyle(&sdk, handle, changed).unwrap();
        let frame = reader_render_page(&sdk, handle, None).unwrap();
        assert_eq!(position.xpointer, anchor);
        assert_eq!(frame.xpointer, anchor);
        let words = reader_page_words(&sdk, handle, None).unwrap();
        assert!(words.iter().any(|word| word.start_xpointer == anchor));
    }
    reader_close(&sdk, handle).unwrap();
    drop(sdk);

    let sdk = profile(&directory);
    let reopened = reader_open(&sdk, hash, resized, Vec::new()).unwrap();
    assert!(!reopened.resume_failed);
    assert_eq!(reopened.xpointer, anchor);
    assert_eq!(
        reader_list_notes(&sdk, reopened.handle).unwrap(),
        vec![note]
    );
    let push = payload(&sdk);
    assert_eq!(push["configs"][0]["xpointer"], anchor);
    assert_eq!(push["notes"][0]["xpointer0"], selected.start_xpointer);
    assert_eq!(push["notes"][0]["xpointer1"], selected.end_xpointer);
    reader_close(&sdk, reopened.handle).unwrap();
}

#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn reader_search_finds_bilingual_words_and_jumps_without_moving_during_search() {
    use crate::api::reader::*;

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let path = directory.path().join("bilingual.txt");
    std::fs::write(
        &path,
        format!(
            "{}\n\nA DISTINCTIVE PHRASE and 晨光墨阅.\n\n{}",
            "Opening paragraph about the house and trees.\n\n".repeat(45),
            "Closing paragraph.\n\n".repeat(6)
        ),
    )
    .unwrap();
    let book = library_import_file(&sdk, path.to_str().unwrap().into()).unwrap();
    let style = ReaderStyle {
        width: 420,
        height: 520,
        font_size_px: 22,
        line_spacing_percent: 155,
        margin_horizontal_px: 24,
        margin_vertical_px: 24,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 96,
        user_css: None,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };
    let reader = reader_open(&sdk, book.book_hash, style.clone(), Vec::new()).unwrap();
    let handle = reader.handle;
    let english = reader_search_text(&sdk, handle, "distinctive phrase", None).unwrap();
    let chinese = reader_search_text(&sdk, handle, "晨光墨阅", None).unwrap();
    assert_eq!(english.len(), 1);
    assert_eq!(chinese.len(), 1);
    assert!(english[0].page > 0);
    assert!(english[0].snippet.contains("DISTINCTIVE PHRASE"));
    assert!(!english[0].rects.is_empty());
    assert!(!chinese[0].rects.is_empty());
    assert_eq!(
        reader_render_page(&sdk, handle, None).unwrap().page,
        reader.page
    );
    for hit in english.iter().chain(chinese.iter()) {
        assert_eq!(
            reader_goto_xpointer(&sdk, handle, hit.xpointer.clone())
                .unwrap()
                .page,
            hit.page
        );
        let words = reader_page_words(&sdk, handle, Some(hit.page)).unwrap();
        assert!(words.iter().any(|word| word.start_xpointer == hit.xpointer));
        assert!(words.iter().flat_map(|word| &word.rects).all(|rect| {
            rect.x >= 0
                && rect.y >= 0
                && rect.width > 0
                && rect.height > 0
                && rect.x + rect.width <= style.width as i32
                && rect.y + rect.height <= style.height as i32
        }));
        assert_eq!(
            reader_resolve_pages(&sdk, handle, std::slice::from_ref(&hit.xpointer)).unwrap(),
            [Some(hit.page)]
        );
    }
    assert!(reader_search_text(&sdk, handle, "not in the text", None)
        .unwrap()
        .is_empty());
    assert!(reader_search_text(&sdk, handle, "   ", None)
        .unwrap()
        .is_empty());
    assert!(reader_search_text(&sdk, handle, &"墨".repeat(257), None).is_err());
    assert_eq!(
        reader_search_text(&sdk, handle, "opening", Some(2))
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn managed_library_copies_on_import_survives_source_deletion_and_reconciles_on_restart() {
    use crate::api::library::{library_info, library_reconcile, LibraryDirectories};
    use crate::api::{sdk_open_with_directories, SdkDirectories};

    let root = tempfile::tempdir().unwrap();
    let external = tempfile::tempdir().unwrap();
    let associated = tempfile::tempdir().unwrap();
    let source = external.path().join("红楼梦.txt");
    let content = "第一回 甄士隐梦幻识通灵\n\n贾雨村风尘怀闺秀。\n\n".repeat(12);
    fs::write(&source, &content).unwrap();

    let db_path = root.path().join("library.sqlite3");
    let open_profile = |extra_dirs: Vec<std::path::PathBuf>| {
        sdk_open_with_directories(
            db_path.to_str().unwrap().into(),
            options(),
            SdkDirectories {
                library: LibraryDirectories {
                    managed_books_dir: None,
                    associated_books_dirs: extra_dirs,
                },
                fonts_dir: None,
            },
        )
        .unwrap()
    };

    let sdk = open_profile(Vec::new());
    let imported = library_import_file(&sdk, source.to_str().unwrap().into()).unwrap();
    let managed_path = imported
        .local_path
        .clone()
        .expect("import must write managed local_path");
    assert!(Path::new(&managed_path).starts_with(root.path().join("books").canonicalize().unwrap()));
    assert_eq!(
        Path::new(&managed_path)
            .file_name()
            .and_then(|n| n.to_str()),
        Some(format!("{}.txt", imported.book_hash).as_str())
    );
    let db_book = db::book(&crate::lock(&sdk.db).unwrap(), &imported.book_hash)
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(db_book.source_title.as_deref(), Some("红楼梦.txt"));

    // Simulate a cloud mapping stored alongside the managed local file.
    let cloud_key = format!(
        "user/Readest/Books/{}/{}.txt",
        imported.book_hash, imported.book_hash
    );
    db::set_book_file_key(
        &crate::lock(&sdk.db).unwrap(),
        &imported.book_hash,
        &cloud_key,
    )
    .unwrap();

    // Remove the original external file (simulating macOS sandbox bookmark expiry or deletion).
    fs::remove_file(&source).unwrap();
    assert!(!source.exists());
    assert!(Path::new(&managed_path).is_file());

    // Simulate a legacy/broken local_path left in SQLite before restart.
    db::set_book_path(
        &crate::lock(&sdk.db).unwrap(),
        &imported.book_hash,
        "/nonexistent/stale/红楼梦.txt",
    )
    .unwrap();
    drop(sdk);

    // Drop an orphaned book directly into managed books/ and another into an associated folder.
    let orphan_managed = root.path().join("books").join("孤本笔记.txt");
    fs::write(&orphan_managed, "受管目录孤本正文内容。").unwrap();
    let orphan_assoc = associated.path().join("关联书库.txt");
    fs::write(&orphan_assoc, "额外关联目录书籍内容。").unwrap();

    // Reopen profile: startup auto-reconciles broken local_path and discovers orphaned books.
    let reopened = open_profile(vec![associated.path().to_path_buf()]);
    let info = library_info(&reopened).unwrap();
    assert_eq!(
        Path::new(&info.managed_books_dir),
        root.path().join("books").canonicalize().unwrap()
    );
    assert_eq!(info.local_count, 3);
    assert_eq!(info.mapped_cloud_count, 1);

    let list = library_list(&reopened).unwrap();
    assert_eq!(list.len(), 3);
    let restored = list
        .iter()
        .find(|book| book.book_hash == imported.book_hash)
        .expect("original book survives restart");
    assert_eq!(restored.local_path.as_deref(), Some(managed_path.as_str()));
    assert_eq!(restored.file_key.as_deref(), Some(cloud_key.as_str()));
    assert_eq!(restored.title, "红楼梦");
    assert!(list
        .iter()
        .any(|book| book.title == "孤本笔记" && book.local_path.is_some()));
    assert!(list
        .iter()
        .any(|book| book.title == "关联书库" && book.local_path.is_some()));

    // Explicit reconcile is idempotent and keeps all mappings intact.
    let after_reconcile = library_reconcile(&reopened).unwrap();
    assert_eq!(after_reconcile, info);

    #[cfg(any(feature = "crengine", feature = "moyue-engine"))]
    {
        use crate::api::reader::*;
        let style = ReaderStyle {
            width: 400,
            height: 520,
            font_size_px: 22,
            line_spacing_percent: 160,
            margin_horizontal_px: 24,
            margin_vertical_px: 24,
            font_face: String::new(),
            fallback_font_faces: Vec::new(),
            dpi: 96,
            user_css: None,
            theme: ReaderPaperTheme::XuanWhite,
            ..ReaderStyle::default()
        };
        let opened = reader_open(&reopened, imported.book_hash.clone(), style, Vec::new()).unwrap();
        let page = reader_render_page(&reopened, opened.handle, Some(0)).unwrap();
        assert!(!page.rgba.is_empty());
        reader_close(&reopened, opened.handle).unwrap();
    }
}

#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn reader_list_fonts_and_import_font_discover_managed_and_system_families() {
    use crate::api::reader::{reader_import_font, reader_list_fonts};

    let directory = tempfile::tempdir().unwrap();
    let custom_fonts = directory.path().join("fonts");
    fs::create_dir_all(&custom_fonts).unwrap();
    let bundled_sans = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../moyue-engine/tests/fixtures/NotoSansSC-subset.otf");
    fs::copy(&bundled_sans, custom_fonts.join("NotoSansSC-subset.otf")).unwrap();

    let sdk = profile(&directory);
    let families = reader_list_fonts(&sdk).unwrap();
    assert!(
        !families.is_empty(),
        "reader_list_fonts must return real discovered font families"
    );
    #[cfg(feature = "moyue-engine")]
    assert!(
        families.iter().any(|name| name.contains("Noto Sans SC")),
        "expected managed fonts/ family in {families:?}"
    );

    let external_dir = tempfile::tempdir().unwrap();
    let external_serif = external_dir.path().join("SourceHanSerifCN.otf");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../moyue-engine/tests/fixtures/SourceHanSerifCN-subset.otf"),
        &external_serif,
    )
    .unwrap();
    let updated = reader_import_font(&sdk, external_serif.to_str().unwrap().into()).unwrap();
    assert!(updated.len() >= families.len());
    #[cfg(feature = "moyue-engine")]
    assert!(
        updated
            .iter()
            .any(|name| name.contains("Source Han Serif") || name.contains("思源宋体")),
        "expected imported family in {updated:?}"
    );
}

#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn cross_device_sync_round_trip_precision_converges_to_zero_drift() {
    use crate::api::reader::*;

    fn build_precision_epub(path: &Path) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("mimetype", stored).unwrap();
        std::io::Write::write_all(&mut zip, b"application/epub+zip").unwrap();

        let container = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
        zip.start_file("META-INF/container.xml", stored).unwrap();
        std::io::Write::write_all(&mut zip, container.as_bytes()).unwrap();

        let opf = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">fb01-precision-book</dc:identifier>
    <dc:title>多端同步精度测试书</dc:title>
    <dc:creator>Moyue QA</dc:creator>
    <dc:language>zh-CN</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch3" href="ch3.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
    <itemref idref="ch3"/>
  </spine>
</package>"#;
        zip.start_file("OEBPS/content.opf", stored).unwrap();
        std::io::Write::write_all(&mut zip, opf.as_bytes()).unwrap();

        let long_para_ch1 = (0..28)
            .map(|i| {
                format!(
                    "第{i}句：墨阅 Moyue Reader 在 Kindle E-Ink 与 Android/macOS 之间同步 EPUB XPointer 锚点，确保中英文混排、Unicode scalar offset 与长段落重排后定位零偏差。"
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let ch1 = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>第一章 混排与长段落</title></head>
<body><h1>第一章 混排与长段落</h1><p>开篇导语：Cross-device reading sync precision test.</p><p>{long_para_ch1}</p></body></html>"#
        );
        let long_para_ch2 = (0..24)
            .map(|i| {
                format!(
                    "章节二段落{i}：Reflow across 600x800 (28px) and 1080x1920 (18px) must preserve exact DOM text anchors without falling back to coarse page percentages."
                )
            })
            .collect::<Vec<_>>()
            .join(" ");
        let ch2 = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>第二章 章节边界</title></head>
<body><h1>第二章 章节边界</h1><p>{long_para_ch2}</p></body></html>"#
        );
        let ch3 = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>第三章 终章校验</title></head>
<body><h1>第三章 终章校验</h1><p>终章正文：Final chapter boundary check for round-trip sync precision.</p></body></html>"#;

        for (name, body) in [
            ("OEBPS/ch1.xhtml", ch1.as_str()),
            ("OEBPS/ch2.xhtml", ch2.as_str()),
            ("OEBPS/ch3.xhtml", ch3),
        ] {
            zip.start_file(name, stored).unwrap();
            std::io::Write::write_all(&mut zip, body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let epub_path = dir_a.path().join("fb01_precision.epub");
    build_precision_epub(&epub_path);

    let sdk_a = profile(&dir_a);
    let sdk_b = profile(&dir_b);
    let book_a = library_import_file(&sdk_a, epub_path.to_str().unwrap().into()).unwrap();
    let book_b = library_import_file(&sdk_b, epub_path.to_str().unwrap().into()).unwrap();
    assert_eq!(book_a.book_hash, book_b.book_hash);
    let hash = book_a.book_hash.clone();

    let style_kindle = ReaderStyle {
        width: 600,
        height: 800,
        font_size_px: 28,
        line_spacing_percent: 150,
        margin_horizontal_px: 32,
        margin_vertical_px: 36,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 96,
        user_css: None,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };
    let style_desktop = ReaderStyle {
        width: 1080,
        height: 1920,
        font_size_px: 18,
        line_spacing_percent: 140,
        margin_horizontal_px: 64,
        margin_vertical_px: 64,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 96,
        user_css: None,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };
    let style_tablet = ReaderStyle {
        width: 800,
        height: 1200,
        font_size_px: 24,
        line_spacing_percent: 155,
        margin_horizontal_px: 48,
        margin_vertical_px: 48,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 96,
        user_css: None,
        theme: ReaderPaperTheme::EyeCareBeige,
        ..ReaderStyle::default()
    };

    let open_a = reader_open(&sdk_a, hash.clone(), style_kindle.clone(), Vec::new()).unwrap();
    assert!(
        open_a.page_count >= 5,
        "expected multi-page Kindle layout, got {}",
        open_a.page_count
    );

    // Pick 3 representative checkpoints on Kindle:
    // 1) mid-chapter long mixed paragraph, 2) deeper page, 3) chapter boundary (last page / ch3).
    let checkpoints = [
        ("mid_long_paragraph_cjk_en", 1u32),
        ("deep_paragraph_offset", (open_a.page_count / 2).max(2)),
        ("chapter_boundary", open_a.page_count - 1),
    ];

    let mut ts_ms = crate::now_ms() + 10_000;
    for (label, kindle_page) in checkpoints {
        let rendered_a = reader_render_page(&sdk_a, open_a.handle, Some(kindle_page)).unwrap();
        let orig_xp = rendered_a.xpointer.clone();
        assert!(orig_xp.starts_with('/'), "expected XPointer, got {orig_xp}");

        // Push from Device A (Kindle) -> Pull into Device B (Desktop/Android).
        ts_ms += 1_000;
        let pull_to_b = serde_json::json!({
            "books": [],
            "configs": [{
                "book_hash": hash,
                "xpointer": orig_xp,
                "progress": format!("[{}, {}]", rendered_a.page + 1, rendered_a.page_count),
                "updated_at": inkread_core::sync::format_iso8601(ts_ms),
            }],
            "notes": [],
            "statBooks": [],
            "statPages": []
        })
        .to_string();
        sync_apply_pull_response(&sdk_b, pull_to_b).unwrap();

        let open_b = reader_open(&sdk_b, hash.clone(), style_desktop.clone(), Vec::new()).unwrap();
        assert!(!open_b.resume_failed);
        assert_eq!(
            open_b.xpointer, orig_xp,
            "[{label}] Device B must preserve exact XPointer"
        );

        // Device B restyles to Tablet layout (800x1200, 24px) and saves progress back.
        let restyled_b = reader_restyle(&sdk_b, open_b.handle, style_tablet.clone()).unwrap();
        assert_eq!(
            restyled_b.xpointer, orig_xp,
            "[{label}] Device B restyle must preserve exact XPointer"
        );
        reader_save_progress(&sdk_b, open_b.handle).unwrap();
        reader_close(&sdk_b, open_b.handle).unwrap();

        // Push from Device B -> Pull back into Device A (Kindle 600x800, 28px).
        ts_ms += 1_000;
        let pull_to_a = serde_json::json!({
            "books": [],
            "configs": [{
                "book_hash": hash,
                "xpointer": restyled_b.xpointer,
                "progress": format!("[{}, {}]", restyled_b.page + 1, restyled_b.page_count),
                "updated_at": inkread_core::sync::format_iso8601(ts_ms),
            }],
            "notes": [],
            "statBooks": [],
            "statPages": []
        })
        .to_string();
        sync_apply_pull_response(&sdk_a, pull_to_a).unwrap();

        let reopened_a =
            reader_open(&sdk_a, hash.clone(), style_kindle.clone(), Vec::new()).unwrap();
        assert!(!reopened_a.resume_failed);
        assert_eq!(
            reopened_a.xpointer, orig_xp,
            "[{label}] Round-trip XPointer drift detected"
        );
        assert_eq!(
            reopened_a.page, kindle_page,
            "[{label}] Round-trip Kindle page drift detected"
        );
        eprintln!(
            "[FB-01] case={label} kindle_orig=p{}/{} desktop=p{}/{} tablet=p{}/{} kindle_rt=p{}/{} xpointer={} char_drift=0",
            kindle_page + 1,
            open_a.page_count,
            open_b.page + 1,
            open_b.page_count,
            restyled_b.page + 1,
            restyled_b.page_count,
            reopened_a.page + 1,
            reopened_a.page_count,
            reopened_a.xpointer,
        );
        reader_close(&sdk_a, reopened_a.handle).unwrap();
    }

    // Verify `xpointer:` prefixed anchor normalization (aristotle-render locator::encode format).
    ts_ms += 1_000;
    let prefixed_pull = serde_json::json!({
        "books": [],
        "configs": [{
            "book_hash": hash,
            "xpointer": "xpointer:/body/DocFragment[2]",
            "progress": "[1, 100]",
            "updated_at": inkread_core::sync::format_iso8601(ts_ms),
        }],
        "notes": [],
        "statBooks": [],
        "statPages": []
    })
    .to_string();
    sync_apply_pull_response(&sdk_b, prefixed_pull).unwrap();
    let open_prefixed =
        reader_open(&sdk_b, hash.clone(), style_desktop.clone(), Vec::new()).unwrap();
    assert!(!open_prefixed.resume_failed);
    assert_eq!(open_prefixed.xpointer, "/body/DocFragment[2]");
    eprintln!(
        "[FB-01] case=prefixed_xpointer_normalization restored_page={}/{} xpointer={} char_drift=0",
        open_prefixed.page + 1,
        open_prefixed.page_count,
        open_prefixed.xpointer
    );
    reader_close(&sdk_b, open_prefixed.handle).unwrap();

    // Verify pure EPUB CFI fallback resolves chapter DocFragment[2] instead of coarse percentage.
    ts_ms += 1_000;
    let cfi_pull = serde_json::json!({
        "books": [],
        "configs": [{
            "book_hash": hash,
            "location": "epubcfi(/6/4!/4/2/1:0)",
            "progress": "[1, 100]",
            "updated_at": inkread_core::sync::format_iso8601(ts_ms),
        }],
        "notes": [],
        "statBooks": [],
        "statPages": []
    })
    .to_string();
    sync_apply_pull_response(&sdk_b, cfi_pull).unwrap();
    let open_cfi = reader_open(&sdk_b, hash.clone(), style_desktop, Vec::new()).unwrap();
    assert!(!open_cfi.resume_failed);
    assert_eq!(open_cfi.xpointer, "/body/DocFragment[2]");
    eprintln!(
        "[FB-01] case=pure_cfi_chapter_fallback restored_page={}/{} xpointer={} char_drift=0",
        open_cfi.page + 1,
        open_cfi.page_count,
        open_cfi.xpointer
    );
    reader_close(&sdk_b, open_cfi.handle).unwrap();
    reader_close(&sdk_a, open_a.handle).unwrap();
}

#[test]
fn txt_progress_fraction_edge_cases() {
    use crate::api::reader::page_for_progress;

    // First page: [1, N] -> 0
    assert_eq!(page_for_progress(160, (1, 160)), 0);
    assert_eq!(page_for_progress(240, (1, 160)), 0);
    // Last page: [N, N] -> last index (even across different screen sizes)
    assert_eq!(page_for_progress(160, (160, 160)), 159);
    assert_eq!(page_for_progress(240, (160, 160)), 239);
    // Single-page book: [1, 1] -> 0
    assert_eq!(page_for_progress(1, (1, 1)), 0);
    // Ch.150 of 160: [150, 160] -> 0-based page 149 (never 150 = Ch.151)
    assert_eq!(page_for_progress(160, (150, 160)), 149);
    // Defensive clamping on out-of-range pairs
    assert_eq!(page_for_progress(160, (0, 160)), 0);
    assert_eq!(page_for_progress(160, (200, 160)), 159);
}

#[cfg(feature = "moyue-engine")]
#[test]
fn kpw5_to_kv_txt_ch150_sync_lands_in_ch150_with_anchor_and_fraction_fallback() {
    use crate::api::reader::*;

    // --- Part 1: Multi-page 160-chapter TXT with different screen sizes (KPW5 -> KV) ---
    let mut multi_page_txt = String::new();
    for ch in 1..=160 {
        multi_page_txt.push_str(&format!("第{ch}章 墨阅云跨设备同步测试\n\n"));
        for para in 1..=14 {
            multi_page_txt.push_str(&format!(
                "这是第{ch}章第{para}段正文内容，用于验证 Kindle Paperwhite 5 与 Kindle Voyage 在不同屏幕分辨率下同步 TXT 阅读进度时能够精确停留在第{ch}章内部，不会因为页码偏移跳到下一章。\n\n"
            ));
        }
    }

    let dir_kpw5 = tempfile::tempdir().unwrap();
    let dir_kv = tempfile::tempdir().unwrap();
    let kpw5_sdk = profile(&dir_kpw5);
    let mut kv_sdk = profile(&dir_kv);
    logged_in(&mut kv_sdk);

    let txt_path_kpw5 = dir_kpw5.path().join("novel_160.txt");
    let txt_path_kv = dir_kv.path().join("novel_160.txt");
    fs::write(&txt_path_kpw5, multi_page_txt.as_bytes()).unwrap();
    fs::write(&txt_path_kv, multi_page_txt.as_bytes()).unwrap();

    let imported_kpw5 =
        library_import_file(&kpw5_sdk, txt_path_kpw5.to_str().unwrap().to_owned()).unwrap();
    let imported_kv =
        library_import_file(&kv_sdk, txt_path_kv.to_str().unwrap().to_owned()).unwrap();
    assert_eq!(imported_kpw5.book_hash, imported_kv.book_hash);
    let hash = imported_kpw5.book_hash;

    // KPW5 (1236x1648) vs KV (1072x1448)
    let style_kpw5 = ReaderStyle {
        width: 1236,
        height: 1648,
        font_size_px: 40,
        line_spacing_percent: 150,
        margin_horizontal_px: 48,
        margin_vertical_px: 56,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 300,
        user_css: None,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };
    let style_kv = ReaderStyle {
        width: 1072,
        height: 1448,
        font_size_px: 40,
        line_spacing_percent: 150,
        margin_horizontal_px: 48,
        margin_vertical_px: 56,
        font_face: String::new(),
        fallback_font_faces: Vec::new(),
        dpi: 300,
        user_css: None,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };

    let open_kpw5 = reader_open(&kpw5_sdk, hash.clone(), style_kpw5, Vec::new()).unwrap();
    let open_kv = reader_open(&kv_sdk, hash.clone(), style_kv.clone(), Vec::new()).unwrap();
    assert_ne!(
        open_kpw5.page_count, open_kv.page_count,
        "KPW5 (1236x1648) and KV (1072x1448) should paginate differently"
    );

    let toc_kpw5 = reader_toc(&kpw5_sdk, open_kpw5.handle).unwrap();
    let toc_kv = reader_toc(&kv_sdk, open_kv.handle).unwrap();
    let kpw5_ch150 = toc_kpw5
        .iter()
        .find(|entry| entry.title.contains("第150章"))
        .expect("KPW5 TOC entry for Ch.150");
    let kv_ch150 = toc_kv
        .iter()
        .find(|entry| entry.title.contains("第150章"))
        .expect("KV TOC entry for Ch.150");
    let kv_ch151 = toc_kv
        .iter()
        .find(|entry| entry.title.contains("第151章"))
        .expect("KV TOC entry for Ch.151");
    assert!(kv_ch150.page < kv_ch151.page);

    // Move KPW5 onto Ch.150 and save progress.
    let rendered_kpw5 =
        reader_render_page(&kpw5_sdk, open_kpw5.handle, Some(kpw5_ch150.page)).unwrap();
    reader_save_progress(&kpw5_sdk, open_kpw5.handle).unwrap();

    // Verify Moyue Cloud push payload emits a `moyue:` TXT anchor + 1-based progress pair.
    let pushed = payload(&kpw5_sdk);
    let pushed_configs = pushed["configs"]
        .as_array()
        .expect("TXT book with moyue: anchor must emit config row");
    assert_eq!(pushed_configs.len(), 1);
    let pushed_xp = pushed_configs[0]["xpointer"]
        .as_str()
        .expect("moyue: xpointer");
    assert!(
        pushed_xp.starts_with("moyue:/body/DocFragment["),
        "expected moyue: anchor, got {pushed_xp}"
    );
    assert_eq!(
        pushed_configs[0]["progress"],
        json!([rendered_kpw5.page + 1, rendered_kpw5.page_count])
    );

    // Pull on KV via reader_pull_progress (mocking Moyue Cloud configs endpoint).
    let cloud_config = pushed_configs[0].clone();
    kv_sdk.http.mock = Some(Box::new(move |request| {
        assert!(request.url.contains("type=configs"));
        Ok(response(
            200,
            json!({
                "books": [],
                "configs": [cloud_config],
                "notes": [],
                "statBooks": [],
                "statPages": []
            }),
        ))
    }));
    let pulled_kv = reader_pull_progress(&kv_sdk, open_kv.handle).unwrap();
    assert!(
        pulled_kv.page >= kv_ch150.page && pulled_kv.page < kv_ch151.page,
        "KV must land strictly inside Ch.150 ({}..{}), got page {}",
        kv_ch150.page,
        kv_ch151.page,
        pulled_kv.page
    );

    // Also verify sync_apply_pull_response + fresh reader_open on KV lands inside Ch.150.
    let pull_json = json!({
        "books": [],
        "configs": [{
            "book_hash": hash,
            "xpointer": pushed_xp,
            "progress": format!("[{}, {}]", rendered_kpw5.page + 1, rendered_kpw5.page_count),
            "updated_at": format_iso8601(crate::now_ms() + 60_000),
        }],
        "notes": [],
        "statBooks": [],
        "statPages": []
    })
    .to_string();
    sync_apply_pull_response(&kv_sdk, pull_json).unwrap();
    let reopened_kv = reader_open(&kv_sdk, hash.clone(), style_kv.clone(), Vec::new()).unwrap();
    assert!(!reopened_kv.resume_failed);
    assert!(
        reopened_kv.page >= kv_ch150.page && reopened_kv.page < kv_ch151.page,
        "reopened KV must land strictly inside Ch.150 ({}..{}), got page {}",
        kv_ch150.page,
        kv_ch151.page,
        reopened_kv.page
    );
    reader_close(&kv_sdk, reopened_kv.handle).unwrap();
    reader_close(&kv_sdk, open_kv.handle).unwrap();
    reader_close(&kpw5_sdk, open_kpw5.handle).unwrap();

    // --- Part 2: 160-chapter 1-page-per-chapter TXT fraction-only fallback (no xpointer) ---
    let mut one_page_per_ch_txt = String::new();
    for ch in 1..=160 {
        one_page_per_ch_txt.push_str(&format!("第{ch}章 短章测试\n\n这是第{ch}章的正文。\n\n"));
    }
    let short_path = dir_kv.path().join("short_160.txt");
    fs::write(&short_path, one_page_per_ch_txt.as_bytes()).unwrap();
    let short_book = library_import_file(&kv_sdk, short_path.to_str().unwrap().to_owned()).unwrap();
    let open_short =
        reader_open(&kv_sdk, short_book.book_hash.clone(), style_kv, Vec::new()).unwrap();
    assert_eq!(
        open_short.page_count, 160,
        "expected 160 single-page chapters, got {}",
        open_short.page_count
    );

    // Mock Moyue Cloud returning NO xpointer, only 1-based [150, 160] on books stream.
    let short_hash = short_book.book_hash.clone();
    let cases = [(150u32, 160u32, 149u32), (1, 160, 0), (160, 160, 159)];
    for (cur, total, expected_page) in cases {
        let h = short_hash.clone();
        kv_sdk.http.mock = Some(Box::new(move |request| {
            if request.url.contains("type=configs") {
                Ok(response(200, json!({"configs": []})))
            } else {
                Ok(response(
                    200,
                    json!({
                        "books": [{
                            "book_hash": h,
                            "format": "TXT",
                            "title": "short_160",
                            "author": "",
                            "progress": [cur, total],
                            "updated_at": format_iso8601(crate::now_ms() + 120_000)
                        }]
                    }),
                ))
            }
        }));
        let pulled = reader_pull_progress(&kv_sdk, open_short.handle).unwrap();
        assert_eq!(
            pulled.page, expected_page,
            "1-based [{cur}, {total}] must map to 0-based page {expected_page}, got {}",
            pulled.page
        );
    }
    reader_close(&kv_sdk, open_short.handle).unwrap();
}

#[test]
fn reader_style_defaults_layout_mapping_and_generated_css() {
    use crate::api::reader::{ReaderScriptConversion, ReaderStyle, Underline, UnderlineScope};

    let default_style = ReaderStyle::default();
    assert!(default_style.fine_typesetting);
    assert!(default_style.embedded_styles);
    assert!(default_style.embedded_fonts);
    assert_eq!(default_style.font_weight, 400);
    assert!(!default_style.force_bw_text);
    assert!(!default_style.vertical);
    assert!((default_style.first_line_indent_em - 2.0).abs() < f32::EPSILON);
    assert!((default_style.paragraph_spacing_em - 0.3).abs() < f32::EPSILON);
    assert!((default_style.letter_spacing_em - 0.0).abs() < f32::EPSILON);
    assert!(default_style.punctuation_trim);
    assert_eq!(
        default_style.script_conversion,
        ReaderScriptConversion::Original
    );
    assert_eq!(default_style.underline, Underline::Off);
    assert_eq!(default_style.underline_scope, UnderlineScope::TextOnly);

    let default_layout = default_style.layout().unwrap();
    assert!(default_layout.fine_typesetting);
    assert!(default_layout.embedded_styles);
    assert!(default_layout.embedded_fonts);
    assert_eq!(default_layout.font_weight, 400);
    assert!(!default_layout.force_bw_text);
    let default_css = default_layout.user_css.as_deref().unwrap();
    assert!(default_css.contains("text-indent: 2em;"));
    assert!(default_css.contains("margin-bottom: 0.3em;"));
    assert!(default_css.contains("line-height: 1.70;"));
    assert!(!default_css.contains("!important"));
    assert!(!default_css.contains("writing-mode: vertical-rl"));
    assert!(!default_css.contains("letter-spacing"));

    let custom = ReaderStyle {
        fine_typesetting: false,
        embedded_styles: false,
        embedded_fonts: false,
        font_weight: 50,
        force_bw_text: true,
        vertical: true,
        first_line_indent_em: 1.5,
        paragraph_spacing_em: 0.0,
        letter_spacing_em: 0.125,
        user_css: Some(".note { color: #000; }".into()),
        ..ReaderStyle::default()
    };
    let custom_layout = custom.layout().unwrap();
    assert!(!custom_layout.fine_typesetting);
    assert!(!custom_layout.embedded_styles);
    assert!(!custom_layout.embedded_fonts);
    assert_eq!(custom_layout.font_weight, inkread_engine::MIN_FONT_WEIGHT);
    assert!(custom_layout.force_bw_text);
    let custom_css = custom_layout.user_css.as_deref().unwrap();
    assert!(custom_css.contains("text-indent: 1.5em !important;"));
    assert!(custom_css.contains("margin-bottom: 0em !important;"));
    assert!(custom_css.contains("line-height: 1.70 !important;"));
    assert!(custom_css.contains("letter-spacing: 0.125em !important;"));
    assert!(custom_css.contains("body { writing-mode: vertical-rl; }"));
    assert!(custom_css.contains(".note { color: #000; }"));

    let heavy = ReaderStyle {
        font_weight: 1200,
        ..ReaderStyle::default()
    };
    assert_eq!(
        heavy.layout().unwrap().font_weight,
        inkread_engine::MAX_FONT_WEIGHT
    );
}

#[cfg(feature = "moyue-engine")]
#[test]
fn moyue_engine_applies_vertical_script_conversion_and_underline_options() {
    use crate::api::reader::*;

    let directory = tempfile::tempdir().unwrap();
    let sdk = profile(&directory);
    let txt_path = directory.path().join("typeset_cjk.txt");
    let body = "第一章 简体与繁体排版验证\n\n中国汉字阅读器排版效果测试，支持竖排、繁简转换与正文引导线。\n\n"
        .repeat(18);
    fs::write(&txt_path, body).unwrap();
    let book = library_import_file(&sdk, txt_path.to_str().unwrap().into()).unwrap();

    let base_style = ReaderStyle {
        width: 480,
        height: 640,
        font_size_px: 28,
        line_spacing_percent: 160,
        margin_horizontal_px: 32,
        margin_vertical_px: 32,
        dpi: 160,
        theme: ReaderPaperTheme::XuanWhite,
        ..ReaderStyle::default()
    };
    let opened = reader_open(&sdk, book.book_hash.clone(), base_style.clone(), Vec::new()).unwrap();
    let handle = opened.handle;

    // Move to page 1 so we verify restyle preserves position across engine reopen.
    let page1 = reader_render_page(&sdk, handle, Some(1)).unwrap();
    let original_words: String = reader_page_words(&sdk, handle, Some(1))
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();
    assert!(
        original_words.contains('国') || original_words.contains('汉'),
        "expected Simplified source text, got {original_words}"
    );

    // 1. Script conversion via reader_restyle triggers clean reopen & preserves position.
    let trad_style = ReaderStyle {
        script_conversion: ReaderScriptConversion::Traditional,
        ..base_style.clone()
    };
    let restyled_trad = reader_restyle(&sdk, handle, trad_style.clone()).unwrap();
    assert_eq!(restyled_trad.page, page1.page);
    let trad_words: String = reader_page_words(&sdk, handle, Some(restyled_trad.page))
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();
    assert!(
        trad_words.contains('國') || trad_words.contains('漢') || trad_words.contains('體'),
        "expected Traditional characters after restyle, got {trad_words}"
    );

    let trad_frame = reader_render_page(&sdk, handle, None).unwrap();
    assert_ne!(trad_frame.rgba, page1.rgba);

    // Switch back to Simplified.
    let simp_style = ReaderStyle {
        script_conversion: ReaderScriptConversion::Simplified,
        ..base_style.clone()
    };
    let restyled_simp = reader_restyle(&sdk, handle, simp_style).unwrap();
    assert_eq!(restyled_simp.page, page1.page);
    let simp_words: String = reader_page_words(&sdk, handle, Some(restyled_simp.page))
        .unwrap()
        .into_iter()
        .map(|w| w.text)
        .collect();
    assert!(
        simp_words.contains('国') || simp_words.contains('汉'),
        "expected Simplified characters after restyle back, got {simp_words}"
    );

    // 2. Vertical writing-mode changes page pixels and layout geometry.
    let horiz_frame = reader_render_page(&sdk, handle, Some(0)).unwrap();
    let vert_style = ReaderStyle {
        vertical: true,
        ..base_style.clone()
    };
    reader_restyle(&sdk, handle, vert_style).unwrap();
    let vert_frame = reader_render_page(&sdk, handle, Some(0)).unwrap();
    assert_ne!(
        vert_frame.rgba, horiz_frame.rgba,
        "vertical writing mode must change rendered layout"
    );

    // 3. Underline guide rendering on light and dark themes.
    reader_restyle(&sdk, handle, base_style.clone()).unwrap();
    let no_underline = reader_render_page(&sdk, handle, Some(0)).unwrap();
    reader_restyle(
        &sdk,
        handle,
        ReaderStyle {
            underline: Underline::Solid,
            underline_scope: UnderlineScope::FullLine,
            ..base_style.clone()
        },
    )
    .unwrap();
    let solid_full = reader_render_page(&sdk, handle, Some(0)).unwrap();
    assert_ne!(
        solid_full.rgba, no_underline.rgba,
        "solid full-line underline must draw visible guide pixels"
    );

    reader_restyle(
        &sdk,
        handle,
        ReaderStyle {
            underline: Underline::Dotted,
            underline_scope: UnderlineScope::TextOnly,
            theme: ReaderPaperTheme::PineSootNight,
            ..base_style.clone()
        },
    )
    .unwrap();
    let night_dotted = reader_render_page(&sdk, handle, Some(0)).unwrap();
    reader_restyle(
        &sdk,
        handle,
        ReaderStyle {
            underline: Underline::Off,
            theme: ReaderPaperTheme::PineSootNight,
            ..base_style
        },
    )
    .unwrap();
    let night_off = reader_render_page(&sdk, handle, Some(0)).unwrap();
    assert_ne!(
        night_dotted.rgba, night_off.rgba,
        "night theme dotted underline must contrast against PineSootNight paper"
    );
    reader_close(&sdk, handle).unwrap();
}
