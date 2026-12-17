use base64::{engine::general_purpose::STANDARD, Engine as _};
use moyue_sdk::api::{auth::*, library::*, reader::*, storage::*, sync::*};
use moyue_sdk::{Sdk, SdkError, SdkResult};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

pub(crate) fn parse<T: DeserializeOwned>(json: &str) -> SdkResult<T> {
    serde_json::from_str(json).map_err(|error| {
        SdkError::Invalid(format!(
            "invalid JSON request at line {}, column {}",
            error.line(),
            error.column()
        ))
    })
}

#[derive(Deserialize)]
struct Credentials {
    email: String,
    password: String,
}

#[derive(Deserialize)]
struct Device {
    device_name: String,
    device_model: String,
}

#[derive(Deserialize)]
struct PairCode {
    pair_code: String,
}

#[derive(Deserialize)]
struct PollToken {
    poll_token: String,
}

#[derive(Deserialize)]
struct PathRequest {
    path: String,
}

#[derive(Deserialize)]
struct BookRequest {
    book_hash: String,
}

#[derive(Deserialize)]
struct PatchRequest {
    book_hash: String,
    patch: BookPatchInput,
}

#[derive(Deserialize)]
struct BookPatchInput {
    title: Option<String>,
    author: Option<String>,
    tags: Option<Vec<String>>,
    metadata_json: Option<String>,
    #[serde(default)]
    update_group: bool,
    group_id: Option<String>,
    group_name: Option<String>,
    reading_status: Option<String>,
    cover_hash: Option<String>,
}

