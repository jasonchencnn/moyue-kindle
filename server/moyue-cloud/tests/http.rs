use std::{io, sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body, Bytes},
    http::{Request, StatusCode},
    response::Response,
    Router,
};
use chrono::DateTime;
use futures_util::{stream, StreamExt};
use moyue_cloud::{router, Config, UploadTimeouts, ZLibraryConfig, DEFAULT_QUOTA_BYTES};
use serde_json::{json, Value};
use tower::ServiceExt;
use url::Url;
use uuid::Uuid;

const ORIGIN: &str = "https://cloud.test";
const PASSWORD: &str = "local test password";
const PASSWORD_GRANT: &str = "/auth/v1/token?grant_type=password";
const REFRESH_GRANT: &str = "/auth/v1/token?grant_type=refresh_token";
const OLD: &str = "2020-01-01T00:00:00.000Z";
const NEXT: &str = "2040-01-01T00:00:00.000Z";
const NEW: &str = "2041-01-01T00:00:00.000Z";

struct TestApp {
    app: Router,
    db_url: String,
    _dir: tempfile::TempDir,
}

impl TestApp {
    async fn new(quota: i64) -> Self {
        Self::with_upload_timeouts(quota, UploadTimeouts::default()).await
    }

    async fn with_upload_timeouts(quota: i64, upload_timeouts: UploadTimeouts) -> Self {
        Self::with_options(quota, upload_timeouts, ZLibraryConfig::default()).await
    }

    async fn with_zlibrary(zlibrary: ZLibraryConfig) -> Self {
        Self::with_options(DEFAULT_QUOTA_BYTES, UploadTimeouts::default(), zlibrary).await
    }

    async fn with_options(
        quota: i64,
        upload_timeouts: UploadTimeouts,
        zlibrary: ZLibraryConfig,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db_url = std::env::var("MOYUE_TEST_DATABASE_URL").unwrap_or_else(|_| {
            format!("sqlite://{}?mode=rwc", dir.path().join("test.db").display())
        });
        let app = router(Config {
            database_url: db_url.clone(),
            public_origin: ORIGIN.into(),
            object_root: dir.path().join("objects"),
            quota_bytes: quota,
            jwt_secret: vec![11; 32],
            storage_secret: vec![22; 32],
            upload_timeouts,
            zlibrary,
        })
        .await
        .unwrap();
        Self {
            app,
            db_url,
            _dir: dir,
        }
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        auth: Option<&str>,
        data: Option<Value>,
    ) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path.strip_prefix(ORIGIN).unwrap_or(path));
        if let Some(token) = auth {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        let body = if let Some(json) = data {
            request = request.header("Content-Type", "application/json");
            Body::from(json.to_string())
        } else {
            Body::empty()
        };
        self.app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    async fn json(
        &self,
        status: StatusCode,
        method: &str,
        path: &str,
        auth: Option<&str>,
        data: Option<Value>,
    ) -> Value {
        json_response(self.request(method, path, auth, data).await, status).await
    }

    async fn signup(&self) -> Value {
        self.json(
            StatusCode::OK,
            "POST",
            "/auth/v1/signup",
            None,
            Some(
                json!({"email": format!("{}@example.test", Uuid::new_v4()), "password": PASSWORD}),
            ),
        )
        .await
    }

    async fn push(&self, token: &str, data: Value) -> Value {
        self.json(StatusCode::OK, "POST", "/api/sync", Some(token), Some(data))
            .await
    }

    async fn pull(&self, token: &str, params: &str) -> Value {
        let response = self
            .request("GET", &format!("/api/sync?{params}"), Some(token), None)
            .await;
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["pragma"], "no-cache");
        assert!(!response.headers().contains_key("etag"));
        json_response(response, StatusCode::OK).await
    }

    async fn upload_bytes(&self, ticket: &str, content: &'static [u8]) -> Response {
        self.upload_body(ticket, None, Body::from(content)).await
    }

    async fn upload_body(&self, ticket: &str, length: Option<i64>, body: Body) -> Response {
        let mut request = Request::put(ticket.strip_prefix(ORIGIN).unwrap());
        if let Some(length) = length {
            request = request.header("Content-Length", length);
        }
        self.app
            .clone()
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap()
    }

    async fn ticket(&self, token: &str, name: &str, size: i64, status: StatusCode) -> Value {
        self.json(
            status,
            "POST",
            "/api/storage/upload",
            Some(token),
            Some(json!({"fileName": name, "fileSize": size})),
        )
        .await
    }

    async fn storage_stats(&self, path: &str, token: &str) -> Value {
        self.json(StatusCode::OK, "GET", path, Some(token), None)
            .await
    }

    fn object_sizes(&self) -> Vec<u64> {
        let mut sizes: Vec<_> = std::fs::read_dir(self._dir.path().join("objects"))
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .collect();
        sizes.sort_unstable();
        sizes
    }
}

