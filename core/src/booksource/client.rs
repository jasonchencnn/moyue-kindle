//! Synchronous client for the Moyue Cloud BookSource API (v1).
//!
//! All 7 endpoints build [`HttpRequest`]s and delegate I/O to an injected [`HttpTransport`],
//! keeping this module platform-independent and free of network or global state.

use std::fmt;

use serde::de::DeserializeOwned;

use crate::booksource::model::{
    is_epub_response, validate_device_id, ApiErrorResponse, BookSourceConfig, BookSourceError,
    BookTocRequest, BookTocResponse, BuildEpubRequest, BuildEpubTask, CheckUpdateBook,
    CheckUpdatesRequest, CheckUpdatesResponse, RegisterDeviceRequest, RegisterDeviceResponse,
    SearchResponse, SourceRuleResponse, SourcesResponse, USER_AGENT,
};
use crate::sync::transport::{HttpRequest, HttpResponse, HttpTransport};

const JSON_CONTENT_TYPE: &str = "application/json";
const EPUB_ACCEPT: &str = "application/epub+zip, */*";

/// Parse the delta-seconds form of `Retry-After`; HTTP-date values yield `None`.
pub fn parse_retry_after(value: &str) -> Option<u64> {
    value.trim().parse::<u64>().ok()
}

/// Synchronous Moyue Cloud BookSource client backed by an injected [`HttpTransport`].
pub struct BookSourceClient<T: HttpTransport> {
    config: BookSourceConfig,
    transport: T,
}

impl<T: HttpTransport + Clone> Clone for BookSourceClient<T> {
    fn clone(&self) -> Self {
        Self {
            config: self.config.clone(),
            transport: self.transport.clone(),
        }
    }
}

