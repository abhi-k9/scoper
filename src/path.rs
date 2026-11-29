//! Logical path identities used by Scoper. Directory links retain their spelling.
use std::borrow::Cow;

pub(crate) fn has_glob(s: &str) -> bool {
    s.contains(['*', '?', '[', '{'])
}

fn drive(s: &str) -> bool {
    s.as_bytes().get(1) == Some(&b':') && s.as_bytes()[0].is_ascii_alphabetic()
}

fn volume(s: &str) -> &str {
    if drive(s) {
        &s[..2]
    } else if let Some(rest) = s.strip_prefix("//") {
        let end = rest
            .match_indices('/')
            .nth(1)
            .map_or(s.len(), |(i, _)| i + 2);
        &s[..end]
    } else {
        ""
    }
}

pub(crate) fn absolute(s: &str, windows: bool) -> bool {
    if windows {
        s.starts_with("//") || (drive(s) && s.as_bytes().get(2) == Some(&b'/'))
    } else {
        s.starts_with('/')
    }
}

fn separators(path: &str, windows: bool) -> Cow<'_, str> {
    if windows {
        Cow::Owned(path.replace('\\', "/"))
    } else {
        Cow::Borrowed(path)
    }
}

pub(crate) fn normalize(path: &str, windows: bool) -> String {
    let spelling = separators(path, windows);
    let mut text = spelling.as_ref();
    let mut unc = String::new();
    if windows && (text.starts_with("//?/") || text.starts_with("//./")) {
        let tail = &text[4..];
        if tail
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case("UNC/"))
        {
            unc.push_str("//");
            unc.push_str(&tail[4..]);
            text = &unc;
        } else if drive(tail) {
            text = tail;
        }
    }
    let prefix = if windows { volume(text) } else { "" };
    let tail = &text[prefix.len()..];
    let rooted = tail.starts_with('/') || prefix.starts_with("//");
    let mut parts = Vec::new();
    for part in tail.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            ".." if rooted => {}
            _ => parts.push(part),
        }
    }
    let mut result = prefix.to_owned();
    if drive(prefix) {
        result.make_ascii_lowercase();
    }
    if rooted && (!parts.is_empty() || !prefix.starts_with("//")) {
        result.push('/');
        if !windows && text.starts_with("//") && !text.starts_with("///") {
            result.push('/');
        }
    }
    result.push_str(&parts.join("/"));
    if result.is_empty() && !path.is_empty() {
        result.push('.');
    }
    result
}

pub(crate) fn resolve(path: &str, root: &str, windows: bool) -> String {
    let path = separators(path, windows);
    let expanded;
    let mut p = path.as_ref();
    if (p == "~" || p.starts_with("~/"))
        && let Some(home) = std::env::var_os(if windows { "USERPROFILE" } else { "HOME" })
        && let Some(home) = home.to_str()
    {
        expanded = format!("{}{}", home, &p[1..]);
        p = &expanded;
    }
    let p = normalize(p, windows);
    if p.is_empty() || absolute(&p, windows) {
        return p;
    }
    let mut base = root.to_owned();
    let mut rel = p.as_str();
    if windows {
        if p.starts_with('/') {
            return normalize(&format!("{}{p}", volume(root)), true);
        }
        if drive(&p) {
            let d = &p[..2];
            if !volume(root).eq_ignore_ascii_case(d) {
                base = format!("{d}/");
                #[cfg(windows)]
                if let Ok(cwd) = std::path::absolute(format!("{d}.")) {
                    base = cwd.to_string_lossy().into_owned();
                }
            }
            rel = &p[2..];
        }
    }
    normalize(&format!("{}/{rel}", base.trim_end_matches('/')), windows)
}

#[derive(Default)]
pub(crate) struct Aliases {
    #[cfg(windows)]
    prefixes: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl Aliases {
    pub(crate) fn key(&self, mut path: String, windows: bool) -> String {
        #[cfg(windows)]
        if windows && let Some(end) = short_prefix_end(&path) {
            let prefix = &path[..end];
            let mut cache = self
                .prefixes
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let expanded = cache
                .entry(prefix.to_owned())
                .or_insert_with(|| long_spelling(prefix).unwrap_or_else(|| prefix.to_owned()));
            path = format!("{expanded}{}", &path[end..]);
        }
        if windows {
            path.make_ascii_lowercase();
        }
        path
    }
}

#[cfg(windows)]
fn short_prefix_end(path: &str) -> Option<usize> {
    if !path.contains('~') {
        return None;
    }
    let mut end = 0;
    let mut pos = 0;
    for part in path.split('/') {
        pos += part.len();
        if !has_glob(part)
            && part
                .as_bytes()
                .windows(2)
                .any(|x| x[0] == b'~' && x[1].is_ascii_digit())
        {
            end = pos;
        }
        pos += 1;
    }
    (end != 0).then_some(end)
}

#[cfg(windows)]
fn long_spelling(path: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetLongPathNameW;
    let input: Vec<u16> = path
        .replace('/', "\\")
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // Both buffers are owned here; the API reports required capacity including the terminator.
    unsafe {
        let size = GetLongPathNameW(input.as_ptr(), std::ptr::null_mut(), 0);
        if size == 0 || size > 32768 {
            return None;
        }
        let mut buffer = vec![0u16; size as usize];
        let written = GetLongPathNameW(input.as_ptr(), buffer.as_mut_ptr(), size);
        if written == 0 || written >= size {
            return None;
        }
        let long = String::from_utf16(&buffer[..written as usize]).ok()?;
        Some(normalize(&long, true))
    }
}

pub(crate) fn relative<'a>(path: &'a str, base: &str) -> Option<&'a str> {
    std::str::from_utf8(relative_bytes(path.as_bytes(), base.as_bytes())?).ok()
}

pub(crate) fn relative_bytes<'a>(path: &'a [u8], base: &[u8]) -> Option<&'a [u8]> {
    if base.is_empty() {
        return None;
    }
    if path == base {
        return Some(b".");
    }
    let rest = path.strip_prefix(base)?;
    if base.ends_with(b"/") {
        Some(rest)
    } else {
        rest.strip_prefix(b"/")
    }
}

pub(crate) fn literal_root(path: &str) -> &str {
    if let Some(first) = path.find(['*', '?', '[', '{']) {
        let pos = path[..first].rfind('/').unwrap_or(0);
        if pos == 0 || (drive(path) && pos == 2) {
            &path[..pos + 1]
        } else {
            &path[..pos]
        }
    } else {
        path
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_boundaries() {
        assert_eq!(resolve(r"\src", "c:/Repo", true), "c:/src");
        assert_eq!(resolve("C:src", "c:/Repo", true), "c:/Repo/src");
        assert_eq!(
            normalize(r"\\?\UNC\host\share\..\src", true),
            "//host/share/src"
        );
        assert_eq!(normalize(r"\\?\C:\A\..\b", true), "c:/b");
        assert_eq!(relative("d:/foobar", "d:/foo"), None);
        assert_eq!(literal_root("d:/**/*.cpp"), "d:/");
    }
}