impl From<BookPatchInput> for BookPatch {
    fn from(value: BookPatchInput) -> Self {
        Self {
            title: value.title,
            author: value.author,
            tags: value.tags,
            metadata_json: value.metadata_json,
            update_group: value.update_group,
            group_id: value.group_id,
            group_name: value.group_name,
            reading_status: value.reading_status,
            cover_hash: value.cover_hash,
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_font_weight() -> u16 {
    400
}

fn default_first_line_indent_em() -> f32 {
    2.0
}

fn default_paragraph_spacing_em() -> f32 {
    0.3
}

#[derive(Deserialize)]
#[serde(remote = "ReaderStyle")]
struct ReaderStyleJson {
    width: u32,
    height: u32,
    font_size_px: u32,
    line_spacing_percent: u32,
    margin_horizontal_px: u32,
    margin_vertical_px: u32,
    font_face: String,
    #[serde(default)]
    fallback_font_faces: Vec<String>,
    dpi: u32,
    user_css: Option<String>,
    #[serde(with = "PaperJson")]
    theme: ReaderPaperTheme,
    #[serde(default = "default_true")]
    fine_typesetting: bool,
    #[serde(default = "default_true")]
    embedded_styles: bool,
    #[serde(default = "default_true")]
    embedded_fonts: bool,
    #[serde(default = "default_font_weight")]
    font_weight: u16,
    #[serde(default)]
    force_bw_text: bool,
    #[serde(default)]
    vertical: bool,
    #[serde(default = "default_first_line_indent_em")]
    first_line_indent_em: f32,
    #[serde(default = "default_paragraph_spacing_em")]
    paragraph_spacing_em: f32,
    #[serde(default)]
    letter_spacing_em: f32,
    #[serde(default = "default_true")]
    punctuation_trim: bool,
    #[serde(default, with = "ScriptConversionJson")]
    script_conversion: ReaderScriptConversion,
    #[serde(default, with = "UnderlineJson")]
    underline: Underline,
    #[serde(default, with = "UnderlineScopeJson")]
    underline_scope: UnderlineScope,
}

#[derive(Deserialize)]
#[serde(remote = "ReaderPaperTheme", rename_all = "snake_case")]
enum PaperJson {
    XuanWhite,
    EyeCareBeige,
    WarmParchment,
    PineSootNight,
}

#[derive(Deserialize)]
#[serde(remote = "ReaderScriptConversion", rename_all = "snake_case")]
enum ScriptConversionJson {
    Original,
    Simplified,
    Traditional,
}

#[derive(Deserialize)]
#[serde(remote = "Underline", rename_all = "snake_case")]
enum UnderlineJson {
    Off,
    Solid,
    Dotted,
}

#[derive(Deserialize)]
#[serde(remote = "UnderlineScope", rename_all = "snake_case")]
enum UnderlineScopeJson {
    TextOnly,
    FullLine,
}

#[derive(Deserialize)]
struct ReaderOpen {
    book_hash: String,
    #[serde(with = "ReaderStyleJson")]
    style: ReaderStyle,
    #[serde(default)]
    font_files: Vec<String>,
}

#[derive(Deserialize)]
struct ReaderHandle {
    handle: u64,
}

#[derive(Deserialize)]
struct Render {
    handle: u64,
    page: Option<u32>,
}

#[derive(Deserialize)]
struct Search {
    handle: u64,
    query: String,
    max_results: Option<usize>,
}

#[derive(Deserialize)]
struct ResolvePages {
    handle: u64,
    xpointers: Vec<String>,
}

#[derive(Deserialize)]
struct Restyle {
    handle: u64,
    #[serde(with = "ReaderStyleJson")]
    style: ReaderStyle,
}

#[derive(Deserialize)]
struct Location {
    handle: u64,
    xpointer: String,
}

#[derive(Deserialize)]
#[serde(remote = "ReaderNoteEdit")]
struct NoteEditJson {
    id: Option<String>,
    #[serde(with = "NoteKindJson")]
    kind: ReaderNoteKind,
    xpointer0: String,
    xpointer1: Option<String>,
    text: Option<String>,
    style: Option<String>,
    color: Option<String>,
    note: String,
}

#[derive(Deserialize)]
#[serde(remote = "ReaderNoteKind", rename_all = "snake_case")]
enum NoteKindJson {
    Annotation,
    Bookmark,
}

#[derive(Deserialize)]
struct SaveNote {
    handle: u64,
    #[serde(with = "NoteEditJson")]
    edit: ReaderNoteEdit,
}

#[derive(Deserialize)]
struct DeleteNote {
    handle: u64,
    note_id: String,
}

#[derive(Deserialize)]
struct SyncPull {
    response_json: String,
}

#[derive(Deserialize)]
struct ScopedPush {
    book_hash: String,
    #[serde(default)]
    progress_only: bool,
}

#[derive(Deserialize)]
struct Cover {
    book_hash: String,
    cover_key: Option<String>,
}

#[derive(Deserialize)]
struct DeleteFile {
    file_key: String,
}

#[derive(Deserialize)]
struct Download {
    book_hash: String,
    file_key: Option<String>,
}

fn session(value: AuthSession) -> Value {
    json!({"user_id": value.user_id, "email": value.email, "expires_at_ms": value.expires_at_ms})
}

fn signed_in(user_id: String, email: Option<String>, expires_at_ms: i64) -> Value {
    json!({"status": "signed_in", "user_id": user_id, "email": email, "expires_at_ms": expires_at_ms})
}

fn book(value: LibraryBook) -> Value {
    json!({
        "book_hash": value.book_hash, "format": value.format, "title": value.title,
        "author": value.author, "local_path": value.local_path, "file_key": value.file_key, "group_id": value.group_id,
        "group_name": value.group_name, "tags": value.tags, "reading_status": value.reading_status,
        "cover_hash": value.cover_hash, "metadata_json": value.metadata_json,
        "current_page": value.current_page, "total_pages": value.total_pages,
        "updated_at_ms": value.updated_at_ms
    })
}

fn position(value: ReaderPosition) -> Value {
    json!({
        "page": value.page, "page_count": value.page_count,
        "xpointer": value.xpointer, "fraction": value.fraction
    })
}

fn note(value: ReaderNote) -> Value {
    json!({
        "id": value.id, "kind": value.kind, "xpointer0": value.xpointer0, "xpointer1": value.xpointer1,
        "cfi": value.cfi, "text": value.text, "style": value.style, "color": value.color, "note": value.note
    })
}

fn summary(value: SyncSummary) -> Value {
    json!({"books": value.books, "configs": value.configs, "notes": value.notes, "stat_pages": value.stat_pages})
}

pub(crate) fn call(sdk: &Sdk, method: &str, request: &str) -> SdkResult<Value> {
    // Even parameterless methods require a JSON object.
    let _: serde_json::Map<String, Value> = parse(request)?;
    Ok(match method {
        "auth_register" => {
            let Credentials { email, password } = parse(request)?;
            match auth_register(sdk, email, password)? {
                RegisterResult::SignedIn {
                    user_id,
                    email,
                    expires_at_ms,
                } => signed_in(user_id, email, expires_at_ms),
                RegisterResult::ConfirmationRequired => json!({"status": "confirmation_required"}),
            }
        }
        "auth_login" => {
            let Credentials { email, password } = parse(request)?;
            session(auth_login(sdk, email, password)?)
        }
        "auth_refresh" => session(auth_refresh(sdk)?),
        "auth_logout" => {
            auth_logout(sdk)?;
            Value::Null
        }
        "auth_current_session" => auth_current_session(sdk)?.map_or(Value::Null, session),
        "pair_start" => {
            let Device {
                device_name,
                device_model,
            } = parse(request)?;
            let value = pair_start(sdk, device_name, device_model)?;
            json!({"pair_code": value.pair_code, "poll_token": value.poll_token, "expires_in": value.expires_in})
        }
        "pair_confirm" => {
            let PairCode { pair_code } = parse(request)?;
            pair_confirm(sdk, pair_code)?;
            Value::Null
        }
        "pair_poll" => {
            let PollToken { poll_token } = parse(request)?;
            match pair_poll(sdk, poll_token)? {
                PairPollResult::Pending => json!({"status": "pending"}),
                PairPollResult::Expired => json!({"status": "expired"}),
                PairPollResult::SignedIn {
                    user_id,
                    email,
                    expires_at_ms,
                } => signed_in(user_id, email, expires_at_ms),
            }
        }
        "library_import_file" => {
            let PathRequest { path } = parse(request)?;
            book(library_import_file(sdk, path)?)
        }
        "library_list" => Value::Array(library_list(sdk)?.into_iter().map(book).collect()),
        "library_info" => json!(library_info(sdk)?),
        "library_reconcile" => json!(library_reconcile(sdk)?),
        "library_update_book" => {
            let PatchRequest { book_hash, patch } = parse(request)?;
            book(library_update_book(sdk, book_hash, patch.into())?)
        }
        "library_delete_book" => {
            let BookRequest { book_hash } = parse(request)?;
            library_delete_book(sdk, book_hash)?;
            Value::Null
        }
        "reader_list_fonts" => json!(reader_list_fonts(sdk)?),
        "reader_import_font" => {
            let PathRequest { path } = parse(request)?;
            json!(reader_import_font(sdk, path)?)
        }
        "reader_open" => {
            let ReaderOpen {
                book_hash,
                style,
                font_files,
            } = parse(request)?;
            let value = reader_open(sdk, book_hash, style, font_files)?;
            json!({
                "handle": value.handle, "resume_failed": value.resume_failed, "page": value.page,
                "page_count": value.page_count, "xpointer": value.xpointer, "fraction": value.fraction
            })
        }
        "reader_close" => {
            let ReaderHandle { handle } = parse(request)?;
            reader_close(sdk, handle)?;
            Value::Null
        }
        "reader_render_page" => {
            let Render { handle, page } = parse(request)?;
            let value = reader_render_page(sdk, handle, page)?;
            json!({
                "width": value.width, "height": value.height, "stride": value.stride,
                "rgba_base64": STANDARD.encode(value.rgba), "page": value.page,
                "page_count": value.page_count, "xpointer": value.xpointer, "fraction": value.fraction
            })
        }
        "reader_page_words" => {
            let Render { handle, page } = parse(request)?;
            json!(reader_page_words(sdk, handle, page)?)
        }
        "reader_search_text" => {
            let Search {
                handle,
                query,
                max_results,
            } = parse(request)?;
            json!(reader_search_text(sdk, handle, &query, max_results)?)
        }
        "reader_resolve_pages" => {
            let ResolvePages { handle, xpointers } = parse(request)?;
            json!(reader_resolve_pages(sdk, handle, &xpointers)?)
        }
        "reader_restyle" => {
            let Restyle { handle, style } = parse(request)?;
            position(reader_restyle(sdk, handle, style)?)
        }
        "reader_goto_xpointer" => {
            let Location { handle, xpointer } = parse(request)?;
            position(reader_goto_xpointer(sdk, handle, xpointer)?)
        }
        "reader_toc" => {
            let ReaderHandle { handle } = parse(request)?;
            Value::Array(reader_toc(sdk, handle)?.into_iter().map(|entry| {
                json!({"title": entry.title, "level": entry.level, "xpointer": entry.xpointer, "page": entry.page})
            }).collect())
        }
        "reader_list_notes" => {
            let ReaderHandle { handle } = parse(request)?;
            Value::Array(
                reader_list_notes(sdk, handle)?
                    .into_iter()
                    .map(note)
                    .collect(),
            )
        }
        "reader_save_note" => {
            let SaveNote { handle, edit } = parse(request)?;
            note(reader_save_note(sdk, handle, edit)?)
        }
        "reader_delete_note" => {
            let DeleteNote { handle, note_id } = parse(request)?;
            reader_delete_note(sdk, handle, note_id)?;
            Value::Null
        }
        "sync_build_push_payload" => json!(sync_build_push_payload(sdk)?),
        "sync_apply_pull_response" => {
            let SyncPull { response_json } = parse(request)?;
            summary(sync_apply_pull_response(sdk, response_json)?)
        }
        "sync_now" => summary(sync_now(sdk)?),
        "sync_pull" => summary(sync_pull(sdk)?),
        "sync_push_book" => {
            let ScopedPush {
                book_hash,
                progress_only,
            } = parse(request)?;
            summary(sync_push_book(sdk, book_hash, progress_only)?)
        }
        "reader_save_progress" => {
            let ReaderHandle { handle } = parse(request)?;
            reader_save_progress(sdk, handle)?;
            Value::Null
        }
        "reader_pull_progress" => {
            let ReaderHandle { handle } = parse(request)?;
            position(reader_pull_progress(sdk, handle)?)
        }
        "storage_list_books" => json!(storage_list_books(sdk)?),
        "storage_book_cover" => {
            let Cover {
                book_hash,
                cover_key,
            } = parse(request)?;
            json!(storage_book_cover(sdk, book_hash, cover_key)?.map(|bytes| STANDARD.encode(bytes)))
        }
        "storage_upload_cover" => {
            let BookRequest { book_hash } = parse(request)?;
            storage_upload_cover(sdk, book_hash)?;
            Value::Null
        }
        "storage_delete_file" => {
            let DeleteFile { file_key } = parse(request)?;
            storage_delete_file(sdk, file_key)?;
            Value::Null
        }
        "storage_quota" => {
            let value = storage_quota(sdk)?;
            json!({"usage": value.usage, "quota": value.quota})
        }
        "storage_upload_book" => {
            let BookRequest { book_hash } = parse(request)?;
            json!(storage_upload_book(sdk, book_hash)?)
        }
        "storage_download_book" => {
            let Download {
                book_hash,
                file_key,
            } = parse(request)?;
            json!(storage_download_book(sdk, book_hash, file_key)?)
        }
        _ => return Err(SdkError::Invalid("unknown SDK method".into())),
    })
}