impl<T: HttpTransport> fmt::Debug for BookSourceClient<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BookSourceClient")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl<T: HttpTransport> BookSourceClient<T> {
    /// Create a new client around `config` and `transport`.
    pub fn new(config: BookSourceConfig, transport: T) -> Self {
        Self { config, transport }
    }

    /// Borrow the active configuration.
    pub fn config(&self) -> &BookSourceConfig {
        &self.config
    }

    /// Update the bearer token after device registration.
    pub fn set_device_token(&mut self, token: impl Into<String>) {
        let token = token.into();
        self.config.device_token = (!token.trim().is_empty()).then_some(token);
    }

    /// Borrow the underlying transport (useful for inspecting mocks in tests).
    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// 1. `POST /api/v1/device/register` — register a device or refresh its pairing code.
    ///
    /// Initial registration does not require a bearer token. When `config.device_token` is set,
    /// `Authorization: Bearer <device_token>` is sent so the server refreshes `pair_code` while
    /// keeping `device_token` unchanged.
    pub fn register_device(
        &self,
        device_name: &str,
    ) -> Result<RegisterDeviceResponse, BookSourceError> {
        let device_id = self.require_device_id()?;
        let url = self.config.register_url()?;
        let payload = RegisterDeviceRequest {
            device_id: device_id.to_string(),
            device_name: device_name.to_string(),
        };
        let body =
            serde_json::to_vec(&payload).map_err(|e| BookSourceError::JsonParse(e.to_string()))?;

        let mut req = HttpRequest::new("POST", url)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", JSON_CONTENT_TYPE)
            .with_header("Content-Type", JSON_CONTENT_TYPE)
            .with_header("X-Device-Id", device_id)
            .with_body(body);
        if let Some(token) = self.config.token() {
            req = req.with_header("Authorization", format!("Bearer {token}"));
        }

        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 2. `GET /api/v1/sources` — list configured book sources and explore categories.
    pub fn list_sources(&self) -> Result<SourcesResponse, BookSourceError> {
        let url = self.config.sources_url()?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 2b. `GET /api/v1/source-rule` — fetch the full Legado rule JSON for one book source.
    pub fn get_source_rule(&self, source_url: &str) -> Result<serde_json::Value, BookSourceError> {
        let url = self.config.source_rule_url(source_url)?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        let parsed: SourceRuleResponse = parse_json_response(&response, &[200])?;
        Ok(parsed.source)
    }

    /// 3. `GET /api/v1/search` — aggregated search across all enabled sources or one `source_url`.
    pub fn search(
        &self,
        query: &str,
        source_url: Option<&str>,
        page: u32,
    ) -> Result<SearchResponse, BookSourceError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(BookSourceError::BadRequest(
                "search query must not be empty".to_string(),
            ));
        }
        let url = self.config.search_url(query, source_url, page)?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 3b. `GET /api/v1/search` — aggregated search across all enabled sources (when `source_urls`
    /// is empty) or restricted to the deduplicated list of `source_urls`.
    pub fn search_in_sources(
        &self,
        query: &str,
        source_urls: &[String],
        page: u32,
    ) -> Result<SearchResponse, BookSourceError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(BookSourceError::BadRequest(
                "search query must not be empty".to_string(),
            ));
        }
        let url = self.config.search_urls_url(query, source_urls, page)?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 4. `GET /api/v1/explore` — fetch one explore category page from a book source.
    pub fn explore(
        &self,
        source_url: &str,
        explore_url: &str,
        page: u32,
    ) -> Result<SearchResponse, BookSourceError> {
        let source_url = source_url.trim();
        let explore_url = explore_url.trim();
        if source_url.is_empty() || explore_url.is_empty() {
            return Err(BookSourceError::BadRequest(
                "source_url and explore_url must not be empty".to_string(),
            ));
        }
        let url = self.config.explore_url(source_url, explore_url, page)?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 5. `POST /api/v1/book/toc` — fetch book detail metadata and table of contents.
    pub fn get_book_toc(
        &self,
        source_url: &str,
        book_url: &str,
    ) -> Result<BookTocResponse, BookSourceError> {
        let source_url = source_url.trim();
        let book_url = book_url.trim();
        if source_url.is_empty() || book_url.is_empty() {
            return Err(BookSourceError::BadRequest(
                "source_url and book_url must not be empty".to_string(),
            ));
        }
        let url = self.config.book_toc_url()?;
        let payload = BookTocRequest {
            source_url: source_url.to_string(),
            book_url: book_url.to_string(),
        };
        let req = self.authed_post_json(&url, &payload)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 6a. `POST /api/v1/book/build-epub` — start an asynchronous EPUB build task.
    pub fn start_build_epub(
        &self,
        request: &BuildEpubRequest,
    ) -> Result<BuildEpubTask, BookSourceError> {
        if request.source_url.trim().is_empty() || request.book_url.trim().is_empty() {
            return Err(BookSourceError::BadRequest(
                "source_url and book_url must not be empty".to_string(),
            ));
        }
        let url = self.config.build_epub_url()?;
        let req = self.authed_post_json(&url, request)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200, 202])
    }

    /// 6b. `GET /api/v1/book/build-epub/{task_id}` — poll the status of an EPUB build task.
    pub fn get_build_epub_status(&self, task_id: &str) -> Result<BuildEpubTask, BookSourceError> {
        let url = self.config.build_epub_status_url(task_id)?;
        let req = self.authed_get(&url)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    /// 6c. `GET /api/v1/book/epub/{task_id}` — download the built EPUB binary into memory.
    ///
    /// For Kindle devices, prefer streaming directly to disk via
    /// `aristotle_net::booksource::download_epub`.
    pub fn download_epub_bytes(&self, task_id: &str) -> Result<Vec<u8>, BookSourceError> {
        let url = self.config.epub_download_url(task_id)?;
        let (device_id, token) = self.require_auth()?;
        let req = HttpRequest::new("GET", url)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", EPUB_ACCEPT)
            .with_header("X-Device-Id", device_id)
            .with_header("Authorization", format!("Bearer {token}"));
        let response = self.transport.send(req)?;
        if response.status != 200 {
            return Err(response_error(&response));
        }
        let content_length = response_header(&response, "content-length")
            .map(str::trim)
            .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| {
                BookSourceError::BuildFailed("EPUB response requires a valid Content-Length".into())
            })?;
        if response.body.len() != content_length {
            return Err(BookSourceError::BuildFailed(
                "EPUB response body length does not match Content-Length".into(),
            ));
        }
        if !is_epub_response(response_header(&response, "content-type"), &response.body) {
            return Err(BookSourceError::BuildFailed(
                "server returned an empty or invalid EPUB stream".into(),
            ));
        }
        Ok(response.body)
    }

    /// 7. `POST /api/v1/book/check-updates` — check cached serial books for newly released chapters.
    pub fn check_updates(
        &self,
        books: &[CheckUpdateBook],
    ) -> Result<CheckUpdatesResponse, BookSourceError> {
        let url = self.config.check_updates_url()?;
        let payload = CheckUpdatesRequest {
            books: books.to_vec(),
        };
        let req = self.authed_post_json(&url, &payload)?;
        let response = self.transport.send(req)?;
        parse_json_response(&response, &[200])
    }

    fn require_device_id(&self) -> Result<&str, BookSourceError> {
        validate_device_id(&self.config.device_id)
    }

    fn require_auth(&self) -> Result<(&str, &str), BookSourceError> {
        let device_id = self.require_device_id()?;
        let token = self.config.token().ok_or_else(|| {
            BookSourceError::Auth("device_token is missing; register device first".to_string())
        })?;
        Ok((device_id, token))
    }

    fn authed_get(&self, url: &str) -> Result<HttpRequest, BookSourceError> {
        let (device_id, token) = self.require_auth()?;
        Ok(HttpRequest::new("GET", url)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", JSON_CONTENT_TYPE)
            .with_header("X-Device-Id", device_id)
            .with_header("Authorization", format!("Bearer {token}")))
    }

    fn authed_post_json<B: serde::Serialize>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<HttpRequest, BookSourceError> {
        let (device_id, token) = self.require_auth()?;
        let bytes =
            serde_json::to_vec(body).map_err(|e| BookSourceError::JsonParse(e.to_string()))?;
        Ok(HttpRequest::new("POST", url)
            .with_header("User-Agent", USER_AGENT)
            .with_header("Accept", JSON_CONTENT_TYPE)
            .with_header("Content-Type", JSON_CONTENT_TYPE)
            .with_header("X-Device-Id", device_id)
            .with_header("Authorization", format!("Bearer {token}")))
        .map(|req| req.with_body(bytes))
    }
}

