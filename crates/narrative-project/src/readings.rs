//! What a model found in the scenes and wrote for the pages, in one database. It is derived and
//! approves nothing, but it was paid for, so unlike the copies and the search index it is never
//! thrown away: a damaged one is set aside, and what can still be read goes to a new one.
//!
//! Versions before it kept one file for each scene and each page. Such a file, left by one of them
//! or brought by an import, counts before the database until it is taken in.

use crate::{
    Error, MAX_METADATA_BYTES, Project, Result,
    analysis::{ANALYSIS, SceneAnalysis},
    articles::{ARTICLES, Article},
    at, check_metadata_size,
    merge::names_in,
    storage, write_json,
};
use narrative_core::ContentHash;
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    cell::{OnceCell, RefCell},
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    str::FromStr,
    sync::{Mutex, PoisonError},
    time::Duration,
};
use uuid::Uuid;

pub(crate) const READINGS: &str = ".narrative/analysis/readings.sqlite";
const APPLICATION_ID: i32 = i32::from_be_bytes(*b"NARR");
const VERSION: i32 = 1;
const PATIENCE: Duration = Duration::from_secs(5);

/// One kind of record, each under its own identity.
pub(crate) trait Reading: DeserializeOwned {
    const KIND: &'static str;
    /// Where earlier versions keep them, one file each.
    const FOLDER: &'static str;
    type Id: FromStr + ToString;

    fn is_of(&self, id: &str) -> bool;
}

impl Reading for SceneAnalysis {
    const KIND: &'static str = "scene";
    const FOLDER: &'static str = ANALYSIS;
    type Id = ContentHash;

    fn is_of(&self, id: &str) -> bool {
        self.scene_sha256.as_str() == id
    }
}

impl Reading for Article {
    const KIND: &'static str = "page";
    const FOLDER: &'static str = ARTICLES;
    type Id = Uuid;

    fn is_of(&self, id: &str) -> bool {
        self.page.to_string() == id
    }
}

/// Reads the analyses and the page texts, for a question about one or many of them.
pub struct AnalysisStore<'a> {
    project: &'a Project,
    /// Opened with the first question. None inside without a database.
    connection: OnceCell<RefCell<Option<Connection>>>,
    /// The names of the files that were not taken in yet, by folder.
    loose: OnceCell<HashSet<String>>,
}

impl Project {
    pub fn analysis_store(&self) -> AnalysisStore<'_> {
        AnalysisStore {
            project: self,
            connection: OnceCell::new(),
            loose: OnceCell::new(),
        }
    }
}

impl AnalysisStore<'_> {
    pub fn scene(&self, text: &ContentHash) -> Result<Option<SceneAnalysis>> {
        self.read(text.as_str())
    }

    pub fn article(&self, page: Uuid) -> Result<Option<Article>> {
        self.read(&page.to_string())
    }

    /// An unreadable record counts as missing, since it can be asked for again.
    fn read<T: Reading>(&self, id: &str) -> Result<Option<T>> {
        let parsed = |bytes: &[u8]| {
            let record = serde_json::from_slice::<T>(bytes).ok();
            record.filter(|record| record.is_of(id))
        };
        let name = file_name::<T>(id);
        if self.loose()?.contains(&name)
            && let Some(bytes) = read_loose(self.project, &name)?
            && let Some(record) = parsed(&bytes)
        {
            return Ok(Some(record));
        }
        let found = self.ask(|connection| {
            connection
                .prepare_cached("SELECT json FROM readings WHERE kind = ?1 AND id = ?2")?
                .query_row(params![T::KIND, id], |row| row.get::<_, Vec<u8>>(0))
                .optional()
        })?;
        Ok(found.flatten().and_then(|bytes| parsed(&bytes)))
    }

    /// The identities of every record of a kind.
    pub(crate) fn ids<T: Reading>(&self) -> Result<Vec<T::Id>> {
        let kept = self.ask(|connection| {
            let mut select = connection.prepare("SELECT id FROM readings WHERE kind = ?1")?;
            let ids = select.query_map([T::KIND], |row| row.get::<_, String>(0))?;
            ids.collect::<rusqlite::Result<HashSet<_>>>()
        })?;
        let mut ids = kept.unwrap_or_default();
        ids.extend(loose_ids::<T>(self.loose()?).map(str::to_owned));
        let mut ids: Vec<_> = ids.into_iter().collect();
        ids.sort_unstable();
        Ok(ids.iter().filter_map(|id| id.parse().ok()).collect())
    }

    fn loose(&self) -> Result<&HashSet<String>> {
        if self.loose.get().is_none() {
            let _ = self.loose.set(loose_files(self.project)?);
        }
        Ok(self.loose.get().expect("the list was read"))
    }

    /// None without a database.
    fn ask<A>(&self, question: impl Fn(&Connection) -> rusqlite::Result<A>) -> Result<Option<A>> {
        // Listed first: a file that is taken in meanwhile is then in the database.
        self.loose()?;
        if self.connection.get().is_none() {
            let connection = repaired(self.project, || open(self.project))?;
            let _ = self.connection.set(RefCell::new(connection));
        }
        let held = self.connection.get().expect("the database was opened");
        let answer = held.borrow().as_ref().map(&question).transpose();
        match answer {
            Err(error) if is_damaged(&error) => {
                // Windows moves no open file.
                held.replace(None);
                set_aside(self.project)?;
                held.replace(open(self.project)?);
                Ok(held.borrow().as_ref().map(&question).transpose()?)
            }
            answer => Ok(answer?),
        }
    }
}

