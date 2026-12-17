//! Temporary files and directories that are removed on drop unless kept.
//!
//! Names are made from a prefix, the time, a per-process counter and, on
//! Unix, the process ID. Collisions are detected by exclusive creation and
//! retried with the next counter value.

use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const ATTEMPTS: usize = 100;
const DEFAULT_PREFIX: &str = ".tmp";

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn candidate(directory: &Path, prefix: &str) -> PathBuf {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    // `std::process::id()` panics on wasm32-wasip1.
    #[cfg(unix)]
    let name = format!("{prefix}{:x}-{time:x}-{count:x}", std::process::id());
    #[cfg(not(unix))]
    let name = format!("{prefix}{time:x}-{count:x}");
    directory.join(name)
}

fn create_unique<T>(
    directory: &Path,
    prefix: &str,
    create: impl Fn(&Path) -> io::Result<T>,
) -> io::Result<(PathBuf, T)> {
    let mut last = io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many temporary files exist",
    );
    for _ in 0..ATTEMPTS {
        let path = candidate(directory, prefix);
        match create(&path) {
            Ok(value) => return Ok((path, value)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => last = error,
            Err(error) => return Err(error),
        }
    }
    Err(last)
}

fn create_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// A named file that is removed on drop unless persisted.
pub struct NamedTempFile {
    path: Option<PathBuf>,
    file: Option<File>,
}

impl fmt::Debug for NamedTempFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NamedTempFile")
            .field("path", &self.path)
            .finish()
    }
}

/// A failed `persist`; the temporary file is returned in `file`.
#[derive(Debug)]
pub struct PersistError {
    pub error: io::Error,
    pub file: NamedTempFile,
}

impl fmt::Display for PersistError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "failed to persist temporary file: {}", self.error)
    }
}

impl std::error::Error for PersistError {}

impl NamedTempFile {
    /// Creates a file in `directory`, with mode 0o600 on Unix.
    pub fn new_in(directory: impl AsRef<Path>) -> io::Result<Self> {
        let (path, file) = create_unique(directory.as_ref(), DEFAULT_PREFIX, create_file)?;
        Ok(Self {
            path: Some(path),
            file: Some(file),
        })
    }

    pub fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("a live temporary file has a path")
    }

    pub fn as_file(&self) -> &File {
        self.file.as_ref().expect("a live temporary file is open")
    }

    pub fn as_file_mut(&mut self) -> &mut File {
        self.file.as_mut().expect("a live temporary file is open")
    }

    /// Renames the file to `target`, replacing an existing file.
    pub fn persist(self, target: impl AsRef<Path>) -> Result<File, PersistError> {
        let result = fs::rename(self.path(), target);
        self.finish_persist(result)
    }

    /// Renames the file to `target` and fails with `AlreadyExists` if it exists.
    pub fn persist_noclobber(self, target: impl AsRef<Path>) -> Result<File, PersistError> {
        let result = rename_noclobber(self.path(), target.as_ref());
        self.finish_persist(result)
    }

    fn finish_persist(mut self, result: io::Result<()>) -> Result<File, PersistError> {
        match result {
            Ok(()) => {
                self.path = None;
                Ok(self.file.take().expect("a live temporary file is open"))
            }
            Err(error) => Err(PersistError { error, file: self }),
        }
    }
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
fn rename_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(Errno::NOSYS | Errno::INVAL) => link_and_remove(from, to),
        Err(error) => Err(error.into()),
    }
}

#[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
fn rename_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    link_and_remove(from, to)
}

/// `hard_link` fails when `to` exists, so it never replaces a file.
fn link_and_remove(from: &Path, to: &Path) -> io::Result<()> {
    fs::hard_link(from, to)?;
    let _ = fs::remove_file(from);
    Ok(())
}

/// Renames a staging directory to `to`, failing with `AlreadyExists` when `to` exists.
#[cfg(not(target_os = "wasi"))]
pub(crate) fn rename_dir_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(io::Error::from)
    }
    #[cfg(not(any(target_os = "linux", target_vendor = "apple")))]
    {
        if to.try_exists()? || fs::symlink_metadata(to).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "destination already exists",
            ));
        }
        fs::rename(from, to)
    }
}

impl Drop for NamedTempFile {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Some(path) = self.path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

impl Write for NamedTempFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.as_file_mut().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.as_file_mut().flush()
    }
}

impl Read for NamedTempFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.as_file_mut().read(buf)
    }
}

impl Seek for NamedTempFile {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.as_file_mut().seek(position)
    }
}

/// A directory that is removed with its contents on drop unless kept.
#[derive(Debug)]
pub struct TempDir {
    path: Option<PathBuf>,
}

impl TempDir {
    pub fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("a live temporary directory has a path")
    }

    /// Leaves the directory in place and returns its path.
    pub fn keep(mut self) -> PathBuf {
        self.path
            .take()
            .expect("a live temporary directory has a path")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // The directory may have been moved away; errors are ignored.
        if let Some(path) = self.path.take() {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// Chooses the name prefix of a temporary directory.
#[derive(Debug, Default)]
pub struct Builder {
    prefix: Option<String>,
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn prefix(&mut self, prefix: &str) -> &mut Self {
        self.prefix = Some(prefix.to_owned());
        self
    }

    pub fn tempdir_in(&self, directory: impl AsRef<Path>) -> io::Result<TempDir> {
        let prefix = self.prefix.as_deref().unwrap_or(DEFAULT_PREFIX);
        let (path, ()) = create_unique(directory.as_ref(), prefix, |path| fs::create_dir(path))?;
        Ok(TempDir { path: Some(path) })
    }
}

/// Creates a temporary directory in `directory`.
pub fn tempdir_in(directory: impl AsRef<Path>) -> io::Result<TempDir> {
    Builder::new().tempdir_in(directory)
}

/// Creates a temporary directory in the system's temporary directory.
pub fn tempdir() -> io::Result<TempDir> {
    tempdir_in(std::env::temp_dir())
}