fn response_header<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn retry_after(response: &HttpResponse) -> Option<u64> {
    response_header(response, "retry-after").and_then(parse_retry_after)
}

fn response_error(response: &HttpResponse) -> BookSourceError {
    BookSourceError::from_http_response(response.status, &response.body, retry_after(response))
}

fn parse_json_response<T: DeserializeOwned>(
    response: &HttpResponse,
    ok_statuses: &[u16],
) -> Result<T, BookSourceError> {
    if !ok_statuses.contains(&response.status) {
        return Err(response_error(response));
    }
    if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&response.body) {
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(false) {
            let api_err =
                serde_json::from_value::<ApiErrorResponse>(value).unwrap_or(ApiErrorResponse {
                    ok: false,
                    code: String::new(),
                    message: "request returned ok=false".to_string(),
                });
            return Err(BookSourceError::from_api_error(
                response.status,
                &api_err,
                retry_after(response),
            ));
        }
    }
    serde_json::from_slice(&response.body).map_err(|e| BookSourceError::JsonParse(e.to_string()))
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;
    use crate::booksource::model::BuildTaskStatus;
    use crate::sync::transport::TransportError;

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
                .expect("unexpected extra request in MockTransport")
        }
    }

    fn header<'a>(req: &'a HttpRequest, name: &str) -> Option<&'a str> {
        req.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    fn authed_config() -> BookSourceConfig {
        BookSourceConfig::new(
            "https://me.chen-cn.top:8443/moyue/sources",
            "0123456789ABCDEF0123456789ABCDEF",
            Some("tok_live_123".to_string()),
        )
    }

    #[test]
    fn invalid_device_ids_are_rejected_before_registration_or_authentication() {
        for id in [
            "",
            "0123456789ABCDEF0123456789ABCDE",
            "0123456789ABCDEF0123456789ABCDEF0",
            "0123456789abcdef0123456789abcdef",
            "0123456789ABCDEG0123456789ABCDEF",
            "0123456789ABCDEF0123456789ABCDé",
            "0123456789ABCDEF0123456789ABCDEF ",
        ] {
            let mut config = authed_config();
            config.device_id = id.into();
            let client = BookSourceClient::new(config, MockTransport::new(vec![]));
            assert!(matches!(
                client.register_device("Kindle"),
                Err(BookSourceError::Config(_))
            ));
            assert!(matches!(
                client.list_sources(),
                Err(BookSourceError::Config(_))
            ));
            assert!(client.transport().recorded().is_empty());
        }
    }

    #[test]
    fn register_poll_and_submit_only_accept_their_contract_statuses() {
        let registration = r#"{"ok":true,"device_id":"0123456789ABCDEF0123456789ABCDEF","device_token":"test","pair_code":"ABC123","pair_expires_at":1,"manage_url":"https://example.com/manage"}"#;
        let task = r#"{"ok":true,"task_id":"task","status":"pending","total_chapters":1,"done_chapters":0,"source_book_key":"book"}"#;
        let request = BuildEpubRequest {
            source_url: "https://example.com".into(),
            book_url: "https://example.com/book".into(),
            name: "Book".into(),
            author: "Author".into(),
            start_chapter: 0,
            end_chapter: None,
        };
        for status in [200, 201, 202, 204, 206] {
            let client = BookSourceClient::new(
                authed_config(),
                MockTransport::new(vec![
                    Ok(HttpResponse::new(status, registration.as_bytes())),
                    Ok(HttpResponse::new(status, task.as_bytes())),
                    Ok(HttpResponse::new(status, task.as_bytes())),
                ]),
            );
            assert_eq!(client.register_device("Kindle").is_ok(), status == 200);
            assert_eq!(client.get_build_epub_status("task").is_ok(), status == 200);
            assert_eq!(
                client.start_build_epub(&request).is_ok(),
                matches!(status, 200 | 202)
            );
        }
    }

    #[test]
    fn epub_download_validates_the_body_and_preserves_api_errors() {
        let cases: [(u16, &str, &[u8]); 7] = [
            (200, "application/octet-stream", b"PK\x03\x04book"),
            (200, "Application/EPUB+ZIP; version=3", b"book"),
            (200, "text/html", b"<!doctype html>"),
            (200, "application/epub+zip", br#" {"ok":false}"#),
            (200, "application/epub+zip", b""),
            (
                401,
                "application/json",
                br#"{"code":"UNAUTHORIZED","message":"token expired"}"#,
            ),
            (
                500,
                "application/json",
                br#"{"code":"BUILD_FAILED","message":"chapter missing"}"#,
            ),
        ];
        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(
                cases
                    .into_iter()
                    .map(|(status, mime, bytes)| {
                        let mut response =
                            HttpResponse::new(status, bytes).with_header("Content-Type", mime);
                        if status == 200 {
                            response =
                                response.with_header("Content-Length", bytes.len().to_string());
                        }
                        Ok(response)
                    })
                    .collect(),
            ),
        );
        assert_eq!(
            client.download_epub_bytes("task").unwrap(),
            b"PK\x03\x04book"
        );
        assert_eq!(client.download_epub_bytes("task").unwrap(), b"book");
        for _ in 0..3 {
            assert!(matches!(
                client.download_epub_bytes("task"),
                Err(BookSourceError::BuildFailed(_))
            ));
        }
        assert_eq!(
            client.download_epub_bytes("task"),
            Err(BookSourceError::Auth("token expired".into()))
        );
        assert_eq!(
            client.download_epub_bytes("task"),
            Err(BookSourceError::BuildFailed("chapter missing".into()))
        );
    }

    #[test]
    fn epub_download_rejects_missing_invalid_and_mismatched_content_length() {
        for content_length in [None, Some("invalid"), Some("+8"), Some("7"), Some("9")] {
            let mut response = HttpResponse::new(200, b"PK\x03\x04book")
                .with_header("Content-Type", "application/epub+zip");
            if let Some(value) = content_length {
                response = response.with_header("Content-Length", value);
            }
            let client =
                BookSourceClient::new(authed_config(), MockTransport::new(vec![Ok(response)]));
            assert!(
                matches!(
                    client.download_epub_bytes("task"),
                    Err(BookSourceError::BuildFailed(message)) if message.contains("Content-Length")
                ),
                "Content-Length: {content_length:?}"
            );
        }
    }

    #[test]
    fn register_device_initial_and_returning() {
        let initial_body = r#"{
            "ok": true,
            "device_id": "0123456789ABCDEF0123456789ABCDEF",
            "device_token": "tok_new_001",
            "pair_code": "A1B2C3",
            "pair_expires_at": 1796190000,
            "manage_url": "https://me.chen-cn.top:8443/moyue/sources/manage?code=A1B2C3"
        }"#;
        let refresh_body = r#"{
            "ok": true,
            "device_id": "0123456789ABCDEF0123456789ABCDEF",
            "device_token": "tok_new_001",
            "pair_code": "D4E5F6",
            "pair_expires_at": 1796193600,
            "manage_url": "https://me.chen-cn.top:8443/moyue/sources/manage?code=D4E5F6"
        }"#;

        let transport = MockTransport::new(vec![
            Ok(HttpResponse::new(200, initial_body.as_bytes())),
            Ok(HttpResponse::new(200, refresh_body.as_bytes())),
        ]);
        let mut client = BookSourceClient::new(
            BookSourceConfig::official("0123456789ABCDEF0123456789ABCDEF", None),
            transport,
        );

        let r1 = client.register_device("Kindle Oasis 2").unwrap();
        assert_eq!(r1.device_token, "tok_new_001");
        assert_eq!(r1.pair_code, "A1B2C3");

        client.set_device_token(r1.device_token.clone());
        let r2 = client.register_device("Kindle Oasis 2").unwrap();
        assert_eq!(r2.pair_code, "D4E5F6");

        let reqs = client.transport().recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(reqs[0].method, "POST");
        assert_eq!(
            reqs[0].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/device/register"
        );
        assert_eq!(header(&reqs[0], "Authorization"), None);
        assert_eq!(
            header(&reqs[0], "X-Device-Id"),
            Some("0123456789ABCDEF0123456789ABCDEF")
        );
        let body0: RegisterDeviceRequest = serde_json::from_slice(&reqs[0].body).unwrap();
        assert_eq!(body0.device_name, "Kindle Oasis 2");

        assert_eq!(
            header(&reqs[1], "Authorization"),
            Some("Bearer tok_new_001")
        );
    }

    #[test]
    fn list_sources_sends_auth_headers_and_parses_categories() {
        let body = r#"{
            "ok": true,
            "total": 12,
            "enabled_count": 8,
            "sources": [
                {
                    "source_url": "https://example.com",
                    "source_name": "示例书源",
                    "source_group": "精选",
                    "enabled": true,
                    "has_explore": true,
                    "explore_categories": [
                        { "title": "玄幻", "url": "https://example.com/xuanhuan/{{page}}" }
                    ]
                }
            ]
        }"#;
        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![Ok(HttpResponse::new(200, body.as_bytes()))]),
        );

        let resp = client.list_sources().unwrap();
        assert_eq!(resp.total, 12);
        assert_eq!(resp.enabled_count, 8);
        assert_eq!(resp.sources.len(), 1);
        assert_eq!(resp.sources[0].source_name, "示例书源");
        assert_eq!(resp.sources[0].explore_categories[0].title, "玄幻");

        let req = &client.transport().recorded()[0];
        assert_eq!(req.method, "GET");
        assert_eq!(
            req.url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/sources"
        );
        assert_eq!(
            header(req, "X-Device-Id"),
            Some("0123456789ABCDEF0123456789ABCDEF")
        );
        assert_eq!(header(req, "Authorization"), Some("Bearer tok_live_123"));
    }

    #[test]
    fn search_and_explore_encode_params_and_parse_books() {
        let search_body = r#"{
            "ok": true,
            "query": "三体",
            "page": 1,
            "has_more": false,
            "books": [{
                "source_book_key": "stable_id",
                "source_url": "https://example.com",
                "source_name": "示例书源",
                "book_url": "https://example.com/book/123",
                "name": "三体",
                "author": "刘慈欣",
                "kind": "科幻",
                "intro": "简介...",
                "cover_url": "https://example.com/c.jpg",
                "latest_chapter": "第100章",
                "word_count": "80万字"
            }]
        }"#;
        let explore_body = r#"{
            "ok": true,
            "page": 2,
            "has_more": true,
            "books": []
        }"#;

        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![
                Ok(HttpResponse::new(200, search_body.as_bytes())),
                Ok(HttpResponse::new(200, explore_body.as_bytes())),
            ]),
        );

        let s = client
            .search("三体", Some("https://example.com"), 1)
            .unwrap();
        assert_eq!(s.query.as_deref(), Some("三体"));
        assert_eq!(s.books[0].name, "三体");
        assert_eq!(s.books[0].word_count.as_deref(), Some("80万字"));

        let e = client
            .explore(
                "https://example.com",
                "https://example.com/xuanhuan/{{page}}",
                2,
            )
            .unwrap();
        assert_eq!(e.page, 2);
        assert!(e.has_more);

        let reqs = client.transport().recorded();
        assert_eq!(
            reqs[0].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fexample.com&page=1"
        );
        assert_eq!(
            reqs[1].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/explore?source_url=https%3A%2F%2Fexample.com&explore_url=https%3A%2F%2Fexample.com%2Fxuanhuan%2F%7B%7Bpage%7D%7D&page=2"
        );
    }

    #[test]
    fn search_in_sources_encodes_empty_single_and_deduplicated_multi_sources() {
        let body = r#"{
            "ok": true,
            "query": "三体",
            "page": 1,
            "has_more": false,
            "books": []
        }"#;
        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![
                Ok(HttpResponse::new(200, body.as_bytes())),
                Ok(HttpResponse::new(200, body.as_bytes())),
                Ok(HttpResponse::new(200, body.as_bytes())),
            ]),
        );

        assert!(matches!(
            client.search_in_sources("   ", &["https://a.example".into()], 1),
            Err(BookSourceError::BadRequest(_))
        ));

        client.search_in_sources("三体", &[], 1).unwrap();
        client
            .search_in_sources("三体", &["https://a.example".into()], 2)
            .unwrap();
        client
            .search_in_sources(
                "三体",
                &[
                    "https://a.example".into(),
                    "https://b.example/s?x=1".into(),
                    " https://a.example ".into(),
                    "".into(),
                ],
                1,
            )
            .unwrap();

        let reqs = client.transport().recorded();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&page=1"
        );
        assert_eq!(
            reqs[1].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&page=2"
        );
        assert_eq!(
            reqs[2].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/search?q=%E4%B8%89%E4%BD%93&source_url=https%3A%2F%2Fa.example&source_url=https%3A%2F%2Fb.example%2Fs%3Fx%3D1&page=1"
        );
    }

    #[test]
    fn toc_build_status_download_and_check_updates_work_end_to_end() {
        let toc_body = r#"{
            "ok": true,
            "source_book_key": "stable_id",
            "name": "三体",
            "author": "刘慈欣",
            "intro": "简介...",
            "cover_url": "https://example.com/c.jpg",
            "total_chapters": 120,
            "chapters": [
                { "index": 0, "title": "第一章 科学边界", "url": "https://example.com/book/123/1" }
            ]
        }"#;
        let build_pending = r#"{
            "ok": true,
            "task_id": "task_abc123",
            "status": "pending",
            "total_chapters": 120,
            "done_chapters": 0,
            "download_url": "/moyue/sources/api/v1/book/epub/task_abc123",
            "source_book_key": "stable_id",
            "error": null
        }"#;
        let build_ready = r#"{
            "ok": true,
            "task_id": "task_abc123",
            "status": "ready",
            "total_chapters": 120,
            "done_chapters": 120,
            "download_url": "/moyue/sources/api/v1/book/epub/task_abc123",
            "source_book_key": "stable_id",
            "error": null
        }"#;
        let epub_bytes = b"PK\x03\x04mock-epub-bytes".to_vec();
        let updates_body = r#"{
            "ok": true,
            "updates": [{
                "source_book_key": "stable_id",
                "total_chapters": 125,
                "new_chapters": 5,
                "latest_chapter": "第125章"
            }]
        }"#;

        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![
                Ok(HttpResponse::new(200, toc_body.as_bytes())),
                Ok(HttpResponse::new(202, build_pending.as_bytes())),
                Ok(HttpResponse::new(200, build_ready.as_bytes())),
                Ok(HttpResponse::new(200, epub_bytes.clone())
                    .with_header("Content-Type", "application/epub+zip")
                    .with_header("Content-Length", epub_bytes.len().to_string())),
                Ok(HttpResponse::new(200, updates_body.as_bytes())),
            ]),
        );

        let toc = client
            .get_book_toc("https://example.com", "https://example.com/book/123")
            .unwrap();
        assert_eq!(toc.total_chapters, 120);
        assert_eq!(toc.chapters[0].title, "第一章 科学边界");

        let started = client
            .start_build_epub(&BuildEpubRequest {
                source_url: "https://example.com".into(),
                book_url: "https://example.com/book/123".into(),
                name: "三体".into(),
                author: "刘慈欣".into(),
                start_chapter: 0,
                end_chapter: None,
            })
            .unwrap();
        assert_eq!(started.status, BuildTaskStatus::Pending);

        let status = client.get_build_epub_status(&started.task_id).unwrap();
        assert_eq!(status.status, BuildTaskStatus::Ready);
        assert_eq!(status.done_chapters, 120);

        let downloaded = client.download_epub_bytes(&started.task_id).unwrap();
        assert_eq!(downloaded, epub_bytes);

        let updates = client
            .check_updates(&[CheckUpdateBook {
                source_book_key: "stable_id".into(),
                source_url: "https://example.com".into(),
                book_url: "https://example.com/book/123".into(),
                cached_chapters: 120,
            }])
            .unwrap();
        assert_eq!(updates.updates.len(), 1);
        assert_eq!(updates.updates[0].new_chapters, 5);
        assert_eq!(
            updates.updates[0].latest_chapter.as_deref(),
            Some("第125章")
        );

        let reqs = client.transport().recorded();
        assert_eq!(reqs.len(), 5);
        for req in &reqs {
            assert_eq!(
                header(req, "X-Device-Id"),
                Some("0123456789ABCDEF0123456789ABCDEF")
            );
            assert_eq!(header(req, "Authorization"), Some("Bearer tok_live_123"));
        }
        assert_eq!(reqs[3].method, "GET");
        assert_eq!(
            reqs[3].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/book/epub/task_abc123"
        );
        assert_eq!(header(&reqs[3], "Accept"), Some(EPUB_ACCEPT));
    }

    #[test]
    fn enforces_auth_validation_and_maps_all_errors() {
        // Missing token fails before touching transport.
        let unauthed = BookSourceClient::new(
            BookSourceConfig::official("0123456789ABCDEF0123456789ABCDEF", None),
            MockTransport::new(vec![]),
        );
        assert!(matches!(
            unauthed.list_sources(),
            Err(BookSourceError::Auth(_))
        ));
        assert!(unauthed.transport().recorded().is_empty());

        // Empty query fails locally with BadRequest.
        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![
                Ok(HttpResponse::new(
                    401,
                    br#"{"ok":false,"code":"UNAUTHORIZED","message":"invalid token"}"#.as_slice(),
                )),
                Ok(HttpResponse::new(
                    404,
                    br#"{"ok":false,"code":"NOT_FOUND","message":"unknown task"}"#.as_slice(),
                )),
                Ok(HttpResponse::new(
                    429,
                    br#"{"ok":false,"code":"RATE_LIMITED","message":"burst"}"#.as_slice(),
                )
                .with_header("Retry-After", "45")),
                Ok(HttpResponse::new(
                    200,
                    br#"{"ok":false,"code":"BUILD_FAILED","message":"chapter blocked"}"#.as_slice(),
                )),
                Ok(HttpResponse::new(200, b"not-json".as_slice())),
                Err(TransportError::Timeout),
            ]),
        );

        assert!(matches!(
            client.search("   ", None, 1),
            Err(BookSourceError::BadRequest(_))
        ));
        assert_eq!(
            client.list_sources(),
            Err(BookSourceError::Auth("invalid token".into()))
        );
        assert_eq!(
            client.get_build_epub_status("missing_id"),
            Err(BookSourceError::NotFound("unknown task".into()))
        );
        assert_eq!(
            client.list_sources(),
            Err(BookSourceError::RateLimited {
                retry_after_secs: Some(45)
            })
        );
        assert_eq!(
            client.get_build_epub_status("task_fail"),
            Err(BookSourceError::BuildFailed("chapter blocked".into()))
        );
        assert!(matches!(
            client.list_sources(),
            Err(BookSourceError::JsonParse(_))
        ));
        assert!(matches!(
            client.list_sources(),
            Err(BookSourceError::Network(_))
        ));
    }

    #[test]
    fn get_source_rule_fetches_and_parses_legado_rule_object() {
        let rule_body = r#"{
            "ok": true,
            "source": {
                "bookSourceUrl": "https://example.com",
                "bookSourceName": "示例书源",
                "searchUrl": "/search?q={{key}}",
                "ruleToc": {
                    "chapterList": "ul.toc@li",
                    "chapterName": "a@text",
                    "chapterUrl": "a@href"
                },
                "ruleContent": {
                    "content": "div.content@html"
                }
            }
        }"#;
        let client = BookSourceClient::new(
            authed_config(),
            MockTransport::new(vec![
                Ok(HttpResponse::new(200, rule_body.as_bytes())),
                Ok(HttpResponse::new(
                    404,
                    br#"{"ok":false,"code":"NOT_FOUND","message":"not found"}"#.as_slice(),
                )),
            ]),
        );

        assert!(matches!(
            client.get_source_rule("   "),
            Err(BookSourceError::BadRequest(_))
        ));
        let rule = client.get_source_rule("https://example.com").unwrap();
        assert_eq!(rule["bookSourceName"], "示例书源");
        assert_eq!(rule["ruleContent"]["content"], "div.content@html");

        assert!(matches!(
            client.get_source_rule("https://missing.example"),
            Err(BookSourceError::NotFound(_))
        ));

        let reqs = client.transport().recorded();
        assert_eq!(reqs.len(), 2);
        assert_eq!(
            reqs[0].url,
            "https://me.chen-cn.top:8443/moyue/sources/api/v1/source-rule?source_url=https%3A%2F%2Fexample.com"
        );
    }
}
