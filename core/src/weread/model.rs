//! Wire models for the WeRead E-Ink endpoints (contract §14.3).
//!
//! Every struct ignores unknown JSON fields; optional fields tolerate older servers that omit
//! them. Only the fields the client needs are typed, so a server-side addition cannot break sync.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A JSON scalar rendered as a string: WeRead sends `vid` as either a number or a string.
pub(crate) fn as_string_or_number(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

/// `GET /shelf/sync` response.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShelfSync {
    #[serde(default)]
    pub books: Vec<ShelfBook>,
    /// Per-book user reading progress rows returned alongside `books` on real WeRead servers.
    #[serde(rename = "bookProgress", default)]
    pub book_progress: Vec<ShelfBookProgress>,
    #[serde(default)]
    pub synckey: Option<i64>,
}

/// One row of `GET /shelf/sync`'s top-level `bookProgress` array.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShelfBookProgress {
    #[serde(rename = "bookId", default)]
    pub book_id: String,
    #[serde(default)]
    pub progress: Option<i64>,
    #[serde(rename = "readingTime", default)]
    pub reading_time: Option<i64>,
    #[serde(rename = "updateTime", default)]
    pub update_time: Option<i64>,
    #[serde(rename = "finishReading", default, deserialize_with = "de_opt_bool")]
    pub finish_reading: Option<bool>,
}

/// Tolerant boolean deserializer: WeRead sends flags like `finished`, `finishReading` and `secret`
/// as either `0`/`1` integers or JSON booleans.
fn de_opt_bool<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(b)),
        Some(Value::Number(n)) => Ok(n
            .as_i64()
            .map(|v| v != 0)
            .or_else(|| n.as_u64().map(|v| v != 0))
            .or_else(|| n.as_f64().map(|v| v != 0.0))),
        Some(Value::String(s)) => match s.trim() {
            "1" | "true" | "TRUE" | "True" => Ok(Some(true)),
            "0" | "false" | "FALSE" | "False" | "" => Ok(Some(false)),
            _ => Ok(None),
        },
        _ => Ok(None),
    }
}

/// Nested `bookInfo` sub-object returned by some WeRead shelf endpoints.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShelfBookInfo {
    #[serde(default)]
    pub author: Option<String>,
}

/// One shelf row (§14.3: `bookId/title/author/format/finished/secret/progress/readingTime/archive`).
///
/// NOTE: On WeRead `/shelf/sync`, `books[].finished` (`0`/`1`) denotes whether the book itself
/// is a completed/published work (已完结) rather than a serialized ongoing novel (连载中). It does
/// **not** indicate whether the user has finished reading it. User reading completion is reported
/// via `finishReading`, `markedStatus == 4`, or reading progress `>= 100`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ShelfBook {
    #[serde(rename = "bookId", default)]
    pub book_id: String,
    #[serde(default)]
    pub title: Option<String>,
    /// Author name returned directly on `books[].author`, when present.
    #[serde(default)]
    pub author: Option<String>,
    /// Nested `books[].bookInfo` payload, when present.
    #[serde(rename = "bookInfo", default)]
    pub book_info: Option<ShelfBookInfo>,
    #[serde(default)]
    pub format: Option<String>,
    /// Book publication/serialization completion flag (`1` = 已完结, `0` = 连载中); NOT user read status.
    #[serde(default, deserialize_with = "de_opt_bool")]
    pub finished: Option<bool>,
    /// User-level finished-reading flag (`finishReading`: `0`/`1` or bool), when present.
    #[serde(rename = "finishReading", default, deserialize_with = "de_opt_bool")]
    pub finish_reading: Option<bool>,
    /// User reading mark status (`4` = finished reading in WeRead).
    #[serde(rename = "markedStatus", default)]
    pub marked_status: Option<i64>,
    #[serde(default, deserialize_with = "de_opt_bool")]
    pub secret: Option<bool>,
    #[serde(default)]
    pub progress: Option<i64>,
    #[serde(rename = "readingTime", default)]
    pub reading_time: Option<i64>,
    #[serde(default)]
    pub archive: Option<Value>,
}

impl ShelfBook {
    /// WeRead `markedStatus` code meaning the user finished reading the book.
    pub const MARKED_STATUS_FINISHED: i64 = 4;

    /// Returns the trimmed author string from `books[].author` or nested
    /// `books[].bookInfo.author`, when non-empty.
    pub fn effective_author(&self) -> Option<&str> {
        self.author
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .or_else(|| {
                self.book_info
                    .as_ref()
                    .and_then(|bi| bi.author.as_deref())
                    .map(str::trim)
                    .filter(|a| !a.is_empty())
            })
    }

