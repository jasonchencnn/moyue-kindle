//! Moyue Cloud BookSource protocol (v1): configuration, wire models and HTTP client.
//!
//! HTTP is injected through [`crate::sync::transport::HttpTransport`], keeping this module free
//! of network I/O, global state and unredacted secrets in `Debug` output.

pub mod client;
pub mod model;

pub use client::{parse_retry_after, BookSourceClient};
pub use model::{
    validate_task_id, ApiErrorResponse, BookSourceConfig, BookSourceError, BookTocRequest,
    BookTocResponse, BookUpdateInfo, BuildEpubRequest, BuildEpubTask, BuildTaskStatus, ChapterInfo,
    CheckUpdateBook, CheckUpdatesRequest, CheckUpdatesResponse, ExploreCategory, ExploreResponse,
    RegisterDeviceRequest, RegisterDeviceResponse, SearchBook, SearchResponse, SourceSummary,
    SourcesResponse, DEFAULT_SERVER_URL, USER_AGENT,
};
