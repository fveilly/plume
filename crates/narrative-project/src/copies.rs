//! One file with the content of the many small ones that a list of pages or events reads.
//!
//! Opening a small file for the first time in a while takes about a millisecond on Windows, which
//! adds up to seconds for a whole Story Bible. Asking for its date does not. The small files stay
//! the truth: a copy serves only while the date and the size of its file are those it was read
//! with. Everything here can be lost. It is made again from the files, and no error of this
//! database ever reaches the author.

use crate::{
    Project, Result,
    memory::{Stamp, is_settled, stamp},
    storage,
};
use narrative_core::ContentHash;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use std::{
    cell::OnceCell,
    collections::HashSet,
    fs, mem,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Earlier versions and the ignore rules of every project already take a name that begins like
/// this for a part of the search index, which stays out of Git and of backups.
const COPIES: &str = ".narrative/index.sqlite-copies";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"NARC");
const VERSION: i32 = 1;
/// Fewer files than this are read one by one, and are not worth writing the database again.
const WORTH: usize = 16;
/// A reader turns to the files rather than wait. Writing keeps nobody waiting.
const PATIENCE: Duration = Duration::from_millis(250);
const WRITE_PATIENCE: Duration = Duration::from_secs(5);

struct Fresh {
    path: String,
    stamp: Stamp,
    bytes: Vec<u8>,
}

/// One reading of a list of files. What had to come from the files is kept when it ends.
pub(crate) struct Copies {
    root: PathBuf,
    /// Those that were checked.
    folders: HashSet<String>,
    /// Names the list. Its copies that are not asked for any more are dropped.
    list: &'static str,
    database: Option<PathBuf>,
    /// Opened with the first file. None inside when there is nothing to read it from.
    connection: OnceCell<Option<Connection>>,
    asked: HashSet<String>,
    fresh: Vec<Fresh>,
}

impl Project {
    /// Starts reading about `count` files of one list.
    pub(crate) fn copies(&self, list: &'static str, count: usize) -> Copies {
        let database = (count >= WORTH).then(|| self.checked_file_path(COPIES).ok());
        let database = database.flatten();
        Copies {
            list,
            database,
            ..Copies::none(self)
        }
    }
}

impl Copies {
    /// Reads each file itself.
    pub(crate) fn none(project: &Project) -> Self {
        Self {
            root: project.root.clone(),
            folders: HashSet::new(),
            list: "",
            database: None,
            connection: OnceCell::new(),
            asked: HashSet::new(),
            fresh: Vec::new(),
        }
    }

    /// The content of a file of the project, named from its folder with slashes.
    pub(crate) fn read(&mut self, name: &str, max_bytes: u64) -> Result<Vec<u8>> {
        match self.find(name, max_bytes)? {
            Some(bytes) => Ok(bytes),
            // Says that it is missing.
            None => storage::read(&self.root.join(name), max_bytes),
        }
    }

    /// None when there is no such file.
    pub(crate) fn find(&mut self, name: &str, max_bytes: u64) -> Result<Option<Vec<u8>>> {
        self.check_folders(name)?;
        let path = self.root.join(name);
        // Asked first: a change that comes while the file is read shows the next time.
        let Some(metadata) = storage::metadata(&path)? else {
            return Ok(None);
        };
        let now = stamp(&metadata).filter(|_| self.database.is_some());
        let Some(stamp) = now else {
            return storage::read(&path, max_bytes).map(Some);
        };
        let kept = self.kept(name, stamp);
        self.asked.insert(name.to_owned());
        if let Some(bytes) = kept.filter(|bytes| bytes.len() as u64 <= max_bytes) {
            return Ok(Some(bytes));
        }
        let bytes = storage::read(&path, max_bytes)?;
        if bytes.len() as u64 == stamp.1 {
            self.fresh.push(Fresh {
                path: name.to_owned(),
                stamp,
                bytes: bytes.clone(),
            });
        }
        Ok(Some(bytes))
    }

    /// Refuses a folder that leads out of the project. The files of a list share most of theirs,
    /// so each one is looked at once.
    fn check_folders(&mut self, name: &str) -> Result<()> {
        let Some((folder, _)) = name.rsplit_once('/') else {
            return Ok(());
        };
        if self.folders.contains(folder) {
            return Ok(());
        }
        self.check_folders(folder)?;
        let path = self.root.join(folder);
        if storage::metadata(&path)?.is_some_and(|metadata| !metadata.is_dir()) {
            return Err(crate::Error::UnsafePath(path));
        }
        self.folders.insert(folder.to_owned());
        Ok(())
    }

    fn kept(&mut self, name: &str, stamp: Stamp) -> Option<Vec<u8>> {
        let connection = self
            .connection
            .get_or_init(|| self.database.as_deref().and_then(open))
            .as_ref()?;
        let modified = nanoseconds(stamp)?;
        let Ok(found) = look_up(connection, name, modified, stamp.1) else {
            // Damaged, or held by another program: not worth waiting for it at each file.
            self.connection = OnceCell::from(None);
            return None;
        };
        let (sha256, bytes) = found?;
        (ContentHash::of(&bytes).as_str() == sha256).then_some(bytes)
    }