    /// Resolve the user's reading progress percentage (`0..=100`), preferring a matching
    /// `bookProgress` entry over any inline `books[].progress` field.
    pub fn effective_reading_progress(&self, entry: Option<&ShelfBookProgress>) -> Option<i64> {
        let raw = entry.and_then(|e| e.progress).or(self.progress)?;
        if raw < 0 {
            return None;
        }
        Some(raw.clamp(0, 100))
    }

    /// Whether the **user** has actually finished reading this book.
    ///
    /// Priority order:
    /// 1. Matching `bookProgress` entry (authoritative user progress record):
    ///    explicit `entry.finish_reading` wins; otherwise `entry.progress` (`0..100`
    ///    means not finished, `>= 100` means finished) overrides stale book-row flags.
    /// 2. Book-row user flags (`finishReading`, `markedStatus == 4`) when not
    ///    contradicted by an inline `progress` in `0..100`.
    /// 3. Inline `progress >= 100`.
    ///
    /// Ignores `ShelfBook::finished` (which is the book's publication/serialization
    /// status) so unread or in-progress published books are never misclassified as
    /// finished.
    pub fn is_user_finished(&self, entry: Option<&ShelfBookProgress>) -> bool {
        if let Some(entry) = entry {
            if let Some(explicit) = entry.finish_reading {
                return explicit;
            }
            if let Some(pct) = entry.progress.filter(|&p| p >= 0) {
                return pct >= 100;
            }
        }
        if let Some(explicit) = self.finish_reading {
            if !explicit {
                return false;
            }
            return !self.progress.is_some_and(|p| (0..100).contains(&p));
        }
        if self.marked_status == Some(Self::MARKED_STATUS_FINISHED) {
            return !self.progress.is_some_and(|p| (0..100).contains(&p));
        }
        self.effective_reading_progress(entry)
            .is_some_and(|pct| pct >= 100)
    }
}

/// `GET /book/getProgress?bookId=` response.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BookProgressResponse {
    #[serde(rename = "bookId", default)]
    pub book_id: Option<String>,
    #[serde(default)]
    pub book: Option<ProgressBook>,
    #[serde(default)]
    pub tts: Option<TtsProgress>,
    #[serde(rename = "canFreeRead", default)]
    pub can_free_read: Option<i64>,
    #[serde(default)]
    pub timestamp: Option<i64>,
}

/// The cloud position record. The coordinate triple is `(chapterUid, chapterIdx, chapterOffset)`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ProgressBook {
    #[serde(rename = "appId", default)]
    pub app_id: Option<String>,
    #[serde(rename = "bookVersion", default)]
    pub book_version: Option<i64>,
    #[serde(rename = "chapterUid", default)]
    pub chapter_uid: Option<i64>,
    #[serde(rename = "chapterIdx", default)]
    pub chapter_idx: Option<i64>,
    #[serde(rename = "chapterOffset", default)]
    pub chapter_offset: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub progress: Option<i64>,
    #[serde(rename = "readingTime", default)]
    pub reading_time: Option<i64>,
}

impl ProgressBook {
    /// The coordinate triple, when the server returned all three parts.
    pub fn position(&self) -> Option<ReadingPosition> {
        Some(ReadingPosition {
            chapter_uid: self.chapter_uid?,
            chapter_idx: self.chapter_idx?,
            chapter_offset: self.chapter_offset?,
        })
    }
}

/// WeRead reading coordinate: chapter uid + chapter index + character offset in the chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadingPosition {
    pub chapter_uid: i64,
    pub chapter_idx: i64,
    pub chapter_offset: i64,
}

/// Optional TTS progress record returned next to `book`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TtsProgress {
    #[serde(rename = "appId", default)]
    pub app_id: Option<String>,
    #[serde(rename = "bookVersion", default)]
    pub book_version: Option<i64>,
    #[serde(rename = "chapterUid", default)]
    pub chapter_uid: Option<i64>,
    #[serde(rename = "chapterIdx", default)]
    pub chapter_idx: Option<i64>,
    #[serde(rename = "chapterOffset", default)]
    pub chapter_offset: Option<i64>,
    #[serde(default)]
    pub summary: Option<String>,
}