impl Project {
    pub(crate) fn write_reading<T: Reading>(&self, id: &str, bytes: &[u8]) -> Result<()> {
        check_metadata_size(Path::new(READINGS), bytes)?;
        repaired(self, || insert(self, &[(T::KIND, id, bytes)]))?;
        // The file of an earlier version would count before what was just written.
        let name = file_name::<T>(id);
        let path = self.checked_file_path(&name)?;
        match storage::metadata(&path)? {
            Some(_) => at(&path, fs::remove_file(&path)),
            None => Ok(()),
        }
    }

    /// Keeps the analyses of the scenes of a source that the project does not have. The same text
    /// says the same.
    pub(crate) fn absorb_scene_analyses(&self, host: &Self, source: &Self) -> Result<()> {
        let known: HashSet<_> = host.analyzed_texts()?;
        let store = source.analysis_store();
        for text in store.ids::<SceneAnalysis>()? {
            if known.contains(&text) {
                continue;
            }
            if let Some(analysis) = store.scene(&text)? {
                self.stage_reading::<SceneAnalysis>(text.as_str(), &analysis)?;
            }
        }
        Ok(())
    }

    /// Writes a record as a file. An import puts files in place, or takes them back, and the
    /// database takes them in afterwards.
    pub(crate) fn stage_reading<T: Reading>(
        &self,
        id: &str,
        record: &impl Serialize,
    ) -> Result<()> {
        storage::mkdir(&self.path(ANALYSIS)?)?;
        storage::mkdir(&self.path(T::FOLDER)?)?;
        write_json(&self.checked_file_path(&file_name::<T>(id))?, record, true)
    }

    /// Takes the files of earlier versions into the database. Each one goes once the database
    /// gives back the same bytes. One that cannot be understood stays where it is.
    pub fn gather_analyses(&self) -> Result<usize> {
        if loose_files(self)?.is_empty() {
            return Ok(0);
        }
        let _lock = self.lock()?;
        self.gather_analyses_locked()
    }

    pub(crate) fn gather_analyses_locked(&self) -> Result<usize> {
        let loose = loose_files(self)?;
        let mut found = Vec::new();
        self.collect::<SceneAnalysis>(&loose, &mut found)?;
        self.collect::<Article>(&loose, &mut found)?;
        if found.is_empty() {
            return Ok(0);
        }
        let records: Vec<_> = found
            .iter()
            .map(|file| (file.kind, &file.id[..], &file.bytes[..]))
            .collect();
        repaired(self, || insert(self, &records))?;

        let connection = open(self)?.ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        let mut select =
            connection.prepare("SELECT json FROM readings WHERE kind = ?1 AND id = ?2")?;
        let mut taken = 0;
        for file in &found {
            let kept: Vec<u8> = select.query_row([file.kind, &file.id], |row| row.get(0))?;
            let path = self.checked_file_path(&file.name)?;
            if kept == file.bytes && storage::read(&path, MAX_METADATA_BYTES)? == kept {
                at(&path, fs::remove_file(&path))?;
                taken += 1;
            }
        }
        // Stays when something else is in it.
        let _ = fs::remove_dir(self.path(ARTICLES)?);
        Ok(taken)
    }

    fn collect<T: Reading>(&self, loose: &HashSet<String>, found: &mut Vec<Loose>) -> Result<()> {
        for id in loose_ids::<T>(loose) {
            let name = file_name::<T>(id);
            let Some(bytes) = read_loose(self, &name)? else {
                continue;
            };
            if serde_json::from_slice::<T>(&bytes).is_ok_and(|record| record.is_of(id)) {
                found.push(Loose {
                    kind: T::KIND,
                    id: id.to_owned(),
                    name,
                    bytes,
                });
            }
        }
        Ok(())
    }
}