    /// The list was read to its end. Keeps what came from the files.
    pub(crate) fn finish(mut self) {
        self.keep();
    }

    /// Writes beside the work that asked for the files, which does not wait for it.
    fn keep(&mut self) -> Option<JoinHandle<()>> {
        let now = SystemTime::now();
        // A file this fresh could change again without showing it.
        self.fresh.retain(|file| is_settled(file.stamp, now));
        let path = self.database.take()?;
        self.connection = OnceCell::new();
        if self.fresh.len() < WORTH {
            return None;
        }
        let batch = Batch {
            list: self.list,
            asked: mem::take(&mut self.asked),
            fresh: mem::take(&mut self.fresh),
        };
        let write = move || {
            if let Err(error) = batch.save(&path)
                && is_unusable(&error)
                && fs::remove_file(&path).is_ok()
            {
                let _ = batch.save(&path);
            }
        };
        thread::Builder::new().spawn(write).ok()
    }
}

/// What one list gives to the database.
struct Batch {
    list: &'static str,
    asked: HashSet<String>,
    fresh: Vec<Fresh>,
}

impl Batch {
    fn save(&self, path: &Path) -> rusqlite::Result<()> {
        let mut connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        connection.busy_timeout(WRITE_PATIENCE)?;
        connection.pragma_update(None, "trusted_schema", false)?;
        // A power cut can only cost the copies, and each one has its digest.
        connection.pragma_update(None, "synchronous", "OFF")?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id: i32 = transaction.pragma_query_value(None, "application_id", |row| row.get(0))?;
        let version: i32 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if (id, version) == (0, 0) {
            transaction.execute_batch(
                "CREATE TABLE copies (
                    path TEXT PRIMARY KEY, list TEXT NOT NULL, modified INTEGER NOT NULL,
                    size INTEGER NOT NULL, sha256 TEXT NOT NULL, bytes BLOB NOT NULL
                ) STRICT",
            )?;
            transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
            transaction.pragma_update(None, "user_version", VERSION)?;
        } else if (id, version) != (APPLICATION_ID, VERSION) {
            return Err(rusqlite::Error::InvalidQuery);
        }
        {
            let mut known = transaction.prepare("SELECT path FROM copies WHERE list = ?1")?;
            let known = known.query_map([self.list], |row| row.get::<_, String>(0))?;
            let known = known.collect::<rusqlite::Result<Vec<_>>>()?;
            let mut delete = transaction.prepare("DELETE FROM copies WHERE path = ?1")?;
            for path in known.iter().filter(|path| !self.asked.contains(*path)) {
                delete.execute([path])?;
            }
            let mut insert = transaction
                .prepare("INSERT OR REPLACE INTO copies VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?;
            for file in &self.fresh {
                let Some(modified) = nanoseconds(file.stamp) else {
                    continue;
                };
                let sha256 = ContentHash::of(&file.bytes);
                let size = file.stamp.1 as i64;
                insert.execute(params![
                    file.path,
                    self.list,
                    modified,
                    size,
                    sha256.as_str(),
                    file.bytes
                ])?;
            }
        }
        transaction.commit()
    }
}

fn open(path: &Path) -> Option<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let connection = Connection::open_with_flags(path, flags).ok()?;
    connection.busy_timeout(PATIENCE).ok()?;
    connection
        .pragma_update(None, "trusted_schema", false)
        .ok()?;
    let number = |name| connection.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    let is_ours =
        number("application_id").ok()? == APPLICATION_ID && number("user_version").ok()? == VERSION;
    is_ours.then_some(connection)
}

