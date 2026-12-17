use super::*;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

const BASE: &str = "http://127.0.0.1:1";

fn decode(pointer: *mut c_char) -> Value {
    assert!(!pointer.is_null());
    // SAFETY: The pointer came from the ABI and this function owns it.
    let value = unsafe {
        let parsed = serde_json::from_slice(CStr::from_ptr(pointer).to_bytes());
        sdk_string_free(pointer);
        parsed
    };
    value.unwrap()
}

fn open(path: &std::path::Path, base: &str) -> u64 {
    let request = CString::new(
        json!({
            "database_path": path, "api_base": format!("{base}/api"), "auth_base": base
        })
        .to_string(),
    )
    .unwrap();
    // SAFETY: request is NUL-terminated and lives until sdk_open returns.
    decode(unsafe { sdk_open(request.as_ptr()) })["data"]
        .as_u64()
        .unwrap()
}

fn call(profile: u64, method: &str, args: Value) -> Value {
    let method = CString::new(method).unwrap();
    let args = CString::new(args.to_string()).unwrap();
    // SAFETY: Both strings are valid and live through sdk_call.
    decode(unsafe { sdk_call(profile, method.as_ptr(), args.as_ptr()) })
}

fn ok(profile: u64, method: &str, args: Value) -> Value {
    let result = call(profile, method, args);
    assert_eq!(result["ok"], true, "{result}");
    result["data"].clone()
}

#[test]
fn profile_lifecycle_and_invalid_arguments() {
    let dir = tempfile::tempdir().unwrap();
    let profile = open(&dir.path().join("profile.sqlite3"), BASE);
    assert_eq!(ok(profile, "auth_current_session", json!({})), Value::Null);
    assert_eq!(ok(profile, "library_list", json!({})), json!([]));
    assert_eq!(
        call(profile, "storage_quota", json!({}))["error"]["code"],
        "not_authenticated"
    );
    assert_eq!(
        call(profile, "reader_open", json!({"book_hash": "missing"}))["error"]["code"],
        "invalid"
    );
    assert_eq!(
        call(profile, "reader_toc", json!({"handle": 987}))["error"]["code"],
        "not_found"
    );
    assert_eq!(
        call(profile, "unknown_method", json!({}))["error"]["code"],
        "invalid"
    );
    assert_eq!(decode(sdk_close(profile))["ok"], true);
    assert_eq!(
        call(profile, "library_list", json!({}))["error"]["code"],
        "not_found"
    );
    // SAFETY: A null request is explicitly rejected by the ABI.
    assert_eq!(
        decode(unsafe { sdk_open(std::ptr::null()) })["error"]["code"],
        "invalid"
    );
}

#[test]
fn library_changes_and_sync_payload_use_the_real_sqlite_profile() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("光的边界.txt");
    std::fs::write(&path, "First page\n\nAn illuminated stairway.").unwrap();
    let db = temp.path().join("local.sqlite");
    let handle = open(&db, BASE);
    let book = ok(handle, "library_import_file", json!({"path": path}));
    let hash = book["book_hash"].as_str().unwrap();
    assert_eq!(hash.len(), 32);
    assert_eq!(book["format"], "TXT");
    assert_eq!(
        ok(
            handle,
            "library_update_book",
            json!({"book_hash": hash, "patch": {"title": "石阶", "tags": ["建筑"]}}),
        )["title"],
        "石阶"
    );
    let wire = ok(handle, "sync_build_push_payload", json!({}));
    assert!(wire.as_str().unwrap().contains(hash));
    assert_eq!(decode(sdk_close(handle))["ok"], true);

    let handle = open(&db, BASE);
    assert_eq!(
        ok(handle, "library_list", json!({}))[0]["tags"],
        json!(["建筑"])
    );
    ok(handle, "library_delete_book", json!({"book_hash": hash}));
    assert_eq!(ok(handle, "library_list", json!({})), json!([]));
    assert_eq!(decode(sdk_close(handle))["ok"], true);
}

