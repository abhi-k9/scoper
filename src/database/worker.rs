//! Stream one array of compile-command objects. Keep the original bytes of
//! each retained row so number spelling, unknown fields and argv survive.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};

const ROW_LIMIT: usize = 16 << 20;
fn bad(s: impl ToString) -> Error {
    ("invalid_database", s.to_string())
}
fn changed() -> Error {
    (
        "stale_source",
        "compilation database changed during preparation".into(),
    )
}

struct HashReader<R> {
    inner: R,
    hash: Sha256,
}
impl<R: Read> Read for HashReader<R> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(b)?;
        self.hash.update(&b[..n]);
        Ok(n)
    }
}
fn digest(file: &mut File) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(file, &mut hash).map_err(ioerr)?;
    Ok(format!("{:x}", hash.finalize()))
}
fn regular(path: &Path) -> Result<File> {
    if !fs::metadata(path).map_err(ioerr)?.is_file() {
        return Err(bad("expected regular file"));
    }
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NONBLOCK);
    }
    let f = open.open(path).map_err(ioerr)?;
    if !f.metadata().map_err(ioerr)?.is_file() {
        return Err(bad("expected regular file"));
    }
    Ok(f)
}
fn private_dir(path: &Path) -> Result<()> {
    let mut dirs = fs::DirBuilder::new();
    dirs.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dirs.mode(0o700);
    }
    dirs.create(path).map_err(|e| {
        (
            "io_error",
            format!("cannot create filter cache at {}: {e}", path.display()),
        )
    })?;
    let meta = fs::symlink_metadata(path).map_err(ioerr)?;
    if !meta.is_dir() || redirected(&meta) {
        return Err(("io_error", "expected a private cache directory".into()));
    }
    Ok(())
}

