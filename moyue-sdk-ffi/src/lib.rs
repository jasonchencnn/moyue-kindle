//! C ABI for the SDK's JSON requests, with owned responses and opaque profile handles.

// A library without an engine only fails when a reader opens a book on the device, so the
// feature set is rejected at build time instead of shipping an empty shell.
#[cfg(not(any(feature = "crengine", feature = "moyue-engine")))]
compile_error!(
    "moyue-sdk-ffi must embed a reader engine: enable `moyue-engine` (default) or `crengine`"
);

mod dispatch;

use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::panic::catch_unwind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use moyue_sdk::api::{
    library::LibraryDirectories, sdk_open_with_directories, SdkDirectories, SdkOptions,
};
use moyue_sdk::{Sdk, SdkError, SdkResult};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Default)]
struct Profiles {
    next: u64,
    entries: HashMap<u64, Arc<Sdk>>,
}

static PROFILES: OnceLock<Mutex<Profiles>> = OnceLock::new();

fn profiles() -> SdkResult<std::sync::MutexGuard<'static, Profiles>> {
    PROFILES
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| SdkError::Data("profile registry is unavailable".into()))
}

#[derive(Deserialize)]
struct OpenRequest {
    database_path: String,
    api_base: String,
    auth_base: String,
    anon_key: Option<String>,
    managed_books_dir: Option<PathBuf>,
    #[serde(default)]
    associated_books_dirs: Vec<PathBuf>,
    fonts_dir: Option<PathBuf>,
}

unsafe fn string_from_c<'a>(ptr: *const c_char) -> SdkResult<&'a str> {
    if ptr.is_null() {
        return Err(SdkError::Invalid("missing string argument".into()));
    }
    // SAFETY: Each public ABI caller guarantees a readable, NUL-terminated string.
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .map_err(|_| SdkError::Invalid("argument must be UTF-8".into()))
}

fn error_response(error: SdkError) -> Value {
    let code = match &error {
        SdkError::Invalid(_) => "invalid",
        SdkError::NotFound(_) => "not_found",
        SdkError::NotAuthenticated => "not_authenticated",
        SdkError::AccountMismatch => "account_mismatch",
        SdkError::HttpStatus(_) => "http",
        SdkError::InsufficientStorageQuota => "insufficient_storage_quota",
        SdkError::Network(_) => "network",
        SdkError::Data(_) => "data",
        SdkError::Database(_) => "database",
        SdkError::Io(_) => "io",
        SdkError::Engine(_) => "engine",
    };
    // Network diagnostics from transport libraries can contain presigned URLs.
    let message = if matches!(error, SdkError::Network(_)) {
        "network request failed".to_string()
    } else {
        error.to_string()
    };
    let mut value = json!({"code": code, "message": message});
    match error {
        SdkError::HttpStatus(status) => value["status"] = json!(status),
        SdkError::InsufficientStorageQuota => value["status"] = json!(403),
        _ => {}
    }
    json!({"ok": false, "error": value})
}

fn respond(operation: impl FnOnce() -> SdkResult<Value> + std::panic::UnwindSafe) -> *mut c_char {
    let result = catch_unwind(operation);
    let response = match result {
        Ok(Ok(data)) => json!({"ok": true, "data": data}),
        Ok(Err(error)) => error_response(error),
        Err(_) => {
            json!({"ok": false, "error": {"code": "panic", "message": "native SDK panicked"}})
        }
    };
    // JSON serialization escapes embedded NULs.
    CString::new(response.to_string()).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Open one SDK profile and return its numeric handle in the JSON envelope.
///
/// # Safety
/// `request` must point to a readable, NUL-terminated UTF-8 string during the call.
#[no_mangle]
pub unsafe extern "C" fn sdk_open(request: *const c_char) -> *mut c_char {
    respond(|| {
        // SAFETY: The ABI caller supplies the string for this call.
        let request: OpenRequest = dispatch::parse(unsafe { string_from_c(request) }?)?;
        let profile = sdk_open_with_directories(
            request.database_path,
            SdkOptions {
                api_base: request.api_base,
                auth_base: request.auth_base,
                anon_key: request.anon_key,
            },
            SdkDirectories {
                library: LibraryDirectories {
                    managed_books_dir: request.managed_books_dir,
                    associated_books_dirs: request.associated_books_dirs,
                },
                fonts_dir: request.fonts_dir,
            },
        )?;
        let mut profiles = profiles()?;
        let handle = profiles
            .next
            .checked_add(1)
            .ok_or_else(|| SdkError::Invalid("profile handle space exhausted".into()))?;
        profiles.next = handle;
        profiles.entries.insert(handle, Arc::new(profile));
        Ok(json!(handle))
    })
}

/// Invoke an SDK method by name, using a JSON request and response.
///
/// # Safety
/// `method` and `request` must point to readable, NUL-terminated UTF-8 strings for this call.
#[no_mangle]
pub unsafe extern "C" fn sdk_call(
    handle: u64,
    method: *const c_char,
    request: *const c_char,
) -> *mut c_char {
    respond(|| {
        // SAFETY: Both strings are provided by the ABI caller for this call.
        let (method, request) = unsafe { (string_from_c(method)?, string_from_c(request)?) };
        let sdk = profiles()?
            .entries
            .get(&handle)
            .cloned()
            .ok_or_else(|| SdkError::NotFound("unknown profile handle".into()))?;
        dispatch::call(&sdk, method, request)
    })
}

/// Release a profile. Calls already holding the profile may finish.
#[no_mangle]
pub extern "C" fn sdk_close(handle: u64) -> *mut c_char {
    respond(|| {
        let profile = profiles()?.entries.remove(&handle);
        profile.ok_or_else(|| SdkError::NotFound("unknown profile handle".into()))?;
        Ok(Value::Null)
    })
}

/// Release a response. A null pointer is accepted.
///
/// # Safety
/// A non-null pointer must be a response from this library, freed exactly once.
#[no_mangle]
pub unsafe extern "C" fn sdk_string_free(response: *mut c_char) {
    if !response.is_null() {
        // SAFETY: The ABI caller transfers the unique CString allocated by respond.
        drop(unsafe { CString::from_raw(response) });
    }
}

#[cfg(test)]
mod tests;