#[test]
fn quota_rejection_envelope_has_stable_code_message_and_status() {
    assert_eq!(
        error_response(SdkError::InsufficientStorageQuota),
        json!({
            "ok": false,
            "error": {
                "code": "insufficient_storage_quota",
                "message": "Insufficient storage quota",
                "status": 403
            }
        })
    );
    assert_eq!(
        error_response(SdkError::HttpStatus(403))["error"]["code"],
        "http"
    );
}

#[test]
fn auth_pair_and_quota_reach_the_sdk_network_contract() {
    let daemon = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", daemon.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let routes = [
            (
                "POST /auth/v1/token?grant_type=password ",
                "200 OK",
                json!({
                    "access_token": "local-test-token", "refresh_token": "local-test-refresh",
                    "user": {"id": "contract-test", "email": "reader@example.test"},
                    "expires_in": 3600
                }),
            ),
            (
                "GET /api/storage/stats ",
                "200 OK",
                json!({"usedBytes": 123, "quotaBytes": 104857600}),
            ),
            (
                "POST /api/storage/upload ",
                "403 Forbidden",
                json!({"error": "Insufficient storage quota"}),
            ),
            (
                "GET /api/storage/stats ",
                "200 OK",
                json!({"usedBytes": 123, "quotaBytes": 1073741824}),
            ),
            (
                "POST /api/device/pair/confirm ",
                "200 OK",
                json!({"ok": true}),
            ),
        ];
        for (route, status, data) in routes {
            let (socket, _) = daemon.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut stream = BufReader::new(socket);
            let mut line = String::new();
            stream.read_line(&mut line).unwrap();
            assert!(line.starts_with(route), "{line}");
            let mut length = 0;
            let mut authorized = false;
            loop {
                line.clear();
                stream.read_line(&mut line).unwrap();
                assert!(!line.is_empty(), "request headers ended early");
                if line == "\r\n" {
                    break;
                }
                let header = line.trim().to_ascii_lowercase();
                if let Some(value) = header.strip_prefix("content-length: ") {
                    length = value.parse().unwrap();
                }
                authorized |= header == "authorization: bearer local-test-token";
            }
            let mut body = vec![0; length];
            stream.read_exact(&mut body).unwrap();
            if route.contains("/api/") {
                assert!(authorized);
            }
            if route.contains("pair/confirm") {
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap()["pair_code"],
                    "81XJ-4Q2P"
                );
            }
            let body = data.to_string();
            write!(
                stream.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            )
            .unwrap();
        }
    });
    let temp = tempfile::tempdir().unwrap();
    let handle = open(&temp.path().join("network.sqlite"), &base);
    let session = ok(
        handle,
        "auth_login",
        json!({"email": "reader@example.test", "password": "test-only"}),
    );
    assert_eq!(session["user_id"], "contract-test");
    assert!(session.get("access_token").is_none());
    assert_eq!(
        ok(handle, "storage_quota", json!({})),
        json!({"usage": 123, "quota": 104857600})
    );
    let path = temp.path().join("reader.txt");
    std::fs::write(&path, "Local book.").unwrap();
    let book = ok(handle, "library_import_file", json!({"path": path}));
    assert_eq!(
        call(
            handle,
            "storage_upload_book",
            json!({"book_hash": book["book_hash"]})
        ),
        error_response(SdkError::InsufficientStorageQuota),
    );
    assert_eq!(
        ok(handle, "storage_quota", json!({})),
        json!({"usage": 123, "quota": 1073741824})
    );
    ok(handle, "pair_confirm", json!({"pair_code": "81XJ4Q2P"}));
    assert_eq!(decode(sdk_close(handle))["ok"], true);
    server.join().unwrap();
}