struct Array<R> {
    reader: R,
    row: Vec<u8>,
}
impl<R: BufRead> Array<R> {
    fn token(&mut self) -> Result<Option<u8>> {
        loop {
            let buf = self.reader.fill_buf().map_err(ioerr)?;
            if buf.is_empty() {
                return Ok(None);
            }
            let next = buf
                .iter()
                .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r'));
            let used = next.map_or(buf.len(), |i| i + 1);
            let byte = next.map(|i| buf[i]);
            self.reader.consume(used);
            if byte.is_some() {
                return Ok(byte);
            }
        }
    }
    // The opening brace was consumed by token(). Serde validates the complete
    // object, including its nesting, before the row can enter the output.
    fn object(&mut self) -> Result<&[u8]> {
        self.row.clear();
        self.row.push(b'{');
        let (mut depth, mut quoted, mut escape) = (1usize, false, false);
        loop {
            let buf = self.reader.fill_buf().map_err(ioerr)?;
            if buf.is_empty() {
                return Err(bad("truncated object"));
            }
            let mut used = buf.len();
            for (i, &b) in buf.iter().enumerate() {
                if escape {
                    escape = false;
                    continue;
                }
                if quoted && b == b'\\' {
                    escape = true;
                    continue;
                }
                if b == b'"' {
                    quoted = !quoted;
                    continue;
                }
                if !quoted {
                    match b {
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => depth -= 1,
                        _ => {}
                    }
                    if depth == 0 {
                        used = i + 1;
                        break;
                    }
                }
            }
            if self.row.len() + used > ROW_LIMIT {
                return Err(bad("entry exceeds 16 MiB"));
            }
            self.row.extend_from_slice(&buf[..used]);
            self.reader.consume(used);
            if depth == 0 {
                return Ok(&self.row);
            }
        }
    }
}
#[derive(Deserialize)]
struct Row<'a> {
    #[serde(borrow)]
    directory: std::borrow::Cow<'a, str>,
    #[serde(borrow)]
    file: std::borrow::Cow<'a, str>,
    command: Option<String>,
    arguments: Option<Vec<String>>,
}
fn eligible(bytes: &[u8], matcher: Option<&Matcher>) -> Result<bool> {
    let row: Row = serde_json::from_slice(bytes).map_err(bad)?;
    if row.command.is_none() && row.arguments.is_none() {
        return Err(bad("expected command or string arguments"));
    }
    let dir = Path::new(row.directory.as_ref());
    let file = Path::new(row.file.as_ref());
    let foreign = |s: &str| {
        !cfg!(windows)
            && (s.starts_with(r"\\")
                || s.as_bytes().get(1) == Some(&b':') && s.as_bytes()[0].is_ascii_alphabetic())
    };
    if !dir.is_absolute()
        || foreign(&row.directory)
        || foreign(&row.file)
        || row.directory.contains('\0')
        || row.file.contains('\0')
        || row.file.is_empty()
    {
        return Err(bad(
            "relocation requires a native absolute working directory and a native file path",
        ));
    }
    #[cfg(windows)]
    if !file.is_absolute()
        && (file.has_root()
            || matches!(
                file.components().next(),
                Some(std::path::Component::Prefix(_))
            ))
    {
        return Err(bad("ambiguous drive-relative file"));
    }
    Ok(matcher.is_none_or(|m| m.matches(dir.join(file).to_str().unwrap())))
}
fn stream<R: BufRead, W: Write>(
    array: &mut Array<R>,
    out: &mut W,
    matcher: Option<&Matcher>,
) -> Result<(usize, usize)> {
    if array.token()? != Some(b'[') {
        return Err(bad("expected top-level array"));
    }
    let mut next = array.token()?;
    let (mut kept, mut total) = (0, 0);
    out.write_all(b"[").map_err(ioerr)?;
    if next != Some(b']') {
        loop {
            if next != Some(b'{') {
                return Err(bad("expected a compilation command object"));
            }
            total += 1;
            let bytes = array.object()?;
            if eligible(bytes, matcher)
                .map_err(|(code, e)| (code, format!("entry {total}: {e}")))?
            {
                if kept > 0 {
                    out.write_all(b",").map_err(ioerr)?;
                }
                out.write_all(bytes).map_err(ioerr)?;
                kept += 1;
            }
            match array.token()? {
                Some(b']') => break,
                Some(b',') => next = array.token()?,
                _ => return Err(bad("expected comma or closing bracket")),
            }
        }
    }
    if array.token()?.is_some() {
        return Err(bad("unexpected trailing content"));
    }
    out.write_all(b"]").map_err(ioerr)?;
    out.flush().map_err(ioerr)?;
    Ok((kept, total))
}