async fn json_response(response: Response, expected: StatusCode) -> Value {
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    assert_eq!(status, expected, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice(&body).unwrap()
}

fn s(value: &Value) -> &str {
    value.as_str().unwrap()
}

fn access(session: &Value) -> &str {
    s(&session["access_token"])
}

fn ms(value: &Value) -> i64 {
    DateTime::parse_from_rfc3339(s(value))
        .unwrap()
        .timestamp_millis()
}

fn refresh_body(session: &Value) -> Option<Value> {
    Some(json!({ "refresh_token": session["refresh_token"] }))
}

fn byte_stream(size: i64) -> Body {
    const CHUNK: usize = 1024 * 1024;
    let bytes = Bytes::from(vec![b'x'; CHUNK]);
    Body::from_stream(futures_util::stream::unfold(
        (size as usize, bytes),
        |(left, bytes)| async move {
            let count = left.min(CHUNK);
            (count > 0).then(|| {
                (
                    Ok::<_, std::io::Error>(bytes.slice(..count)),
                    (left - count, bytes),
                )
            })
        },
    ))
}

#[tokio::test]
async fn quota_migrates_existing_sqlite_users_and_keeps_objects() {
    let dir = tempfile::tempdir().unwrap();
    let db_url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("legacy.db").display()
    );
    sqlx::any::install_default_drivers();
    let db = sqlx::AnyPool::connect(&db_url).await.unwrap();
    let legacy = dir.path().join("legacy-migrations");
    std::fs::create_dir(&legacy).unwrap();
    std::fs::write(
        legacy.join("0001_init.sql"),
        include_str!("../migrations/sqlite/0001_init.sql"),
    )
    .unwrap();
    sqlx::migrate::Migrator::new(legacy)
        .await
        .unwrap()
        .run(&db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO users (id, email, password_hash, sync_clock)
                 VALUES ('legacy', 'legacy@example.test', 'hash', 42)",
    )
    .execute(&db)
    .await
    .unwrap();
    let object_id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO files (user_id, file_key, object_id, is_book, file_size, created_at, updated_at)
         VALUES ('legacy', 'legacy/old.txt', $1, 0, 4, 42, 42)",
    )
    .bind(&object_id)
    .execute(&db)
    .await
    .unwrap();
    let objects = dir.path().join("objects");
    std::fs::create_dir(&objects).unwrap();
    std::fs::write(objects.join(&object_id), b"book").unwrap();
    let _app = router(Config {
        database_url: db_url,
        public_origin: ORIGIN.into(),
        object_root: objects.clone(),
        quota_bytes: 512,
        upload_timeouts: UploadTimeouts::default(),
        jwt_secret: vec![11; 32],
        storage_secret: vec![22; 32],
        zlibrary: ZLibraryConfig::default(),
    })
    .await
    .unwrap();
    let migrated: (i64, i64, i64) = sqlx::query_as(
        "SELECT users.quota_bytes, users.sync_clock, files.file_size
         FROM users JOIN files ON files.user_id = users.id WHERE users.id = 'legacy'",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(migrated, (104_857_600, 42, 4));
    assert_eq!(std::fs::read(objects.join(object_id)).unwrap(), b"book");
}