/// `book` object of a `chapterInfos` response: the download's version and
/// `synckey` fallbacks when `getProgress` has no `bookVersion` (§14.3).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChapterInfosBook {
    #[serde(default)]
    pub version: Option<i64>,
    #[serde(default)]
    pub synckey: Option<i64>,
}

/// `POST /book/chapterInfos` response. Some servers wrap entries in `data`, some answer directly.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChapterInfosResponse {
    #[serde(default)]
    pub data: Vec<BookChapters>,
    #[serde(rename = "bookId", default)]
    pub book_id: Option<String>,
    #[serde(default)]
    pub book: Option<ChapterInfosBook>,
    #[serde(default)]
    pub synckey: Option<i64>,
    #[serde(default)]
    pub chapters: Vec<ChapterInfo>,
    #[serde(default)]
    pub updated: Vec<ChapterInfo>,
    #[serde(rename = "chapterInfos", default)]
    pub chapter_infos: Vec<ChapterInfo>,
}

impl ChapterInfosResponse {
    /// Normalize either wire shape for `book_id`.
    pub fn into_chapters(self, book_id: &str) -> ChapterInfos {
        let wanted = |candidate: &str| candidate.is_empty() || candidate == book_id;
        let top_book = self.book;
        for entry in self.data {
            if wanted(&entry.book_id) {
                let synckey = entry
                    .synckey
                    .or_else(|| entry.book.as_ref().and_then(|book| book.synckey));
                let book_version = entry
                    .book
                    .as_ref()
                    .and_then(|book| book.version)
                    .or_else(|| top_book.as_ref().and_then(|book| book.version));
                let chapters = entry.into_chapters();
                if !chapters.is_empty() {
                    return ChapterInfos {
                        book_id: book_id.to_string(),
                        synckey,
                        book_version,
                        chapters,
                    };
                }
            }
        }
        let direct = if !self.updated.is_empty() {
            self.updated
        } else if !self.chapters.is_empty() {
            self.chapters
        } else {
            self.chapter_infos
        };
        ChapterInfos {
            book_id: book_id.to_string(),
            synckey: self
                .synckey
                .or_else(|| top_book.as_ref().and_then(|book| book.synckey)),
            book_version: top_book.and_then(|book| book.version),
            chapters: direct,
        }
    }
}

/// One book inside a `chapterInfos` response.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct BookChapters {
    #[serde(rename = "bookId", default)]
    pub book_id: String,
    #[serde(default)]
    pub book: Option<ChapterInfosBook>,
    #[serde(default)]
    pub synckey: Option<i64>,
    #[serde(default)]
    pub chapters: Vec<ChapterInfo>,
    #[serde(default)]
    pub updated: Vec<ChapterInfo>,
    #[serde(rename = "chapterInfos", default)]
    pub chapter_infos: Vec<ChapterInfo>,
}

impl BookChapters {
    fn into_chapters(self) -> Vec<ChapterInfo> {
        if !self.updated.is_empty() {
            self.updated
        } else if !self.chapters.is_empty() {
            self.chapters
        } else {
            self.chapter_infos
        }
    }
}

/// A normalized table of contents.
#[derive(Debug, Clone, Default)]
pub struct ChapterInfos {
    pub book_id: String,
    pub synckey: Option<i64>,
    /// `book.version` sent with the TOC, when present; the first fallback
    /// for a missing `getProgress` `bookVersion` (§14.3).
    pub book_version: Option<i64>,
    pub chapters: Vec<ChapterInfo>,
}

/// One TOC row (§14.3: `chapterUid/chapterIdx/title/wordCount/price/paid/tar?/files[]`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChapterInfo {
    #[serde(rename = "chapterUid", default)]
    pub chapter_uid: Option<i64>,
    #[serde(rename = "chapterIdx", default)]
    pub chapter_idx: Option<i64>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(rename = "wordCount", default)]
    pub word_count: Option<i64>,
    #[serde(default)]
    pub price: Option<f64>,
    #[serde(default)]
    pub paid: Option<i64>,
    #[serde(default)]
    pub tar: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
}

impl ChapterInfo {
    /// Contract §14.3 red line: only `price<=0` or `paid>0` chapters may be requested.
    pub fn is_eligible(&self) -> bool {
        self.price.is_some_and(|price| price <= 0.0) || self.paid.unwrap_or(0) > 0
    }

    /// The chapter uid, or a typed error when the TOC omitted it.
    pub fn uid(&self) -> Result<i64, crate::weread::WeReadError> {
        self.chapter_uid.ok_or_else(|| {
            crate::weread::WeReadError::InvalidParameter(
                "TOC chapter is missing chapterUid".to_string(),
            )
        })
    }
}