struct Loose {
    kind: &'static str,
    id: String,
    name: String,
    bytes: Vec<u8>,
}

fn file_name<T: Reading>(id: &str) -> String {
    format!("{}/{id}.json", T::FOLDER)
}

/// The records that earlier versions or an import left as files.
fn loose_files(project: &Project) -> Result<HashSet<String>> {
    let mut files = HashSet::new();
    for folder in [ANALYSIS, ARTICLES] {
        let names = names_in(&project.path(folder)?)?;
        let names = names.into_iter().map(|name| format!("{folder}/{name}"));
        files.extend(names.filter(|name| is_record(name)));
    }
    Ok(files)
}

fn is_record(name: &str) -> bool {
    id_in::<SceneAnalysis>(name).is_some() || id_in::<Article>(name).is_some()
}

fn id_in<T: Reading>(name: &str) -> Option<&str> {
    let id = name.strip_prefix(T::FOLDER)?.strip_prefix('/')?;
    let id = id.strip_suffix(".json")?;
    id.parse::<T::Id>().is_ok().then_some(id)
}

fn loose_ids<T: Reading>(files: &HashSet<String>) -> impl Iterator<Item = &str> {
    files.iter().filter_map(|name| id_in::<T>(name))
}

/// None when it is gone, as when another window took it in, or too long to be one.
fn read_loose(project: &Project, name: &str) -> Result<Option<Vec<u8>>> {
    match storage::read(&project.checked_file_path(name)?, MAX_METADATA_BYTES) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(Error::TooLarge { .. }) => Ok(None),
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn database(project: &Project) -> Result<PathBuf> {
    project.checked_file_path(&format!("{READINGS}-journal"))?;
    project.checked_file_path(READINGS)
}

/// None when nothing was written yet.
fn open(project: &Project) -> Result<Option<Connection>> {
    let path = database(project)?;
    if storage::metadata(&path)?.is_none_or(|metadata| metadata.len() == 0) {
        return Ok(None);
    }
    // Not for reading only: what an interrupted change left must be undone first.
    let connection = connect(&path, OpenFlags::empty())?;
    check(&connection)?;
    Ok(Some(connection))
}

fn connect(path: &Path, more: OpenFlags) -> rusqlite::Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW | more;
    let connection = Connection::open_with_flags(path, flags)?;
    connection.busy_timeout(PATIENCE)?;
    connection.pragma_update(None, "trusted_schema", false)?;
    Ok(connection)
}

fn check(connection: &Connection) -> Result<()> {
    let number = |name| connection.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    let (id, version) = (number("application_id")?, number("user_version")?);
    if (id, version) != (APPLICATION_ID, VERSION) {
        return Err(Error::UnsupportedVersion {
            format: "scene analyses",
            found: u32::try_from(version).unwrap_or_default(),
        });
    }
    Ok(())
}

/// Writes all of them or none.
fn insert(project: &Project, records: &[(&str, &str, &[u8])]) -> Result<()> {
    storage::mkdir(&project.path(ANALYSIS)?)?;
    let mut connection = connect(&database(project)?, OpenFlags::SQLITE_OPEN_CREATE)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let is_new =
        !transaction.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |row| {
            row.get::<_, bool>(0)
        })?;
    if is_new {
        transaction.execute_batch(
            "CREATE TABLE readings (
                kind TEXT NOT NULL, id TEXT NOT NULL, json BLOB NOT NULL, PRIMARY KEY (kind, id)
            ) STRICT",
        )?;
        transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
        transaction.pragma_update(None, "user_version", VERSION)?;
    }
    check(&transaction)?;
    {
        let mut insert =
            transaction.prepare("INSERT OR REPLACE INTO readings VALUES (?1, ?2, ?3)")?;
        for (kind, id, bytes) in records {
            insert.execute(params![kind, id, bytes])?;
        }
    }
    Ok(transaction.commit()?)
}

fn is_damaged(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt)
    )
}

/// Does the work again once when the database is damaged, with what could be saved of it.
fn repaired<T>(project: &Project, work: impl Fn() -> Result<T>) -> Result<T> {
    match work() {
        Err(Error::Readings(error)) if is_damaged(&error) => {
            set_aside(project)?;
            work()
        }
        done => done,
    }
}

