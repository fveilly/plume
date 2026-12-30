use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

use crate::{Error, Result};

pub(crate) const MAX_SOURCE_BYTES: u64 = 16 * 1024 * 1024;
pub(crate) const MAX_METADATA_BYTES: u64 = 64 * 1024 * 1024;

/// On Windows, a file another process holds open, as a sync or antivirus
/// client briefly does, reports access denied (5), a sharing violation (32)
/// or a lock violation (33). Opening or replacing it is tried again for up
/// to about a second.
const BUSY_RETRIES: u64 = if cfg!(windows) { 8 } else { 0 };

fn busy(error: &io::Error, attempt: u64) -> bool {
    let held = error.kind() == io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(32 | 33));
    let retry = attempt < BUSY_RETRIES && held;
    if retry {
        std::thread::sleep(std::time::Duration::from_millis(25 * (attempt + 1)));
    }
    retry
}

pub(crate) fn at<T>(path: &Path, result: io::Result<T>) -> Result<T> {
    result.map_err(|source| Error::Io {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if is_link(&metadata) => Err(Error::UnsafePath(path.to_owned())),
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => at(path, Err(error)),
    }
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

pub(crate) fn project_path(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = root.to_owned();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(Error::UnsafePath(relative.to_owned()));
        };
        path.push(name);
        if let Some(metadata) = metadata(&path)?
            && components.peek().is_some()
            && !metadata.is_dir()
        {
            return Err(Error::UnsafePath(path));
        }
    }
    Ok(path)
}

pub(crate) fn mkdir(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if metadata(path)?.is_some_and(|metadata| metadata.is_dir()) {
                Ok(())
            } else {
                Err(Error::UnsafePath(path.to_owned()))
            }
        }
        Err(error) => at(path, Err(error)),
    }
}

pub(crate) fn read(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    if metadata(path)?.is_some_and(|metadata| !metadata.is_file()) {
        return Err(Error::UnsafePath(path.to_owned()));
    }
    let mut attempt = 0;
    let file = loop {
        match File::open(path) {
            Err(error) if busy(&error, attempt) => attempt += 1,
            result => break at(path, result)?,
        }
    };
    let mut bytes = Vec::new();
    at(path, file.take(max_bytes + 1).read_to_end(&mut bytes))?;
    if bytes.len() as u64 > max_bytes {
        return Err(Error::TooLarge {
            path: path.to_owned(),
            max_bytes,
        });
    }
    Ok(bytes)
}

pub(crate) fn write(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    publish(path, stage(path, bytes)?, replace)
}

pub(crate) fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let parent = path
        .parent()
        .expect("project files have a parent directory");
    let mut temp = at(parent, NamedTempFile::new_in(parent))?;
    at(path, temp.write_all(bytes))?;
    at(path, temp.as_file().sync_all())?;
    Ok(temp)
}

pub(crate) fn publish(path: &Path, mut temp: NamedTempFile, replace: bool) -> Result<()> {
    let mut attempt = 0;
    loop {
        let result = if replace {
            temp.persist(path)
        } else {
            temp.persist_noclobber(path)
        };
        match result {
            Ok(_) => return Ok(()),
            Err(error) if busy(&error.error, attempt) => {
                temp = error.file;
                attempt += 1;
            }
            Err(error) => return at(path, Err(error.error)),
        }
    }
}

/// Moves a file over the one that may be there.
pub(crate) fn rename(from: &Path, to: &Path) -> Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(error) if busy(&error, attempt) => attempt += 1,
            result => return at(to, result),
        }
    }
}

pub(crate) fn sync_parent(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .expect("project files have a parent directory");
        at(
            parent,
            File::open(parent).and_then(|directory| directory.sync_all()),
        )
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt, time::Duration};

    /// A file held open without sharing, as a sync client does for a moment,
    /// is read and replaced once it is released.
    #[test]
    fn a_briefly_locked_file_is_read_and_replaced_after_release() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("ledger.json");
        fs::write(&path, b"before").unwrap();
        let hold = |path: PathBuf| {
            let held = OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&path)
                .unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                drop(held);
            })
        };
        let release = hold(path.clone());
        assert_eq!(read(&path, 64).unwrap(), b"before");
        release.join().unwrap();
        let release = hold(path.clone());
        write(&path, b"after", true).unwrap();
        release.join().unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"after");
    }
}
