//! Keeps what was worked out from the story bible while none of its files changes. A long book
//! takes a second to put its timeline together, and each page and each move of the caret needs it.

use crate::{CONFIG, Entity, Error, Project, Result, articles::ARTICLES, at, storage};
use std::{
    any::{Any, TypeId},
    collections::HashMap,
    fs::{self, Metadata},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};
use uuid::Uuid;

/// A file can change twice between two ticks of the clock that dates it, and keep its size. What
/// was read from one this fresh is not kept.
const SETTLED: Duration = Duration::from_secs(2);

/// The date and the size of a file.
pub(crate) type Stamp = (SystemTime, u64);

/// None for anything but a file, or without a date.
pub(crate) fn stamp(metadata: &Metadata) -> Option<Stamp> {
    let is_file = metadata.is_file();
    is_file.then(|| Some((metadata.modified().ok()?, metadata.len())))?
}

/// Whether a file with this stamp would show its next change.
pub(crate) fn is_settled((modified, _): Stamp, now: SystemTime) -> bool {
    now.duration_since(modified).is_ok_and(|age| age >= SETTLED)
}

type Files = Vec<(PathBuf, Option<Stamp>)>;

struct Kept {
    files: Files,
    value: Arc<dyn Any + Send + Sync>,
}

/// By type and by book.
type Values = HashMap<(TypeId, Option<Uuid>), Kept>;

/// Shared by every view of one open project. Each book of a saga has its own values.
#[derive(Clone, Default)]
pub(crate) struct Memory(Arc<Mutex<Values>>);

impl Memory {
    fn kept(&self) -> MutexGuard<'_, Values> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Project {
    /// What `build` makes of the manuscript, the analysis, the pages, the facts and the events,
    /// or what it made last time if none of their files changed. It must read nothing else, and
    /// there is one value for each type.
    pub fn remembered<T, E>(
        &self,
        build: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<Arc<T>, E>
    where
        T: Any + Send + Sync,
        E: From<Error>,
    {
        self.remembered_while(Self::story_files, build)
    }

    /// As `remembered`, for what also reads the texts that a model wrote for the pages.
    pub fn remembered_with_articles<T, E>(
        &self,
        build: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<Arc<T>, E>
    where
        T: Any + Send + Sync,
        E: From<Error>,
    {
        let files = |project: &Self| {
            let mut files = project.story_files()?;
            list(&project.path(ARTICLES)?, false, &mut files)?;
            files.sort_unstable();
            Ok(files)
        };
        self.remembered_while(files, build)
    }

    /// Every page of the Story Bible, read once for each state of the story.
    pub fn pages(&self) -> Result<Arc<Vec<Entity>>> {
        self.remembered(|| self.catalog_entities(None))
    }

    fn remembered_while<T, E>(
        &self,
        files: impl FnOnce(&Self) -> Result<Files>,
        build: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<Arc<T>, E>
    where
        T: Any + Send + Sync,
        E: From<Error>,
    {
        self.require_no_repair_transaction()?;
        // Read first: a change that comes while the value is made shows the next time.
        let files = files(self)?;
        let key = (TypeId::of::<T>(), self.current_book().map(|book| book.id));
        let kept = self.memory.kept().get(&key).and_then(|kept| {
            let is_current = kept.files == files;
            is_current.then(|| kept.value.clone())
        });
        if let Some(value) = kept.and_then(|value| value.downcast().ok()) {
            return Ok(value);
        }
        let value = Arc::new(build()?);
        let now = SystemTime::now();
        let is_settled = files
            .iter()
            .all(|(_, stamp)| stamp.is_some_and(|stamp| is_settled(stamp, now)));
        if is_settled {
            let value = value.clone();
            self.memory.kept().insert(key, Kept { files, value });
        } else {
            self.memory.kept().remove(&key);
        }
        Ok(value)
    }

    /// Page texts and saved revisions never change under their name, so they are not here.
    fn story_files(&self) -> Result<Files> {
        let mut files = Files::new();
        let mut add = |path: PathBuf| -> Result<()> {
            if let Some(metadata) = storage::metadata(&path)? {
                files.push((path, stamp(&metadata)));
            }
            Ok(())
        };
        add(self.path(CONFIG)?)?;
        for path in self.manifest_paths()? {
            add(path)?;
        }
        for directory in ["bible", "bible/canon/records", ".narrative/analysis"] {
            list(&self.path(directory)?, false, &mut files)?;
        }
        list(&self.path("manuscript")?, true, &mut files)?;
        files.sort_unstable();
        Ok(files)
    }
}

/// The files of a folder and, for the manuscript of a saga, of the folders of its books.
fn list(directory: &Path, is_deep: bool, files: &mut Files) -> Result<()> {
    if storage::metadata(directory)?.is_none() {
        return Ok(());
    }
    for entry in at(directory, fs::read_dir(directory))? {
        let entry = at(directory, entry)?;
        let metadata = at(directory, entry.metadata())?;
        if !metadata.is_dir() {
            files.push((entry.path(), stamp(&metadata)));
        } else if is_deep {
            list(&entry.path(), false, files)?;
        }
    }
    Ok(())
}