/// Gives the damaged database another name, which nothing reads or deletes, and starts a new one
/// with the records that can still be read.
fn set_aside(project: &Project) -> Result<()> {
    // Not the lock of the project, which the caller may hold.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let path = database(project)?;
    // Another request may have done it since.
    if is_sound(project)? {
        return Ok(());
    }
    let mut aside = PathBuf::new();
    for number in 1.. {
        aside = project.checked_file_path(&format!("{READINGS}-damaged-{number}"))?;
        if storage::metadata(&aside)?.is_none() {
            break;
        }
    }
    storage::rename(&path, &aside)?;
    // What was left of a change to the old one must not be read into the new one.
    let journal = project.checked_file_path(&format!("{READINGS}-journal"))?;
    if storage::metadata(&journal)?.is_some() {
        at(&journal, fs::remove_file(&journal))?;
    }
    let saved = salvage(&aside);
    let records: Vec<_> = saved
        .iter()
        .map(|(kind, id, bytes)| (&kind[..], &id[..], &bytes[..]))
        .collect();
    if records.is_empty() {
        return Ok(());
    }
    insert(project, &records)
}

fn is_sound(project: &Project) -> Result<bool> {
    let verdict = || -> Result<bool> {
        let Some(connection) = open(project)? else {
            return Ok(true);
        };
        let found = connection.pragma_query_value(None, "quick_check", |row| row.get(0));
        Ok(found.map(|found: String| found == "ok")?)
    };
    match verdict() {
        Err(Error::Readings(error)) if is_damaged(&error) => Ok(false),
        verdict => verdict,
    }
}

/// Reads from both ends up to the damage.
fn salvage(path: &Path) -> Vec<(String, String, Vec<u8>)> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let mut saved = Vec::new();
    let Ok(connection) = Connection::open_with_flags(path, flags) else {
        return saved;
    };
    let mut seen = HashSet::new();
    for order in ["ASC", "DESC"] {
        let mut keep = |kind: String, id: String, bytes: Vec<u8>| {
            let is_json = serde_json::from_slice::<serde::de::IgnoredAny>(&bytes).is_ok();
            if is_json && seen.insert((kind.clone(), id.clone())) {
                saved.push((kind, id, bytes));
            }
        };
        // Ends at the first row that cannot be read.
        let _ = read_all(&connection, order, &mut keep);
    }
    saved
}