/// `info.txt` inside a chapter ZIP: the chapter list and its file names.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChapterPackageManifest {
    #[serde(default)]
    pub chapters: Vec<ManifestChapter>,
}

/// One chapter entry of `info.txt`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ManifestChapter {
    #[serde(rename = "chapterUid", default)]
    pub chapter_uid: Option<i64>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub tar: Option<String>,
}

impl ChapterPackageManifest {
    /// Parse a synthetic or real `info.txt` document.
    pub fn from_json(bytes: &[u8]) -> Result<Self, crate::weread::WeReadError> {
        serde_json::from_slice(bytes).map_err(|error| {
            crate::weread::WeReadError::InvalidResponse(format!("info.txt: {error}"))
        })
    }
}

/// One GMT+8-aligned hour bucket (§14.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReadingHour {
    #[serde(rename = "startOfHour")]
    pub start_of_hour: i64,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "readingTime")]
    pub reading_time: i64,
    #[serde(rename = "ttsTime")]
    pub tts_time: i64,
}

/// A reading interval to split into hour buckets. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadingInterval {
    pub start_time: i64,
    pub duration: i64,
    pub time_zone: String,
    pub tts_time: i64,
}

impl ReadingInterval {
    /// A reading interval without TTS time.
    pub fn new(start_time: i64, duration: i64, time_zone: impl Into<String>) -> Self {
        Self {
            start_time,
            duration,
            time_zone: time_zone.into(),
            tts_time: 0,
        }
    }
}

/// `BaseBookReadPostBody`: the time-only DTO. Coordinates are present only for a heartbeat echo.
#[derive(Debug, Clone, Serialize)]
pub struct BaseBookReadPostBody {
    #[serde(rename = "bookId")]
    pub book_id: String,
    #[serde(rename = "bookVersion")]
    pub book_version: i64,
    #[serde(rename = "appId")]
    pub app_id: String,
    #[serde(rename = "deviceId")]
    pub device_id: String,
    #[serde(rename = "installId")]
    pub install_id: String,
    pub summary: String,
    pub progress: i64,
    #[serde(rename = "currentProgress")]
    pub current_progress: i64,
    #[serde(rename = "autoTime")]
    pub auto_time: i64,
    #[serde(rename = "isLecture")]
    pub is_lecture: i64,
    #[serde(rename = "isResendReadingInfo")]
    pub is_resend_reading_info: i64,
    #[serde(rename = "lectureTime")]
    pub lecture_time: i64,
    #[serde(rename = "lectureTextTime")]
    pub lecture_text_time: i64,
    #[serde(rename = "novalTime")]
    pub noval_time: i64,
    #[serde(rename = "ttsTime")]
    pub tts_time: i64,
    pub finish: bool,
    pub risk: i64,
    #[serde(rename = "readingTime")]
    pub reading_time: i64,
    #[serde(rename = "recordCreateTimeZone")]
    pub record_create_time_zone: String,
    pub timestamp: i64,
    pub random: u16,
    pub hours: Vec<ReadingHour>,
    pub signature: String,
    #[serde(rename = "chapterUid", skip_serializing_if = "Option::is_none")]
    pub chapter_uid: Option<i64>,
    #[serde(rename = "chapterIdx", skip_serializing_if = "Option::is_none")]
    pub chapter_idx: Option<i64>,
    #[serde(rename = "chapterOffset", skip_serializing_if = "Option::is_none")]
    pub chapter_offset: Option<i64>,
}

