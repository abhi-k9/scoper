//! Private, release-matched ABI for LuaJIT. Lua owns the handle through ffi.gc.
use scoper::{Matcher, Snapshot, validate_path};
use std::{ffi::c_void, panic::catch_unwind, ptr, slice, str};

#[unsafe(no_mangle)]
pub extern "C" fn scoper_matcher_abi() -> u32 {
    1
}

// SAFETY: caller keeps the specified byte buffer alive for the duration of the call.
unsafe fn text<'a>(data: *const u8, len: usize) -> Result<&'a str, String> {
    if data.is_null() || len > isize::MAX as usize {
        return Err("invalid byte buffer".into());
    }
    str::from_utf8(unsafe { slice::from_raw_parts(data, len) })
        .map_err(|_| "path must be UTF-8".into())
}

/// # Safety
/// Input pointers must address their declared lengths. An error buffer with positive
/// capacity must be writable. The returned handle must be released exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_matcher_new(
    root: *const u8,
    root_len: usize,
    snapshot: *const u8,
    snapshot_len: usize,
    error: *mut u8,
    capacity: usize,
) -> *mut c_void {
    let result = catch_unwind(|| {
        if snapshot_len > 1024 * 1024 {
            return Err("snapshot exceeds 1 MiB".into());
        }
        let root = unsafe { text(root, root_len) }?;
        let source = unsafe { text(snapshot, snapshot_len) }?;
        let snapshot: Snapshot = serde_json::from_str(source).map_err(|e| e.to_string())?;
        Matcher::compile(root, snapshot)
    })
    .unwrap_or_else(|_| Err("matcher compilation failed".into()));
    match result {
        Ok(matcher) => Box::into_raw(Box::new(matcher)).cast(),
        Err(reason) => {
            if !error.is_null() && capacity > 0 {
                let n = reason.len().min(capacity - 1);
                unsafe {
                    ptr::copy_nonoverlapping(reason.as_ptr(), error, n);
                    error.add(n).write(0);
                }
            }
            ptr::null_mut()
        }
    }
}

/// # Safety
/// Handle must be a live handle from this release. Path must cover len bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_matcher_test(
    handle: *const c_void,
    path: *const u8,
    len: usize,
    directory: bool,
) -> i32 {
    catch_unwind(|| {
        let Some(m) = (unsafe { handle.cast::<Matcher>().as_ref() }) else {
            return -1;
        };
        let Ok(s) = (unsafe { text(path, len) }) else {
            return -1;
        };
        if validate_path(s).is_err() {
            return -1;
        }
        i32::from(if directory {
            m.excluded_directory(s)
        } else {
            m.matches(s)
        })
    })
    .unwrap_or(-1)
}

/// # Safety
/// A non-null handle must come from scoper_matcher_new and have no remaining users.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_matcher_free(handle: *mut c_void) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle.cast::<Matcher>()) });
    }
}

/// # Safety
/// The buffer must be readable for len bytes. Release the returned UTF-8 JSON
/// string with scoper_cdb_free_v1 exactly once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_cdb_prepare_v1(
    input: *const u8,
    len: usize,
) -> *mut std::ffi::c_char {
    use serde_json::{Value, json};
    let result = catch_unwind(|| -> Result<Value, String> {
        if len > 1024 * 1024 {
            return Err("worker request exceeds 1 MiB".into());
        }
        let v: Value =
            serde_json::from_str(unsafe { text(input, len) }?).map_err(|e| e.to_string())?;
        let field = |k: &str| v[k].as_str().ok_or_else(|| format!("missing {k}"));
        let snapshot = v
            .get("snapshot")
            .map(|s| serde_json::from_value(s.clone()))
            .transpose()
            .map_err(|e| e.to_string())?;
        scoper::database::captured(field("root")?, field("source")?, field("cache")?, snapshot)
            .map_err(|(code, s)| format!("{code}: {s}"))
    })
    .unwrap_or_else(|_| Err("worker panicked".into()));
    let reply = match result {
        Ok(result) => json!({"result":result}),
        Err(e) => json!({"error":e}),
    };
    std::ffi::CString::new(reply.to_string())
        .unwrap()
        .into_raw()
}

/// # Safety
/// ptr must be a live string returned by scoper_cdb_prepare_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_cdb_free_v1(ptr: *mut std::ffi::c_char) {
    if !ptr.is_null() {
        drop(unsafe { std::ffi::CString::from_raw(ptr) });
    }
}

/// Synchronous state transactions for the editor's trusted, local store.
/// # Safety
/// The input buffer must cover len bytes. Free the returned string once with
/// scoper_state_free_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_state_v1(input: *const u8, len: usize) -> *mut std::ffi::c_char {
    use serde_json::{Value, json};
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        project_root: String,
        legacy_dir: std::path::PathBuf,
        op: String,
        input: Value,
        if_version: Option<String>,
    }
    let outcome = catch_unwind(|| {
        if len > 1024 * 1024 {
            return Err(("request_too_large", "request exceeds 1 MiB".into()));
        }
        let raw = unsafe { text(input, len) }.map_err(|s| ("invalid_input", s))?;
        let r: Request = serde_json::from_str(raw).map_err(|e| ("invalid_input", e.to_string()))?;
        if !matches!(
            r.op.as_str(),
            "state.read" | "state.replace" | "state.recovery-plan" | "state.recover"
        ) {
            return Err((
                "unsupported_operation",
                "expected an editor state operation".into(),
            ));
        }
        scoper::state::execute_with_legacy_dir(
            &r.project_root,
            &r.op,
            r.input,
            r.if_version.as_deref(),
            Some(r.legacy_dir),
        )
    })
    .unwrap_or_else(|_| Err(("io_error", "state transaction failed".into())));
    let reply = match outcome {
        Ok(result) => json!({"result": result}),
        Err((code, message)) => json!({"error": {"code":code,"message":message}}),
    };
    std::ffi::CString::new(reply.to_string())
        .unwrap()
        .into_raw()
}

/// # Safety
/// ptr must be null or a live string returned by scoper_state_v1.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn scoper_state_free_v1(ptr: *mut std::ffi::c_char) {
    if !ptr.is_null() {
        drop(unsafe { std::ffi::CString::from_raw(ptr) });
    }
}
