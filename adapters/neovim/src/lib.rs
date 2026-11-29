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