fn look_up(
    connection: &Connection,
    name: &str,
    modified: i64,
    size: u64,
) -> rusqlite::Result<Option<(String, Vec<u8>)>> {
    connection
        .prepare_cached(
            "SELECT sha256, bytes FROM copies WHERE path = ?1 AND modified = ?2 AND size = ?3",
        )?
        .query_row(params![name, modified, size as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .optional()
}

/// Damaged, or made by another version: a new one takes its place. One that is only held by
/// another program stays.
fn is_unusable(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    ) || matches!(error, rusqlite::Error::InvalidQuery)
}

fn nanoseconds((modified, _): Stamp) -> Option<i64> {
    let since = modified.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_nanos()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    const MAX: u64 = 1024;

    fn name(number: usize) -> String {
        format!("{number}.json")
    }

    struct Files {
        _scratch: tempfile::TempDir,
        project: Project,
        old: SystemTime,
    }

    impl Files {
        fn new() -> Self {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().join("Book");
            let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
            let old = SystemTime::now() - Duration::from_secs(60);
            let files = Self {
                _scratch: scratch,
                project,
                old,
            };
            for number in 0..20 {
                files.write(number, "before", old);
            }
            files
        }

        fn path(&self, number: usize) -> PathBuf {
            self.project.root.join(name(number))
        }

        fn write(&self, number: usize, text: &str, modified: SystemTime) {
            fs::write(self.path(number), text).unwrap();
            let file = File::options().write(true).open(self.path(number)).unwrap();
            file.set_modified(modified).unwrap();
        }

        /// What a list of these files reads.
        fn read(&self, numbers: std::ops::Range<usize>) -> Vec<String> {
            let mut copies = self.project.copies("test", numbers.len());
            let read = |number| copies.read(&name(number), MAX).unwrap();
            let texts: Vec<_> = numbers.map(read).collect();
            if let Some(writing) = copies.keep() {
                writing.join().unwrap();
            }
            let texts = texts.into_iter().map(String::from_utf8);
            texts.collect::<std::result::Result<_, _>>().unwrap()
        }

        fn database(&self) -> Connection {
            Connection::open(self.project.root.join(COPIES)).unwrap()
        }

        fn count(&self) -> usize {
            let count = self
                .database()
                .query_row("SELECT count(*) FROM copies", [], |row| {
                    row.get::<_, i64>(0)
                });
            count.unwrap() as usize
        }
    }

    #[test]
    fn a_copy_serves_until_the_date_or_the_size_of_its_file_changes() {
        let files = Files::new();
        assert_eq!(files.read(0..20), ["before"; 20]);
        assert_eq!(files.count(), 20);
        // Nothing but its content shows this change, which tells where the text comes from.
        files.write(3, "AFTER!", files.old);
        assert_eq!(files.read(0..20), ["before"; 20]);

        files.write(3, "after!", files.old + Duration::from_secs(1));
        files.write(4, "longer than before", files.old);
        let texts = files.read(0..20);
        assert_eq!(
            (&texts[3][..], &texts[4][..]),
            ("after!", "longer than before")
        );
        assert_eq!(texts[5], "before");
    }

    #[test]
    fn a_missing_or_too_long_file_is_refused_as_without_a_copy() {
        let files = Files::new();
        files.read(0..20);
        fs::remove_file(files.path(7)).unwrap();
        let mut copies = files.project.copies("test", 20);
        assert!(matches!(
            copies.read(&name(7), MAX),
            Err(crate::Error::Io { .. })
        ));
        assert!(matches!(
            copies.read(&name(8), 3),
            Err(crate::Error::TooLarge { .. })
        ));
    }

    #[test]
    fn a_file_that_just_changed_is_not_copied() {
        let files = Files::new();
        for number in 0..20 {
            files.write(number, "before", SystemTime::now());
        }
        assert_eq!(files.read(0..20), ["before"; 20]);
        assert!(!files.project.root.join(COPIES).exists());
    }

    #[test]
    fn a_short_list_needs_no_database() {
        let files = Files::new();
        assert_eq!(files.read(0..WORTH - 1).len(), WORTH - 1);
        assert!(!files.project.root.join(COPIES).exists());
    }

    #[test]
    fn what_a_list_no_longer_asks_for_is_dropped() {
        let files = Files::new();
        files.read(0..20);
        for number in 0..18 {
            files.write(number, "after!", files.old);
            files.write(number, "after!", files.old + Duration::from_secs(1));
        }
        files.read(0..18);
        assert_eq!(files.count(), 18);
    }

    #[test]
    fn a_damaged_or_foreign_database_is_made_again() {
        let files = Files::new();
        let path = files.project.root.join(COPIES);
        fs::write(&path, "not a database, whatever its name says".repeat(40)).unwrap();
        assert_eq!(files.read(0..20), ["before"; 20]);
        assert_eq!(files.count(), 20);

        files
            .database()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert_eq!(files.read(0..20), ["before"; 20]);
        assert_eq!(files.count(), 20);

        // Cut short, as after a full disk.
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(files.read(0..20), ["before"; 20]);
    }

    #[test]
    fn a_copy_that_lost_its_content_is_not_believed() {
        let files = Files::new();
        files.read(0..20);
        let change = "UPDATE copies SET bytes = CAST('wrong!' AS BLOB)";
        files.database().execute(change, []).unwrap();
        assert_eq!(files.read(0..20), ["before"; 20]);
    }

    #[test]
    fn a_database_held_by_another_program_only_costs_its_help() {
        let files = Files::new();
        files.read(0..20);
        let held = files.database();
        held.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let start = std::time::Instant::now();
        let mut copies = files.project.copies("test", 20);
        for number in 0..20 {
            let bytes = copies.read(&name(number), MAX).unwrap();
            assert_eq!(bytes, b"before");
        }
        let writing = copies.keep().unwrap();
        assert!(start.elapsed() < 8 * PATIENCE);
        held.execute_batch("ROLLBACK").unwrap();
        writing.join().unwrap();
        assert_eq!(files.count(), 20);
    }
}