#[tokio::test]
async fn quota_default_boundary_and_single_account_upgrade() {
    const FREE: i64 = 104_857_600;
    const PAID: i64 = 1_073_741_824;
    const STATS: &str = "/api/storage/stats";
    const QUOTA: &str = "/api/storage/quota";
    assert_eq!(DEFAULT_QUOTA_BYTES, FREE);
    let app = TestApp::new(DEFAULT_QUOTA_BYTES).await;
    let first = app.signup().await;
    let token = access(&first);
    let empty = json!({"usedBytes": 0, "quotaBytes": FREE, "fileCount": 0});
    assert_eq!(app.storage_stats(STATS, token).await, empty);
    assert_eq!(app.storage_stats(QUOTA, token).await, empty);

    let denied = app
        .ticket(token, "large.epub", FREE + 1, StatusCode::FORBIDDEN)
        .await;
    assert_eq!(denied["error"], "Insufficient storage quota");
    assert!(app.object_sizes().is_empty());

    let exact = app.ticket(token, "large.epub", FREE, StatusCode::OK).await;
    assert_eq!(exact["quota"], FREE);
    let url = s(&exact["uploadUrl"]);
    let denied = json_response(
        app.upload_body(url, None, byte_stream(FREE + 1)).await,
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(denied["error"], "Insufficient storage quota");
    assert_eq!(app.storage_stats(STATS, token).await, empty);
    assert!(app.object_sizes().is_empty());

    assert_eq!(
        app.upload_body(url, Some(FREE), byte_stream(FREE))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.storage_stats(STATS, token).await,
        json!({"usedBytes": FREE, "quotaBytes": FREE, "fileCount": 1})
    );
    assert_eq!(app.object_sizes(), [FREE as u64]);

    let db = sqlx::AnyPool::connect(&app.db_url).await.unwrap();
    sqlx::query("UPDATE users SET quota_bytes = $1 WHERE id = $2")
        .bind(PAID)
        .bind(s(&first["user"]["id"]))
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(app.storage_stats(QUOTA, token).await["quotaBytes"], PAID);
    let upgraded = app
        .ticket(token, "large.epub", FREE + 1, StatusCode::OK)
        .await;
    assert_eq!(upgraded["usage"], FREE + 1);
    assert_eq!(upgraded["quota"], PAID);
    assert_eq!(
        app.upload_body(s(&upgraded["uploadUrl"]), None, byte_stream(FREE + 1))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(app.object_sizes(), [FREE as u64 + 1]);
    assert_eq!(app.storage_stats(STATS, token).await["usedBytes"], FREE + 1);

    let second = app.signup().await;
    assert_eq!(app.storage_stats(STATS, access(&second)).await, empty);
    assert_eq!(
        app.ticket(
            access(&second),
            "large.epub",
            FREE + 1,
            StatusCode::FORBIDDEN
        )
        .await["error"],
        "Insufficient storage quota"
    );
}

#[tokio::test]
async fn quota_stream_validation_and_overwrite_preserve_committed_bytes() {
    let app = TestApp::new(6).await;
    let session = app.signup().await;
    let token = access(&session);
    let original = app.ticket(token, "a.txt", 4, StatusCode::OK).await;
    let url = s(&original["uploadUrl"]);
    assert_eq!(
        app.upload_bytes(url, b"book").await.status(),
        StatusCode::OK
    );

    for (length, bytes, status, error) in [
        (
            Some(8),
            &b"12345678"[..],
            StatusCode::FORBIDDEN,
            "Insufficient storage quota",
        ),
        (
            None,
            &b"12345678"[..],
            StatusCode::FORBIDDEN,
            "Insufficient storage quota",
        ),
        (
            Some(5),
            &b"12345"[..],
            StatusCode::BAD_REQUEST,
            "Upload length differs from signed file size",
        ),
    ] {
        let response = app.upload_body(url, length, Body::from(bytes)).await;
        assert_eq!(json_response(response, status).await["error"], error);
        assert_eq!(app.object_sizes(), [4]);
    }

    let fill = app.ticket(token, "b.txt", 2, StatusCode::OK).await;
    assert_eq!(
        app.upload_bytes(s(&fill["uploadUrl"]), b"ok")
            .await
            .status(),
        StatusCode::OK
    );
    let replace = app.ticket(token, "a.txt", 4, StatusCode::OK).await;
    assert_eq!(replace["usage"], 6);
    assert_eq!(
        app.upload_bytes(s(&replace["uploadUrl"]), b"read")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(app.object_sizes(), [2, 4]);
    let delete = Url::parse_with_params(
        &format!("{ORIGIN}/api/storage/delete"),
        [("fileKey", s(&fill["fileKey"]))],
    )
    .unwrap();
    assert_eq!(
        app.request("DELETE", delete.as_str(), Some(token), None)
            .await
            .status(),
        StatusCode::OK
    );
    let after_delete = app.ticket(token, "c.txt", 2, StatusCode::OK).await;
    assert_eq!(
        app.upload_bytes(s(&after_delete["uploadUrl"]), b"ok")
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.storage_stats("/api/storage/stats", token).await["usedBytes"],
        6
    );
    assert_eq!(app.object_sizes(), [2, 4]);
}

#[tokio::test]
async fn quota_multichunk_underreport_drains_to_quota_or_end_of_body() {
    let app = TestApp::new(6).await;
    let session = app.signup().await;
    let token = access(&session);
    let ticket = app.ticket(token, "a.txt", 2, StatusCode::OK).await;
    let url = s(&ticket["uploadUrl"]);
    let chunks = || {
        stream::iter(
            [&b"ab"[..], b"c", b"def"].map(|chunk| Ok::<_, io::Error>(Bytes::from_static(chunk))),
        )
    };
    let objects = app._dir.path().join("objects");
    let tail = stream::once(async move {
        assert!(std::fs::read_dir(objects).unwrap().next().is_none());
        Ok(Bytes::from_static(b"g"))
    })
    .chain(stream::once(async {
        panic!("body polled after exceeding the quota");
    }));
    let response = app
        .upload_body(url, None, Body::from_stream(chunks().chain(tail)))
        .await;
    assert_eq!(
        json_response(response, StatusCode::FORBIDDEN).await["error"],
        "Insufficient storage quota"
    );
    assert!(app.object_sizes().is_empty());
    assert_eq!(
        app.storage_stats("/api/storage/quota", token).await,
        json!({"usedBytes": 0, "quotaBytes": 6, "fileCount": 0})
    );

    let response = app
        .upload_body(url, None, Body::from_stream(chunks()))
        .await;
    assert_eq!(
        json_response(response, StatusCode::BAD_REQUEST).await["error"],
        "Upload length differs from signed file size"
    );
    assert!(app.object_sizes().is_empty());
}

#[tokio::test]
async fn upload_slots_isolate_accounts_and_release_when_requests_are_cancelled() {
    let app = TestApp::new(10).await;
    let a = app.signup().await;
    let b = app.signup().await;
    let a_ticket = app.ticket(access(&a), "a.txt", 2, StatusCode::OK).await;
    let b_ticket = app.ticket(access(&b), "b.txt", 2, StatusCode::OK).await;
    let a_url = s(&a_ticket["uploadUrl"]);
    let b_url = s(&b_ticket["uploadUrl"]);

    let ready = Arc::new(tokio::sync::Barrier::new(3));
    let body = || {
        let ready = ready.clone();
        Body::from_stream(
            stream::iter([Ok::<_, io::Error>(Bytes::from_static(b"a"))]).chain(stream::once(
                async move {
                    ready.wait().await;
                    std::future::pending().await
                },
            )),
        )
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            response = app.upload_body(a_url, None, body()) => {
                panic!("first held upload returned {}", response.status());
            }
            response = app.upload_body(a_url, None, body()) => {
                panic!("second held upload returned {}", response.status());
            }
            () = async {
                ready.wait().await;
                assert_eq!(
                    app.upload_bytes(a_url, b"aa").await.status(),
                    StatusCode::TOO_MANY_REQUESTS
                );
                assert_eq!(app.upload_bytes(b_url, b"bb").await.status(), StatusCode::OK);
                assert_eq!(
                    app.storage_stats("/api/storage/quota", access(&b)).await,
                    json!({"usedBytes": 2, "quotaBytes": 10, "fileCount": 1})
                );
            } => {}
        }
    })
    .await
    .unwrap();
    assert_eq!(app.object_sizes(), [2]);
    assert_eq!(
        app.upload_bytes(a_url, b"aa").await.status(),
        StatusCode::OK
    );
    assert_eq!(app.object_sizes(), [2, 2]);
}

#[tokio::test]
async fn upload_body_idle_and_total_timeouts_release_slots_and_remove_staging() {
    let short = Duration::from_millis(50);
    let long = Duration::from_secs(10);
    for (timeouts, chunk) in [
        (
            UploadTimeouts {
                idle: short,
                total: long,
            },
            &b"a"[..],
        ),
        (
            UploadTimeouts {
                idle: long,
                total: short,
            },
            &b"abc"[..],
        ),
    ] {
        let app = TestApp::with_upload_timeouts(10, timeouts).await;
        let session = app.signup().await;
        let token = access(&session);
        let ticket = app.ticket(token, "a.txt", 2, StatusCode::OK).await;
        let url = s(&ticket["uploadUrl"]);
        let body = || {
            Body::from_stream(
                stream::iter([Ok::<_, io::Error>(Bytes::from_static(chunk))])
                    .chain(stream::pending()),
            )
        };
        let (left, right) = tokio::time::timeout(Duration::from_secs(3), async {
            tokio::join!(
                app.upload_body(url, None, body()),
                app.upload_body(url, None, body())
            )
        })
        .await
        .unwrap();
        for response in [left, right] {
            assert_eq!(
                json_response(response, StatusCode::REQUEST_TIMEOUT).await["error"],
                "Upload body timed out"
            );
        }
        assert!(app.object_sizes().is_empty());
        assert_eq!(
            app.storage_stats("/api/storage/quota", token).await["fileCount"],
            0
        );
        assert_eq!(app.upload_bytes(url, b"aa").await.status(), StatusCode::OK);
        assert_eq!(app.object_sizes(), [2]);
    }
}

#[tokio::test]
async fn quota_rechecked_at_commit_after_parallel_streams() {
    let app = TestApp::new(6).await;
    let session = app.signup().await;
    let token = access(&session);
    let first = app.ticket(token, "left.txt", 4, StatusCode::OK).await;
    let second = app.ticket(token, "right.txt", 4, StatusCode::OK).await;
    let ready = std::sync::Arc::new(tokio::sync::Barrier::new(2));
    let body = || {
        let ready = ready.clone();
        Body::from_stream(futures_util::stream::once(async move {
            ready.wait().await;
            Ok::<_, std::io::Error>(Bytes::from_static(b"book"))
        }))
    };
    let (left, right) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(
            app.upload_body(s(&first["uploadUrl"]), None, body()),
            app.upload_body(s(&second["uploadUrl"]), None, body())
        )
    })
    .await
    .unwrap();
    let (accepted, rejected) = if left.status() == StatusCode::OK {
        (left, right)
    } else {
        (right, left)
    };
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(
        json_response(rejected, StatusCode::FORBIDDEN).await["error"],
        "Insufficient storage quota"
    );
    assert_eq!(app.object_sizes(), [4]);
    assert_eq!(
        app.storage_stats("/api/storage/quota", token).await["usedBytes"],
        4
    );
}