/// `POST /book/batchUploadProgress` body.
#[derive(Debug, Clone, Serialize)]
pub struct BatchUploadBody {
    pub books: Vec<BaseBookReadPostBody>,
    pub timestamp: i64,
    pub random: u16,
    pub signature: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shelf_sync_published_finished_flag_does_not_mark_unread_book_as_read() {
        let payload = json!({
            "synckey": 12345,
            "books": [
                {
                    "bookId": "unread-published",
                    "title": "三体",
                    "format": "epub",
                    "finished": 1,
                    "markedStatus": 1
                },
                {
                    "bookId": "reading-via-book-progress",
                    "title": "红楼梦",
                    "format": "epub",
                    "finished": 1
                },
                {
                    "bookId": "zero-progress-published",
                    "title": "活着",
                    "format": "epub",
                    "finished": true,
                    "progress": 0
                },
                {
                    "bookId": "finished-by-marked-status",
                    "title": "百年孤独",
                    "format": "epub",
                    "finished": 1,
                    "markedStatus": 4
                },
                {
                    "bookId": "finished-by-flag",
                    "title": "人类简史",
                    "format": "epub",
                    "finished": 1,
                    "finishReading": 1
                },
                {
                    "bookId": "finished-by-progress",
                    "title": "小王子",
                    "format": "epub",
                    "finished": 0,
                    "progress": 100
                }
            ],
            "bookProgress": [
                {
                    "bookId": "reading-via-book-progress",
                    "progress": 42,
                    "readingTime": 600
                }
            ]
        });

        let sync: ShelfSync = serde_json::from_value(payload).unwrap();
        assert_eq!(sync.books.len(), 6);
        assert_eq!(sync.book_progress.len(), 1);

        // Published book (`finished: 1`) never opened -> unread, not finished.
        let b0 = &sync.books[0];
        assert_eq!(b0.finished, Some(true));
        assert_eq!(b0.effective_reading_progress(None), None);
        assert!(!b0.is_user_finished(None));

        // Published book with top-level `bookProgress: 42` -> reading 42%, not finished.
        let b1 = &sync.books[1];
        let p1 = &sync.book_progress[0];
        assert_eq!(b1.effective_reading_progress(Some(p1)), Some(42));
        assert!(!b1.is_user_finished(Some(p1)));

        // Published book with `progress: 0` -> unread, not finished.
        let b2 = &sync.books[2];
        assert_eq!(b2.effective_reading_progress(None), Some(0));
        assert!(!b2.is_user_finished(None));

        // Explicitly marked finished (`markedStatus: 4`).
        assert!(sync.books[3].is_user_finished(None));
        // Explicitly marked finished (`finishReading: 1`).
        assert!(sync.books[4].is_user_finished(None));
        // Completed via `progress: 100`.
        assert!(sync.books[5].is_user_finished(None));
    }

    #[test]
    fn book_progress_overrides_stale_book_row_finish_reading_and_marked_status() {
        let book = ShelfBook {
            book_id: "conflict-1".into(),
            title: Some("Conflict Book".into()),
            author: Some("曹雪芹".into()),
            book_info: None,
            format: Some("epub".into()),
            finished: Some(true),
            finish_reading: Some(true),
            marked_status: Some(ShelfBook::MARKED_STATUS_FINISHED),
            secret: Some(false),
            progress: Some(100),
            reading_time: Some(500),
            archive: None,
        };
        let reading_entry = ShelfBookProgress {
            book_id: "conflict-1".into(),
            progress: Some(48),
            reading_time: Some(200),
            update_time: Some(2000),
            finish_reading: None,
        };
        assert_eq!(
            book.effective_reading_progress(Some(&reading_entry)),
            Some(48)
        );
        assert!(!book.is_user_finished(Some(&reading_entry)));

        let explicit_not_finished = ShelfBookProgress {
            book_id: "conflict-1".into(),
            progress: Some(100),
            reading_time: Some(200),
            update_time: Some(2000),
            finish_reading: Some(false),
        };
        assert!(!book.is_user_finished(Some(&explicit_not_finished)));

        let unread_entry = ShelfBookProgress {
            book_id: "conflict-1".into(),
            progress: Some(0),
            reading_time: Some(0),
            update_time: Some(2000),
            finish_reading: None,
        };
        assert!(!book.is_user_finished(Some(&unread_entry)));

        // Inline 48% on book row also prevents stale `finishReading: true` from claiming finished.
        let inline_conflict = ShelfBook {
            progress: Some(48),
            ..book
        };
        assert!(!inline_conflict.is_user_finished(None));
    }

    #[test]
    fn shelf_book_parses_top_level_and_nested_book_info_author() {
        let json = r#"{
            "books": [
                { "bookId": "1", "title": "红楼梦", "author": "曹雪芹", "format": "epub" },
                { "bookId": "2", "title": "三体", "bookInfo": { "author": "刘慈欣" }, "format": "epub" },
                { "bookId": "3", "title": "无作者", "author": "   ", "format": "epub" }
            ]
        }"#;
        let sync: ShelfSync = serde_json::from_str(json).unwrap();
        assert_eq!(sync.books[0].effective_author(), Some("曹雪芹"));
        assert_eq!(sync.books[1].effective_author(), Some("刘慈欣"));
        assert_eq!(sync.books[2].effective_author(), None);
    }
}