#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn reader_can_render_and_save_an_annotation() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("reader.txt");
    std::fs::write(
        &path,
        "First chapter\n\nA reader opens a book.\n\n".repeat(35),
    )
    .unwrap();
    let handle = open(&temp.path().join("reader.sqlite"), BASE);
    let book = ok(handle, "library_import_file", json!({"path": path}));
    let opened = ok(
        handle,
        "reader_open",
        json!({
            "book_hash": book["book_hash"],
            "style": {
                "width": 400, "height": 500, "font_size_px": 20, "line_spacing_percent": 160,
                "margin_horizontal_px": 30, "margin_vertical_px": 28, "font_face": "", "dpi": 96,
                "theme": "xuan_white"
            }
        }),
    );
    let reader = opened["handle"].as_u64().unwrap();
    let frame = ok(
        handle,
        "reader_render_page",
        json!({"handle": reader, "page": 1}),
    );
    let pixels = STANDARD
        .decode(frame["rgba_base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(pixels.len(), 400 * 500 * 4);
    let anchor = &frame["xpointer"];
    assert!(anchor.as_str().is_some_and(|value| !value.is_empty()));
    let saved = ok(
        handle,
        "reader_save_note",
        json!({
            "handle": reader,
            "edit": {"kind": "annotation", "xpointer0": anchor, "xpointer1": anchor, "note": "边注"}
        }),
    );
    assert_eq!(
        ok(handle, "reader_list_notes", json!({"handle": reader}))[0],
        saved
    );
    assert_eq!(ok(handle, "library_list", json!({}))[0]["current_page"], 2);
    ok(handle, "reader_close", json!({"handle": reader}));
    assert_eq!(decode(sdk_close(handle))["ok"], true);
}

#[cfg(any(feature = "crengine", feature = "moyue-engine"))]
#[test]
fn text_commands_and_two_readers_keep_independent_positions() {
    let temp = tempfile::tempdir().unwrap();
    let profile = open(&temp.path().join("parallel.sqlite"), BASE);
    let open_book = |name: &str, text: &str| -> u64 {
        let path = temp.path().join(name);
        std::fs::write(&path, text.repeat(65)).unwrap();
        let book = ok(profile, "library_import_file", json!({"path": path}));
        ok(
            profile,
            "reader_open",
            json!({
                "book_hash": book["book_hash"],
                "style": {
                    "width": 400, "height": 500, "font_size_px": 20,
                    "line_spacing_percent": 160, "margin_horizontal_px": 28,
                    "margin_vertical_px": 28, "font_face": "", "dpi": 96, "theme": "xuan_white"
                }
            }),
        )["handle"]
            .as_u64()
            .unwrap()
    };
    let primary = open_book("primary.txt", "Main bookmark and 河流.\n\n");
    let secondary = open_book("secondary.txt", "Second library and 山林.\n\n");
    assert_ne!(primary, secondary);
    let primary_words = ok(
        profile,
        "reader_page_words",
        json!({"handle": primary, "page": 1}),
    );
    assert!(primary_words
        .as_array()
        .unwrap()
        .iter()
        .any(|word| word["text"] == "Main" && word["rects"][0]["width"].as_i64().unwrap() > 0));
    let hits = ok(
        profile,
        "reader_search_text",
        json!({
            "handle": secondary, "query": "SECOND LIBRARY", "max_results": 3
        }),
    );
    assert_eq!(hits.as_array().unwrap().len(), 3);
    assert!(hits[0]["rects"]
        .as_array()
        .is_some_and(|rects| !rects.is_empty()));
    assert_eq!(
        ok(
            profile,
            "reader_resolve_pages",
            json!({
                "handle": secondary, "xpointers": [&hits[0]["xpointer"]]
            })
        )[0],
        hits[0]["page"]
    );
    assert_eq!(
        ok(
            profile,
            "reader_search_text",
            json!({
                "handle": primary, "query": "SECOND LIBRARY"
            })
        ),
        json!([])
    );
    assert_eq!(
        call(profile, "reader_page_words", json!({"handle": 999}))["error"]["code"],
        "not_found"
    );

    ok(
        profile,
        "reader_render_page",
        json!({"handle": primary, "page": 1}),
    );
    assert_eq!(
        ok(profile, "reader_render_page", json!({"handle": secondary}))["page"],
        0
    );
    ok(
        profile,
        "reader_render_page",
        json!({"handle": secondary, "page": 2}),
    );
    assert_eq!(
        ok(profile, "reader_render_page", json!({"handle": primary}))["page"],
        1
    );
    ok(profile, "reader_close", json!({"handle": secondary}));
    assert_eq!(
        ok(profile, "reader_render_page", json!({"handle": primary}))["page"],
        1
    );
    assert_eq!(decode(sdk_close(profile))["ok"], true);
}

#[test]
fn managed_library_info_reconcile_and_fonts_work_through_c_abi() {
    let temp = tempfile::tempdir().unwrap();
    let external = temp.path().join("external");
    std::fs::create_dir_all(&external).unwrap();
    let source = external.join("三体.txt");
    std::fs::write(&source, "给岁月以文明，而不是给文明以岁月。\n\n").unwrap();

    let db = temp.path().join("managed.sqlite3");
    let handle = open(&db, BASE);
    let imported = ok(handle, "library_import_file", json!({"path": source}));
    let managed_path = imported["local_path"].as_str().unwrap().to_owned();
    assert!(managed_path.contains("books"));
    std::fs::remove_file(&source).unwrap();

    let info = ok(handle, "library_info", json!({}));
    assert_eq!(info["local_count"], 1);
    assert_eq!(info["mapped_cloud_count"], 0);
    assert!(info["managed_books_dir"]
        .as_str()
        .is_some_and(|dir| dir.ends_with("books")));

    let reconciled = ok(handle, "library_reconcile", json!({}));
    assert_eq!(reconciled, info);

    let fonts = ok(handle, "reader_list_fonts", json!({}));
    assert!(fonts.is_array());
    assert_eq!(decode(sdk_close(handle))["ok"], true);

    let reopened = open(&db, BASE);
    let listed = ok(reopened, "library_list", json!({}));
    assert_eq!(listed[0]["local_path"], managed_path);
    assert_eq!(decode(sdk_close(reopened))["ok"], true);
}

/// Regression for the Android "reader requires the crengine or moyue-engine feature" build:
/// the default feature set (used by every default build, including Android arm64) must embed
/// an engine and open a book through the C ABI instead of returning the empty-shell error.
#[test]
fn default_build_embeds_an_engine_and_opens_a_book_through_the_abi() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("engine.txt");
    std::fs::write(
        &path,
        "First chapter\n\nA reader opens a book.\n\n".repeat(35),
    )
    .unwrap();
    let handle = open(&temp.path().join("engine.sqlite"), BASE);
    let book = ok(handle, "library_import_file", json!({"path": path}));
    let opened = call(
        handle,
        "reader_open",
        json!({
            "book_hash": book["book_hash"],
            "style": {
                "width": 400, "height": 500, "font_size_px": 20, "line_spacing_percent": 160,
                "margin_horizontal_px": 30, "margin_vertical_px": 28, "font_face": "", "dpi": 96,
                "theme": "xuan_white"
            }
        }),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    let reader = opened["data"]["handle"].as_u64().unwrap();
    let frame = ok(
        handle,
        "reader_render_page",
        json!({"handle": reader, "page": 1}),
    );
    assert!(frame["rgba_base64"]
        .as_str()
        .is_some_and(|value| !value.is_empty()));
    ok(handle, "reader_close", json!({"handle": reader}));
    assert_eq!(decode(sdk_close(handle))["ok"], true);
}

#[cfg(feature = "moyue-engine")]
#[test]
fn reader_style_ffi_supports_new_typesetting_fields_and_legacy_json_compat() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cjk_typeset.txt");
    std::fs::write(
        &path,
        "第一章 简体繁体与竖排测试\n\n中国汉字阅读器排版效果测试，支持竖排、繁简转换与正文引导线。\n\n"
            .repeat(18),
    )
    .unwrap();
    let profile = open(&temp.path().join("typeset.sqlite"), BASE);
    let book = ok(profile, "library_import_file", json!({"path": path}));
    let hash = book["book_hash"].clone();

    // Legacy JSON omitting all newly added fields must still open cleanly.
    let legacy_style = json!({
        "width": 440,
        "height": 600,
        "font_size_px": 26,
        "line_spacing_percent": 160,
        "margin_horizontal_px": 28,
        "margin_vertical_px": 28,
        "font_face": "",
        "dpi": 160,
        "theme": "xuan_white"
    });
    let opened = ok(
        profile,
        "reader_open",
        json!({"book_hash": hash, "style": legacy_style}),
    );
    let reader = opened["handle"].as_u64().unwrap();
    let legacy_frame = STANDARD
        .decode(
            ok(
                profile,
                "reader_render_page",
                json!({"handle": reader, "page": 0}),
            )["rgba_base64"]
                .as_str()
                .unwrap(),
        )
        .unwrap();

    // Full new JSON payload with script_conversion=traditional, underline=solid, full_line.
    let full_style = json!({
        "width": 440,
        "height": 600,
        "font_size_px": 26,
        "line_spacing_percent": 160,
        "margin_horizontal_px": 28,
        "margin_vertical_px": 28,
        "font_face": "",
        "fallback_font_faces": [],
        "dpi": 160,
        "user_css": null,
        "theme": "pine_soot_night",
        "fine_typesetting": true,
        "embedded_styles": true,
        "embedded_fonts": false,
        "font_weight": 600,
        "force_bw_text": true,
        "vertical": false,
        "first_line_indent_em": 1.5,
        "paragraph_spacing_em": 0.5,
        "letter_spacing_em": 0.05,
        "punctuation_trim": true,
        "script_conversion": "traditional",
        "underline": "solid",
        "underline_scope": "full_line"
    });
    ok(
        profile,
        "reader_restyle",
        json!({"handle": reader, "style": full_style}),
    );
    let words = ok(
        profile,
        "reader_page_words",
        json!({"handle": reader, "page": 0}),
    );
    let joined: String = words
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|word| word["text"].as_str())
        .collect();
    assert!(
        joined.contains('國') || joined.contains('漢') || joined.contains('體'),
        "expected Traditional script via FFI, got {joined}"
    );
    let trad_frame = STANDARD
        .decode(
            ok(
                profile,
                "reader_render_page",
                json!({"handle": reader, "page": 0}),
            )["rgba_base64"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
    assert_ne!(trad_frame, legacy_frame);

    // Restyle with vertical=true, script_conversion=simplified, underline=dotted, text_only.
    let vertical_style = json!({
        "width": 440,
        "height": 600,
        "font_size_px": 26,
        "line_spacing_percent": 160,
        "margin_horizontal_px": 28,
        "margin_vertical_px": 28,
        "font_face": "",
        "dpi": 160,
        "theme": "xuan_white",
        "fine_typesetting": false,
        "vertical": true,
        "script_conversion": "simplified",
        "underline": "dotted",
        "underline_scope": "text_only"
    });
    ok(
        profile,
        "reader_restyle",
        json!({"handle": reader, "style": vertical_style}),
    );
    let vertical_frame = STANDARD
        .decode(
            ok(
                profile,
                "reader_render_page",
                json!({"handle": reader, "page": 0}),
            )["rgba_base64"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
    assert_ne!(vertical_frame, legacy_frame);

    // Invalid enum value must be rejected with invalid error code.
    let bad = call(
        profile,
        "reader_restyle",
        json!({
            "handle": reader,
            "style": {
                "width": 440, "height": 600, "font_size_px": 26, "line_spacing_percent": 160,
                "margin_horizontal_px": 28, "margin_vertical_px": 28, "font_face": "", "dpi": 160,
                "theme": "xuan_white", "script_conversion": "unsupported"
            }
        }),
    );
    assert_eq!(bad["error"]["code"], "invalid");

    ok(profile, "reader_close", json!({"handle": reader}));
    assert_eq!(decode(sdk_close(profile))["ok"], true);
}
