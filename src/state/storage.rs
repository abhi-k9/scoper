use super::*;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};

pub(super) fn io(e: std::io::Error) -> Error {
    ("io_error", e.to_string())
}
pub(super) fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io(e)),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(invalid("expected a regular file within size limit"));
    }
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        open.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = open.open(path).map_err(io)?;
    let before = file.metadata().map_err(io)?;
    if !before.is_file() {
        return Err(invalid("expected regular file"));
    }
    let mut bytes = Vec::new();
    (&file)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    let after = fs::symlink_metadata(path).map_err(io)?;
    if !after.is_file()
        || bytes.len() as u64 > limit
        || [meta, before]
            .iter()
            .any(|m| m.len() != bytes.len() as u64 || m.modified().ok() != after.modified().ok())
    {
        return Err(("state_conflict", "file changed during read".into()));
    }
    Ok(Some(bytes))
}
pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io)?;
    tmp.write_all(bytes).map_err(io)?;
    tmp.as_file().sync_all().map_err(io)?;
    tmp.persist(path).map_err(|e| io(e.error))?;
    Ok(())
}

pub(super) struct Lock {
    path: PathBuf,
    owner: String,
}
impl Lock {
    pub(super) fn acquire(file: &Path) -> Result<Self> {
        let parent = file.parent().unwrap();
        let mut dirs = fs::DirBuilder::new();
        dirs.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dirs.mode(0o700);
        }
        dirs.create(parent).map_err(io)?;
        let path = file.with_added_extension("lock");
        let staging = tempfile::Builder::new()
            .prefix(".scoper-lock-")
            .tempdir_in(parent)
            .map_err(io)?;
        let host = hostname::get().map_err(io)?;
        let host = hash(host.as_encoded_bytes());
        let unique = hash(staging.path().as_os_str().as_encoded_bytes());
        let sequence = u64::from_str_radix(&unique[..16], 16).unwrap();
        let owner = format!("owner-{}-{}-{sequence}", &host[..16], std::process::id());
        std::fs::File::create_new(staging.path().join(&owner)).map_err(io)?;
        if let Err(e) = fs::rename(staging.path(), &path) {
            return if path.exists()
                || matches!(
                    e.kind(),
                    ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty
                ) {
                Err((
                    "state_busy",
                    format!("inspect lock or retry: {}", path.display()),
                ))
            } else {
                Err(io(e))
            };
        }
        Ok(Self { path, owner })
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        if fs::remove_file(self.path.join(&self.owner)).is_ok() {
            let _ = fs::remove_dir(&self.path);
        }
    }
}