fn read_all(
    connection: &Connection,
    order: &str,
    keep: &mut impl FnMut(String, String, Vec<u8>),
) -> rusqlite::Result<()> {
    let select = format!("SELECT kind, id, json FROM readings ORDER BY rowid {order}");
    let mut select = connection.prepare(&select)?;
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        keep(row.get(0)?, row.get(1)?, row.get(2)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Book {
        _scratch: tempfile::TempDir,
        project: Project,
    }

    fn text(number: usize) -> ContentHash {
        ContentHash::of(format!("scene {number}").as_bytes())
    }

    fn analysis(number: usize, model: &str) -> SceneAnalysis {
        serde_json::from_value(json!({ "schema_version": 1, "scene_sha256": text(number),
            "prompt_version": 8, "model": model, "run_id": Uuid::nil(),
            "names": [], "events": [], "dropped": 0 }))
        .unwrap()
    }

    fn article(page: Uuid) -> serde_json::Value {
        json!({ "schema_version": 1, "page": page, "prompt_version": 1, "model": "fixture",
            "notes": [], "seen": [text(1)], "quotes": [], "over": [], "parts": [] })
    }

    impl Book {
        fn new() -> Self {
            let scratch = tempfile::tempdir().unwrap();
            let root = scratch.path().join("Book");
            let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
            Self {
                _scratch: scratch,
                project,
            }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.project.root.join(name)
        }

        /// As an earlier version does.
        fn write_file(&self, name: &str, value: &impl Serialize) {
            let path = self.path(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
        }

        fn scene_file(number: usize) -> String {
            file_name::<SceneAnalysis>(text(number).as_str())
        }

        fn model(&self, number: usize) -> Option<String> {
            let found = self.project.scene_analysis(&text(number)).unwrap();
            found.map(|analysis| analysis.model)
        }

        fn names(&self) -> Vec<String> {
            names_in(&self.path(ANALYSIS)).unwrap()
        }
    }

    #[test]
    fn the_files_of_an_earlier_version_are_read_and_then_taken_in() {
        let book = Book::new();
        let page = Uuid::new_v4();
        for number in 0..3 {
            book.write_file(&Book::scene_file(number), &analysis(number, "old"));
        }
        book.write_file(&file_name::<Article>(&page.to_string()), &article(page));
        book.write_file(".narrative/analysis/names.json", &json!({ "kept": true }));
        let check = || {
            assert_eq!(book.model(2).as_deref(), Some("old"));
            assert_eq!(book.project.analyzed_texts().unwrap().len(), 3);
            assert_eq!(book.project.article(page).unwrap().unwrap().seen, [text(1)]);
        };
        check();
        assert_eq!(book.project.gather_analyses().unwrap(), 4);
        assert_eq!(book.names(), ["names.json", "readings.sqlite"]);
        check();
        assert_eq!(book.project.gather_analyses().unwrap(), 0);
    }

    #[test]
    fn a_file_that_cannot_be_understood_stays_and_hides_nothing() {
        let book = Book::new();
        book.project
            .record_scene_analysis(&analysis(1, "kept"))
            .unwrap();
        book.write_file(&Book::scene_file(1), &json!({ "schema_version": 9 }));
        // The analysis of another scene, under the wrong name.
        book.write_file(&Book::scene_file(2), &analysis(3, "stray"));
        assert_eq!(book.project.gather_analyses().unwrap(), 0);
        assert!(book.path(&Book::scene_file(1)).exists());
        assert!(book.path(&Book::scene_file(2)).exists());
        assert_eq!(book.model(1).as_deref(), Some("kept"));
        assert_eq!(book.model(2), None);
    }

    #[test]
    fn what_was_written_last_counts() {
        let book = Book::new();
        let record = |model| {
            let analysis = analysis(1, model);
            book.project.record_scene_analysis(&analysis).unwrap();
        };
        record("first");
        // An earlier version opened the project since, or a move stopped before its end.
        book.write_file(&Book::scene_file(1), &analysis(1, "second"));
        assert_eq!(book.model(1).as_deref(), Some("second"));
        assert_eq!(book.project.gather_analyses().unwrap(), 1);
        assert_eq!(book.model(1).as_deref(), Some("second"));

        book.write_file(&Book::scene_file(1), &analysis(1, "third"));
        record("fourth");
        assert_eq!(book.model(1).as_deref(), Some("fourth"));
        assert!(!book.path(&Book::scene_file(1)).exists());
    }

    #[test]
    fn a_damaged_database_is_set_aside_with_what_it_still_holds() {
        let book = Book::new();
        for number in 0..60 {
            let long = format!("model {number} {}", "x".repeat(900));
            book.project
                .record_scene_analysis(&analysis(number, &long))
                .unwrap();
        }
        let path = book.path(READINGS);
        let mut bytes = fs::read(&path).unwrap();
        let middle = bytes.len() / 2 / 4096 * 4096;
        bytes[middle..middle + 4096].fill(0xA5);
        fs::write(&path, &bytes).unwrap();

        // Whichever question meets the damage first, the rest goes on.
        let found = (0..60).filter(|number| book.model(*number).is_some());
        let found = found.count();
        assert!((30..60).contains(&found), "{found} of 60");
        let aside = book.path(&format!("{READINGS}-damaged-1"));
        assert_eq!(fs::read(&aside).unwrap(), bytes);
        assert!(!book.names().contains(&"readings.sqlite-damaged-2".into()));
        book.project
            .record_scene_analysis(&analysis(99, "new"))
            .unwrap();
        assert_eq!(book.model(99).as_deref(), Some("new"));
    }

    #[test]
    fn something_else_under_its_name_is_set_aside() {
        let book = Book::new();
        book.write_file(READINGS, &json!({ "not": "a database".repeat(200) }));
        assert_eq!(book.model(1), None);
        book.project
            .record_scene_analysis(&analysis(1, "new"))
            .unwrap();
        assert_eq!(book.model(1).as_deref(), Some("new"));
        assert!(book.path(&format!("{READINGS}-damaged-1")).exists());
    }

    #[test]
    fn a_database_of_a_newer_version_is_left_alone() {
        let book = Book::new();
        let record = || book.project.record_scene_analysis(&analysis(1, "new"));
        record().unwrap();
        let connection = Connection::open(book.path(READINGS)).unwrap();
        connection.pragma_update(None, "user_version", 2).unwrap();
        drop(connection);
        let before = fs::read(book.path(READINGS)).unwrap();
        assert!(matches!(
            book.project.scene_analysis(&text(1)),
            Err(Error::UnsupportedVersion { found: 2, .. })
        ));
        assert!(record().is_err());
        assert_eq!(fs::read(book.path(READINGS)).unwrap(), before);
    }
}