// Only repair a regular object in the digest directory. The advisory lock
// lives at a stable name: replacing the database must not replace its lock.
fn cached_file(path: &Path, lock: bool) -> Result<File> {
    let mut open = OpenOptions::new();
    open.read(true);
    if lock {
        open.write(true).create(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = open.open(path).map_err(ioerr)?;
    let meta = file.metadata().map_err(ioerr)?;
    if !meta.is_file() || redirected(&meta) {
        return Err(("cache_corrupt", "expected a regular cache file".into()));
    }
    Ok(file)
}

fn redirected(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn matches_object(path: &Path, hash: &str, size: u64) -> Result<bool> {
    let meta = fs::symlink_metadata(path).map_err(ioerr)?;
    if !meta.is_file() || redirected(&meta) {
        return Err(("cache_corrupt", "cache object is not a regular file".into()));
    }
    let mut file = cached_file(path, false)?;
    Ok(file.metadata().map_err(ioerr)?.len() == size && digest(&mut file)? == hash)
}

pub(super) fn publish(cc: &Path, cache: &Path, matcher: Option<&Matcher>) -> Result<Value> {
    let file = regular(cc)?;
    let started = file.metadata().map_err(ioerr)?;
    let identity = same_file::Handle::from_file(file.try_clone().map_err(ioerr)?).map_err(ioerr)?;
    let current = || -> Result<()> {
        let source_error = |e: io::Error| {
            if e.kind() == io::ErrorKind::NotFound {
                changed()
            } else {
                ioerr(e)
            }
        };
        let now = fs::metadata(cc).map_err(source_error)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if (started.ctime(), started.ctime_nsec()) != (now.ctime(), now.ctime_nsec()) {
                return Err(changed());
            }
        }
        if now.len() != started.len()
            || now.modified().map_err(ioerr)? != started.modified().map_err(ioerr)?
            || same_file::Handle::from_path(cc).map_err(source_error)? != identity
        {
            return Err(changed());
        }
        Ok(())
    };
    current()?;
    private_dir(cache)?;
    let objects = cache.join("objects");
    private_dir(&objects)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&objects).map_err(ioerr)?;
    let input = HashReader {
        inner: file,
        hash: Sha256::new(),
    };
    let mut array = Array {
        reader: BufReader::with_capacity(65536, input),
        row: Vec::new(),
    };
    let (kept, total) = stream(&mut array, &mut BufWriter::new(tmp.as_file_mut()), matcher)?;
    let generation = format!("{:x}", array.reader.into_inner().hash.finalize());
    tmp.as_file().sync_all().map_err(ioerr)?;
    let digest_id = digest(&mut tmp.reopen().map_err(ioerr)?)?;
    current()?;
    if digest(&mut regular(cc)?)? != generation {
        return Err(changed());
    }
    let directory = objects.join(&digest_id);
    private_dir(&directory)?;
    let object = directory.join(NAME);
    match tmp.persist_noclobber(&object) {
        Ok(_) => {}
        Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
            let tmp = e.file;
            let size = tmp.as_file().metadata().map_err(ioerr)?.len();
            if !matches_object(&object, &digest_id, size)? {
                let lock = cached_file(&directory.join(".repair.lock"), true)?;
                // A busy or stalled publisher must not hang a synchronous
                // editor call. Healthy publishers only take this path on damage.
                let start = std::time::Instant::now();
                loop {
                    match lock.try_lock() {
                        Ok(()) => break,
                        Err(fs::TryLockError::Error(e)) => return Err(ioerr(e)),
                        Err(fs::TryLockError::WouldBlock) if start.elapsed().as_secs() >= 2 => {
                            return Err((
                                "cache_busy",
                                "another process is repairing the database".into(),
                            ));
                        }
                        Err(fs::TryLockError::WouldBlock) => {
                            std::thread::sleep(std::time::Duration::from_millis(5))
                        }
                    }
                }
                if !matches_object(&object, &digest_id, size)? {
                    if same_file::Handle::from_path(&object).map_err(ioerr)? == identity {
                        return Err((
                            "cache_corrupt",
                            "cache object aliases compilation source".into(),
                        ));
                    }
                    current()?;
                    tmp.persist(&object).map_err(|e| ioerr(e.error))?;
                    if !matches_object(&object, &digest_id, size)? {
                        return Err((
                            "cache_corrupt",
                            "repaired database failed verification".into(),
                        ));
                    }
                }
            }
        }
        Err(e) => return Err(ioerr(e.error)),
    }
    current()?;
    Ok(
        json!({"kind":if matcher.is_some(){"filtered"}else{"selected"},"directory":directory,"source":cc,"digest":digest_id,"source_generation":generation,"kept":kept,"total":total}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn short_output_write_is_an_error() {
        struct NoSpace(bool);
        impl Write for NoSpace {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if self.0 {
                    return Err(io::Error::from(io::ErrorKind::StorageFull));
                }
                self.0 = true;
                Ok(bytes.len().min(1))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut array = Array {
            reader: &b"[]"[..],
            row: Vec::new(),
        };
        assert_eq!(
            stream(&mut array, &mut NoSpace(false), None).unwrap_err().0,
            "io_error"
        );
    }
}