#[tokio::test]
async fn health_and_authentication_rotate_and_revoke_credentials() {
    let app = TestApp::new(1024).await;
    assert_eq!(
        app.json(StatusCode::OK, "GET", "/health", None, None).await,
        json!({"status":"ok"}),
    );
    let signed = app.signup().await;
    assert_eq!(signed["expires_in"], 3600);
    assert_eq!(signed["token_type"], "bearer");
    let email = s(&signed["user"]["email"]);
    assert_eq!(
        app.request(
            "POST",
            "/auth/v1/signup",
            None,
            Some(json!({"email": email.to_uppercase(), "password": PASSWORD}))
        )
        .await
        .status(),
        StatusCode::CONFLICT,
    );
    assert_eq!(
        app.request(
            "POST",
            PASSWORD_GRANT,
            None,
            Some(json!({"email": email, "password": "wrong"}))
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST,
    );
    let login = app
        .json(
            StatusCode::OK,
            "POST",
            PASSWORD_GRANT,
            None,
            Some(json!({"email": email, "password": PASSWORD})),
        )
        .await;
    assert_eq!(signed["user"], login["user"]);

    let pool = sqlx::AnyPool::connect(&app.db_url).await.unwrap();
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE email = $1")
        .bind(email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$v=19$"));
    let hashes: Vec<String> =
        sqlx::query_scalar("SELECT token_hash FROM refresh_tokens WHERE user_id = $1")
            .bind(s(&signed["user"]["id"]))
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(hashes.len(), 2);
    assert!(hashes
        .iter()
        .all(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())));
    assert!(!hashes.iter().any(|hash| hash == s(&login["refresh_token"])));

    let claims = login["access_token"].as_str().unwrap();
    let mut tampered = claims.to_owned();
    tampered.push('a');
    assert_eq!(
        app.request("GET", "/api/sync?since=0", Some(&tampered), None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let (first, second) = tokio::join!(
        app.request("POST", REFRESH_GRANT, None, refresh_body(&login)),
        app.request("POST", REFRESH_GRANT, None, refresh_body(&login)),
    );
    let (winner, rejected) = if first.status() == StatusCode::OK {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
    let rotated = json_response(winner, StatusCode::OK).await;
    assert_ne!(rotated["refresh_token"], login["refresh_token"]);
    assert_eq!(rotated["user"], login["user"]);
    assert_eq!(
        app.request("POST", "/auth/v1/logout", Some(access(&login)), None)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.request("POST", REFRESH_GRANT, None, refresh_body(&rotated))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let remaining = app
        .json(
            StatusCode::OK,
            "POST",
            REFRESH_GRANT,
            None,
            refresh_body(&signed),
        )
        .await;
    let logout = app
        .app
        .clone()
        .oneshot(
            Request::post("/auth/v1/logout?scope=global")
                .header("Content-Type", "application/json;charset=UTF-8")
                .header("Authorization", format!("Bearer {}", access(&remaining)))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(logout.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        app.request("POST", REFRESH_GRANT, None, refresh_body(&remaining))
            .await
            .status(),
        StatusCode::BAD_REQUEST,
    );
}

#[tokio::test]
async fn pairing_is_confirmed_once_consumed_once_and_expires() {
    let app = TestApp::new(1024).await;
    let user = app.signup().await;
    let begin = || {
        app.json(
            StatusCode::OK,
            "POST",
            "/api/device/pair/start",
            None,
            Some(json!({"device_name": "Reader", "device_model": "Kindle"})),
        )
    };
    let started = begin().await;
    assert_eq!(started["expires_in"], 600);
    let code = s(&started["pair_code"]);
    assert_eq!(code.len(), 9);
    assert_eq!(code.as_bytes()[4], b'-');
    assert!(code.split('-').all(|part| part.len() == 4
        && part
            .bytes()
            .all(|ch| b"0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains(&ch))));
    let poll = || {
        app.request(
            "POST",
            "/api/device/pair/poll",
            None,
            Some(json!({ "poll_token": started["poll_token"] })),
        )
    };
    assert_eq!(
        json_response(poll().await, StatusCode::ACCEPTED).await,
        json!({"status":"pending"})
    );
    let confirm = |token| {
        app.request(
            "POST",
            "/api/device/pair/confirm",
            token,
            Some(json!({"pair_code":code})),
        )
    };
    assert_eq!(confirm(None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_response(confirm(Some(access(&user))).await, StatusCode::OK).await,
        json!({"ok":true})
    );
    assert_eq!(
        confirm(Some(access(&user))).await.status(),
        StatusCode::GONE
    );
    let (first, second) = tokio::join!(poll(), poll());
    let (winner, rejected) = if first.status() == StatusCode::OK {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(rejected.status(), StatusCode::GONE);
    let device = json_response(winner, StatusCode::OK).await;
    assert_eq!(device["user"], user["user"]);
    assert_eq!(
        app.request("POST", REFRESH_GRANT, None, refresh_body(&device))
            .await
            .status(),
        StatusCode::OK
    );
    app.pull(access(&device), "since=0").await;
    assert_eq!(poll().await.status(), StatusCode::GONE);

    let expired = begin().await;
    let pool = sqlx::AnyPool::connect(&app.db_url).await.unwrap();
    sqlx::query("UPDATE device_pairs SET expires_at = 0 WHERE pair_code = $1")
        .bind(s(&expired["pair_code"]))
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        app.request(
            "POST",
            "/api/device/pair/poll",
            None,
            Some(json!({"poll_token":expired["poll_token"]}))
        )
        .await
        .status(),
        StatusCode::GONE
    );
}

#[tokio::test]
async fn sync_validates_queries_and_completes_book_millisecond_pages() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    for query in [
        "",
        "?since=NaN",
        "?since=-1",
        "?since=1.5",
        "?since=1e3",
        "?since=%2B1",
        "?since=9999999999999999999999",
        "?since=0&type=unknown",
        "?since=0&limit=0",
    ] {
        assert_eq!(
            app.request("GET", &format!("/api/sync{query}"), Some(token), None)
                .await
                .status(),
            StatusCode::BAD_REQUEST,
            "{query}"
        );
    }
    assert_eq!(
        app.request("GET", "/api/sync?since=0", None, None)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let empty = app.pull(token, "since=0&type=books").await;
    let dummy = &empty["books"][0];
    assert_eq!(dummy["book_hash"], "00000000000000000000000000000000");
    assert_eq!(dummy["title"], "Dummy Book");
    assert_eq!(dummy["format"], "EPUB");
    assert!(ms(&dummy["deleted_at"]) > 1000);
    assert_eq!(
        app.pull(token, "since=1000&type=books").await["books"],
        json!([])
    );

    let first = app
        .push(
            token,
            json!({"books":[{"book_hash":"a", "updated_at":OLD}]}),
        )
        .await;
    assert!(ms(&first["books"][0]["updated_at"]) > ms(&json!(OLD)));
    let after_dummy = format!("since={}&type=books", ms(&dummy["synced_at"]));
    assert_eq!(app.pull(token, &after_dummy).await["books"], first["books"]);
    let overlap = app
        .push(
            token,
            json!({"books":[
                {"book_hash":"b", "meta_hash":"shared", "user_id":"forged", "synced_at":NEW},
                {"hash":"c", "metaHash":"shared", "updatedAt":0},
            ]}),
        )
        .await;
    assert_eq!(overlap["books"][0]["user_id"], session["user"]["id"]);
    assert_eq!(
        overlap["books"][0]["synced_at"],
        overlap["books"][1]["synced_at"]
    );
    assert_ne!(overlap["books"][0]["synced_at"], NEW);
    let last = app.push(token, json!({"books":[{"book_hash":"d"}]})).await;
    let page = app.pull(token, "since=0&type=books&limit=2").await;
    let books = page["books"].as_array().unwrap();
    assert_eq!(
        books
            .iter()
            .map(|row| s(&row["book_hash"]))
            .collect::<Vec<_>>(),
        ["a", "b", "c"]
    );
    assert_eq!(
        app.pull(
            token,
            &format!("since={}&type=books&limit=2", ms(&books[2]["synced_at"]))
        )
        .await["books"],
        last["books"]
    );
    let filtered = app
        .pull(token, "since=0&type=books&book=a&meta_hash=shared&limit=2")
        .await;
    assert_eq!(filtered["books"], page["books"]);
    assert_eq!(
        app.pull(token, "since=0&type=books&book=absent").await["books"],
        json!([])
    );
    let other = app.signup().await;
    let other_books = app.pull(access(&other), "since=1000").await;
    assert_eq!(other_books["books"], json!([]));
}

#[tokio::test]
async fn books_merge_fields_independently_and_configs_update_book_progress() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    let first = app
        .push(
            token,
            json!({"books":[{
                "book_hash":"a", "title":"first", "author":"author", "format":"EPUB",
                "progress":[1,10], "reading_status":"reading", "reading_status_updated_at":NEXT,
                "cover_hash":"cover1", "cover_updated_at":NEXT,
                "metadata":"{\"description\":\"keep\"}", "metadata_updated_at":NEXT,
                "group_id":"group1", "group_name":"shelf", "group_updated_at":NEXT
            }]}),
        )
        .await;
    let original = &first["books"][0];
    let updated = app
        .push(
            token,
            json!({"books":[{
                "book_hash":"a", "title":"client title", "author":"client author", "format":"TXT",
                "updated_at":original["updated_at"], "progress":[9,10],
                "reading_status":"finished", "reading_status_updated_at":NEXT,
                "cover_hash":"cover2", "cover_updated_at":NEXT,
                "metadata":null, "metadata_updated_at":NEXT,
                "group_id":null, "group_name":null, "group_updated_at":NEXT
            }]}),
        )
        .await;
    let result = &updated["books"][0];
    assert_eq!(result["progress"], json!([1, 10]));
    assert_eq!(result["format"], "EPUB");
    assert_eq!(result["reading_status"], "finished");
    assert_eq!(result["cover_hash"], "cover2");
    assert_eq!(result["group_id"], "group1");
    assert_eq!(result["title"], "first");
    assert_eq!(result["updated_at"], original["updated_at"]);
    assert!(ms(&result["synced_at"]) > ms(&original["synced_at"]));
    assert_eq!(
        app.pull(
            token,
            &format!("since={}&type=books", ms(&original["synced_at"]))
        )
        .await["books"][0],
        *result
    );

    let second = app
        .push(
            token,
            json!({
                "books":[{
                    "book_hash":"a", "title":"replacement", "author":"new author",
                    "updated_at":NEXT, "reading_status_updated_at":OLD, "cover_updated_at":OLD,
                    "metadata":null, "metadata_updated_at":NEXT,
                    "group_id":null, "group_name":null, "group_updated_at":NEW
                }],
                "configs":[{
                    "bookHash":"a", "progress":[7,10], "xpointer":"/body/p.4",
                    "viewSettings":{"margin":4}
                }]
            }),
        )
        .await;
    assert_eq!(second["books"][0]["title"], "replacement");
    assert_eq!(second["books"][0]["metadata"], original["metadata"]);
    assert_eq!(second["books"][0]["reading_status"], "finished");
    assert_eq!(second["books"][0]["cover_hash"], "cover2");
    assert_eq!(second["books"][0]["group_id"], Value::Null);
    assert_eq!(second["configs"][0]["progress"], "[7,10]");
    assert_eq!(second["configs"][0]["view_settings"], "{\"margin\":4}");

    let config = app
        .push(
            token,
            json!({"configs":[{
                "book_hash":"a", "progress":"[8, 10]", "xpointer":"/body/p.5", "updated_at":NEW
            }]}),
        )
        .await;
    assert_eq!(config["configs"][0]["updated_at"], NEW);
    let book = app.pull(token, "since=0&type=books").await;
    assert_eq!(book["books"][0]["progress"], json!([8, 10]));
    assert_eq!(book["books"][0]["updated_at"], NEW);
    let stale = app
        .push(
            token,
            json!({"configs":[{
                "book_hash":"a", "progress":"[1,10]", "xpointer":"wrong", "updated_at":NEW
            }]}),
        )
        .await;
    assert_eq!(stale["configs"][0], config["configs"][0]);
}

#[tokio::test]
async fn note_tombstones_deduplicate_and_deleted_rows_are_incremental() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    app.push(token, json!({
        "notes":[
            {"book_hash":"a","meta_hash":"shared","id":"note-1","type":"annotation","note":"original"},
            {"book_hash":"b","meta_hash":"shared","id":"note-1","type":"annotation","note":"duplicate"}
        ],
        "configs":[{"book_hash":"a","meta_hash":"shared","updated_at":OLD,"xpointer":"/original"}],
        "books":[{"book_hash":"a","title":"old"}]
    })).await;
    let changed = app.push(token, json!({
        "notes":[
            {"book_hash":"a","meta_hash":"shared","id":"note-1","type":"annotation","note":"live","updated_at":NEXT},
            {"book_hash":"b","meta_hash":"shared","id":"note-1","type":"annotation","updated_at":OLD,"deleted_at":NEXT},
            {"book_hash":"b","meta_hash":"shared","id":"note-1","type":"annotation","note":"stale","updated_at":NEXT}
        ],
        "configs":[{"book_hash":"a","meta_hash":"shared","updated_at":OLD,"deleted_at":NEXT}],
        "books":[{"book_hash":"a","title":"deleted","updated_at":OLD,"deleted_at":NEXT}]
    })).await;
    assert_eq!(changed["books"][0]["deleted_at"], NEXT);
    assert_eq!(changed["notes"][1]["deleted_at"], NEXT);
    assert_eq!(changed["notes"][2], changed["notes"][1]);
    let pulled = app
        .pull(
            token,
            &format!("since={}&meta_hash=shared&limit=1", ms(&json!(OLD))),
        )
        .await;
    assert_eq!(pulled["notes"].as_array().unwrap().len(), 1);
    assert_eq!(pulled["notes"][0]["book_hash"], "b");
    assert_eq!(pulled["notes"][0]["deleted_at"], NEXT);
    assert_eq!(pulled["configs"][0]["deleted_at"], NEXT);
    let restored = app
        .push(
            token,
            json!({"books":[{"book_hash":"a","updated_at":NEW,"deleted_at":null}]}),
        )
        .await;
    assert_eq!(restored["books"][0]["deleted_at"], Value::Null);
}

#[tokio::test]
async fn sync_rejects_invalid_field_types_before_applying_a_batch() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    for invalid in [
        json!({"books":[{"book_hash":"invalid","tags":[1]}]}),
        json!({"configs":[{"book_hash":"invalid","xpointer":[]}]}),
        json!({"notes":[{"book_hash":"invalid","id":"note","page":-1}]}),
        json!({"statBooks":[{"book_hash":"invalid","read_count":"unknown"}]}),
    ] {
        let mut batch = invalid;
        batch
            .as_object_mut()
            .unwrap()
            .entry("books")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .insert(0, json!({"book_hash":"valid","title":"Valid"}));
        assert_eq!(
            app.request("POST", "/api/sync", Some(token), Some(batch))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let pulled = app.pull(token, "since=0").await;
    assert_eq!(
        pulled["books"][0]["book_hash"],
        "00000000000000000000000000000000"
    );
    assert_eq!(pulled["configs"], json!([]));
    assert_eq!(pulled["notes"], json!([]));
}

#[tokio::test]
async fn sync_preserves_storage_upload_timestamp_and_disregards_non_page_progress() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    let created = app
        .push(
            token,
            json!({"books":[{"book_hash":"a","title":"Book","uploadedAt":NEW}]}),
        )
        .await;
    assert!(created["books"][0].get("uploaded_at").is_none());
    let ticket = app
        .json(
            StatusCode::OK,
            "POST",
            "/api/storage/upload",
            Some(token),
            Some(json!({"bookHash":"a","fileName":"book.epub","fileSize":4})),
        )
        .await;
    assert_eq!(
        app.upload_bytes(s(&ticket["uploadUrl"]), b"book")
            .await
            .status(),
        StatusCode::OK
    );
    let uploaded = app.pull(token, "since=0&type=books").await["books"][0]["uploaded_at"].clone();
    assert!(uploaded.is_string());
    let updated = app
        .push(token, json!({"books":[{"book_hash":"a","title":"Updated","uploadedAt":NEW,"updated_at":NEW}]}))
        .await;
    assert_eq!(updated["books"][0]["uploaded_at"], uploaded);
    app.push(
        token,
        json!({"configs":[{"book_hash":"a","progress":"[1.5, 10]","updated_at":NEW}]}),
    )
    .await;
    let book = &app.pull(token, "since=0&type=books").await["books"][0];
    assert!(book.get("progress").is_none());
    assert_eq!(book["uploaded_at"], uploaded);
}

#[tokio::test]
async fn stats_keep_longer_duration_and_complete_boundary_pages() {
    let app = TestApp::new(1024).await;
    let session = app.signup().await;
    let token = access(&session);
    let page = |book, number, seconds| {
        json!({
            "book_hash":book, "page":number, "start_time":1570000000u64,
            "duration":seconds, "total_pages":100, "updated_at":NEW
        })
    };
    assert_eq!(
        app.push(
            token,
            json!({
                "statBooks":[{"book_hash":"a","title":"Title","authors":"Author"}],
                "statPages":[page("a", 1, 10), page("a", 2, 20), page("b", 2, 20)]
            })
        )
        .await,
        json!({"books":[],"configs":[],"notes":[]})
    );

    let first = app.pull(token, "type=stats&since=0&book=a&limit=1").await;
    let rows = first["statPages"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["book_hash"] == "a"));
    assert!(rows.iter().all(|row| row["updated_at"] != NEW));
    assert_eq!(first["statBooks"][0]["title"], "Title");
    assert_eq!(rows[0]["updated_at_ms"], ms(&rows[0]["updated_at"]));
    let cursor = ms(&rows[0]["updated_at"]);
    app.push(
        token,
        json!({"statPages":[page("a", 1, 10), page("a", 2, 19)]}),
    )
    .await;
    let query = format!("type=stats&since={cursor}&limit=1");
    assert_eq!(app.pull(token, &query).await["statPages"], json!([]));
    app.push(token, json!({"statPages":[page("a", 1, 11)]}))
        .await;
    assert_eq!(
        app.pull(token, &query).await["statPages"][0]["duration"],
        11
    );
}

#[tokio::test]
async fn storage_stats_count_committed_files_per_account() {
    const STATS: &str = "/api/storage/stats";
    let app = TestApp::new(10).await;
    let session = app.signup().await;
    let other = app.signup().await;
    let token = access(&session);
    let stats = |token| app.json(StatusCode::OK, "GET", STATS, Some(token), None);
    let empty = json!({"usedBytes": 0, "quotaBytes": 10, "fileCount": 0});

    assert_eq!(
        app.request("GET", STATS, None, None).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(stats(token).await, empty);

    let upload = |name, size| {
        app.json(
            StatusCode::OK,
            "POST",
            "/api/storage/upload",
            Some(token),
            Some(json!({"fileName": name, "fileSize": size})),
        )
    };
    let ticket = upload("first.txt", 4).await;
    assert_eq!(stats(token).await, empty);
    for (ticket, bytes) in [
        (ticket, &b"book"[..]),
        (upload("second.txt", 2).await, &b"ok"[..]),
        (upload("second.txt", 3).await, &b"new"[..]),
    ] {
        assert_eq!(
            app.upload_bytes(s(&ticket["uploadUrl"]), bytes)
                .await
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        stats(token).await,
        json!({"usedBytes": 7, "quotaBytes": 10, "fileCount": 2})
    );
    assert_eq!(stats(access(&other)).await, empty);

    let key = format!("{}/first.txt", s(&session["user"]["id"]));
    let delete =
        Url::parse_with_params(&format!("{ORIGIN}/api/storage/delete"), [("fileKey", key)])
            .unwrap();
    assert_eq!(
        app.request("DELETE", delete.as_str(), Some(token), None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        stats(token).await,
        json!({"usedBytes": 3, "quotaBytes": 10, "fileCount": 1})
    );
}

#[tokio::test]
async fn storage_tickets_transfer_bytes_and_enforce_quota_and_owner() {
    let app = TestApp::new(6).await;
    let session = app.signup().await;
    let token = access(&session);
    let other_session = app.signup().await;
    let other = access(&other_session);
    let request_upload =
        |file: &str, size| Some(json!({"fileName": file, "fileSize": size, "bookHash": "abc"}));
    let signature = |name, size| {
        app.json(
            StatusCode::OK,
            "POST",
            "/api/storage/upload",
            Some(token),
            request_upload(name, size),
        )
    };
    let ttl_path = "Readest/Books/abc/abc.epub";
    assert_eq!(
        app.request(
            "POST",
            "/api/storage/upload",
            Some(token),
            request_upload("../other", 1)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    app.push(
        token,
        json!({"books":[{"book_hash":"abc","title":"Example"}]}),
    )
    .await;

    let ticket = signature("book.epub", 4).await;
    let parallel = signature("Readest/Books/abc/other.epub", 4).await;
    let upload_url = s(&ticket["uploadUrl"]);
    assert_eq!(
        ticket["fileKey"],
        format!("{}/{ttl_path}", s(&session["user"]["id"]))
    );
    assert_eq!(ticket["usage"], 4);
    assert_eq!(ticket["quota"], 6);
    assert_eq!(
        app.upload_bytes(&format!("{upload_url}x"), b"1234")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.upload_bytes(upload_url, b"123").await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.upload_bytes(upload_url, b"12345").await.status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.upload_bytes(upload_url, b"book").await.status(),
        StatusCode::OK
    );
    let quota = json_response(
        app.upload_bytes(s(&parallel["uploadUrl"]), b"more").await,
        StatusCode::FORBIDDEN,
    )
    .await;
    assert_eq!(quota["error"], "Insufficient storage quota");
    let quota = app
        .json(
            StatusCode::FORBIDDEN,
            "POST",
            "/api/storage/upload",
            Some(token),
            request_upload("Readest/Books/abc/new.epub", 3),
        )
        .await;
    assert_eq!(quota["error"], "Insufficient storage quota");

    let listed = app
        .json(
            StatusCode::OK,
            "GET",
            "/api/storage/list?bookHash=abc&page=1&pageSize=1",
            Some(token),
            None,
        )
        .await;
    assert_eq!(listed["totalPages"], 1);
    assert_eq!(listed["files"][0]["file_key"], ticket["fileKey"]);
    assert_eq!(listed["files"][0]["file_size"], 4);
    let books = app.pull(token, "since=0&type=books").await;
    assert_eq!(
        books["books"][0]["uploaded_at"],
        listed["files"][0]["updated_at"]
    );
    let key = s(&ticket["fileKey"]);
    let url = Url::parse_with_params(
        &format!("{ORIGIN}/api/storage/download"),
        [("fileKey", key)],
    )
    .unwrap();
    let download = app
        .json(StatusCode::OK, "GET", url.as_str(), Some(token), None)
        .await;
    assert_eq!(
        app.request("GET", url.as_str(), Some(other), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let batch = app
        .json(
            StatusCode::OK,
            "POST",
            "/api/storage/download",
            Some(token),
            Some(json!({"fileKeys":[key, "missing"]})),
        )
        .await;
    assert_eq!(batch["downloadUrls"].as_object().unwrap().len(), 1);
    assert!(batch["downloadUrls"][key].is_string());
    let url = s(&download["downloadUrl"]);
    assert_eq!(
        app.request(
            "GET",
            &upload_url.replace("/direct/upload", "/direct/download"),
            None,
            None
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let data = app.request("GET", url, None, None).await;
    assert_eq!(data.status(), StatusCode::OK);
    assert_eq!(data.headers()["content-length"], "4");
    assert_eq!(
        &to_bytes(data.into_body(), 1024).await.unwrap()[..],
        b"book"
    );

    let delete =
        Url::parse_with_params(&format!("{ORIGIN}/api/storage/delete"), [("fileKey", key)])
            .unwrap();
    assert_eq!(
        app.request("DELETE", delete.as_str(), Some(other), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.request("DELETE", delete.as_str(), Some(token), None)
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.request("GET", url, None, None).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.pull(token, "since=0&type=books").await["books"],
        books["books"]
    );

    let left = signature("Readest/Books/abc/left.epub", 4).await;
    let right = signature("Readest/Books/abc/right.epub", 4).await;
    let (a, b) = tokio::join!(
        app.upload_bytes(s(&left["uploadUrl"]), b"left"),
        app.upload_bytes(s(&right["uploadUrl"]), b"rght"),
    );
    let mut statuses = [a.status(), b.status()];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::FORBIDDEN]);
}

const ZLIB: &str = "/api/zlibrary/entries";

fn zlib_config(entries: &[String]) -> ZLibraryConfig {
    ZLibraryConfig {
        entries: Some(entries.to_vec()),
        ..ZLibraryConfig::default()
    }
}

#[tokio::test]
async fn zlibrary_default_entries_without_auth_or_probe() {
    let t = TestApp::with_zlibrary(ZLibraryConfig {
        probe: false,
        ..ZLibraryConfig::default()
    })
    .await;
    let response = t.request("GET", ZLIB, None, None).await;
    assert_eq!(response.headers()["cache-control"], "public, max-age=300");
    let body = json_response(response, StatusCode::OK).await;
    assert_eq!(body["source"], "default");
    assert_eq!(body["ttl_seconds"], 300);
    DateTime::parse_from_rfc3339(s(&body["updated_at"])).unwrap();
    let entries = body["entries"].as_array().unwrap();
    let urls: Vec<_> = entries.iter().map(|e| s(&e["url"])).collect();
    assert_eq!(
        urls,
        [
            "https://z-library.sk",
            "https://z-lib.gd",
            "https://z-lib.fm",
            "https://singlelogin.re"
        ]
    );
    for entry in entries {
        assert_eq!(entry["status"], "unknown");
        assert!(entry["latency_ms"].is_null() && entry["checked_at"].is_null());
        assert!(!s(&entry["id"]).is_empty() && !s(&entry["name"]).is_empty());
    }
    assert_eq!(entries[0]["id"], "z-library-sk");
}

#[tokio::test]
async fn zlibrary_config_override_and_origin_normalization() {
    let t = TestApp::with_zlibrary(ZLibraryConfig {
        probe: false,
        ttl: Duration::from_secs(60),
        ..zlib_config(&[
            "Mirror=https://a.test/login?x=1".into(),
            "https://a.test/other".into(),
            "http://b.test:8080/path".into(),
        ])
    })
    .await;
    let response = t.request("GET", ZLIB, None, None).await;
    assert_eq!(response.headers()["cache-control"], "public, max-age=60");
    let body = json_response(response, StatusCode::OK).await;
    assert_eq!(body["source"], "config");
    assert_eq!(body["ttl_seconds"], 60);
    let view: Vec<_> = body["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (s(&e["id"]), s(&e["name"]), s(&e["url"])))
        .collect();
    assert_eq!(
        view,
        [
            ("a-test", "Mirror", "https://a.test"),
            ("b-test-8080", "b.test:8080", "http://b.test:8080"),
        ]
    );
}

#[tokio::test]
async fn zlibrary_invalid_config_fails_router_startup() {
    let dir = tempfile::tempdir().unwrap();
    for bad in ["ftp://a.test", "not a url", "https://"] {
        let result = router(Config {
            database_url: format!("sqlite://{}?mode=rwc", dir.path().join("bad.db").display()),
            public_origin: ORIGIN.into(),
            object_root: dir.path().join("objects"),
            quota_bytes: DEFAULT_QUOTA_BYTES,
            jwt_secret: vec![11; 32],
            storage_secret: vec![22; 32],
            upload_timeouts: UploadTimeouts::default(),
            zlibrary: zlib_config(&[bad.into()]),
        })
        .await;
        assert!(result.is_err(), "{bad} should be rejected");
    }
}

#[tokio::test]
async fn zlibrary_probe_orders_and_caches() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let online = listener.local_addr().unwrap().port();
    let offline = {
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        closed.local_addr().unwrap().port()
    };
    let t = TestApp::with_zlibrary(zlib_config(&[
        format!("Dead=http://127.0.0.1:{offline}"),
        format!("Live=http://127.0.0.1:{online}"),
    ]))
    .await;
    let first = t.json(StatusCode::OK, "GET", ZLIB, None, None).await;
    let view: Vec<_> = first["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (s(&e["name"]), s(&e["status"])))
        .collect();
    assert_eq!(view, [("Live", "online"), ("Dead", "offline")]);
    assert!(first["entries"][0]["latency_ms"].is_u64());
    assert!(first["entries"][1]["latency_ms"].is_null());
    DateTime::parse_from_rfc3339(s(&first["entries"][0]["checked_at"])).unwrap();

    drop(listener);
    let second = t.json(StatusCode::OK, "GET", ZLIB, None, None).await;
    assert_eq!(second["entries"][0]["status"], "online");
    assert_eq!(
        first["entries"][0]["checked_at"],
        second["entries"][0]["checked_at"]
    );
    assert_eq!(first["updated_at"], second["updated_at"]);
}
