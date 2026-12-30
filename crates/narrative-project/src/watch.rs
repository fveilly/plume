use crate::{Error, Manifest, Project, Result, portable_file_name, storage, utf8};
use narrative_core::ContentHash;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, Metadata},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};
use uuid::Uuid;

// Periodic full checks also catch same-size edits with preserved timestamps.
const VERIFY_EVERY: u8 = 20;

pub struct ManuscriptWatcher {
    project: Project,
    manifest_stamp: Vec<Option<FileStamp>>,
    chapters: Vec<WatchedChapter>,
    pending_new: HashMap<String, ContentHash>,
    until_full_check: u8,
}

#[derive(Debug, Default)]
pub struct WatchUpdate {
    pub recorded: usize,
    pub discovered: usize,
    pub refresh_search: bool,
    pub visibility_changed: bool,
    pub problems: Vec<WatchProblem>,
}

#[derive(Debug)]
pub struct WatchProblem {
    pub file_name: String,
    pub message: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: SystemTime,
    length: u64,
}

impl FileStamp {
    fn of(file: &Metadata) -> Option<Self> {
        Some(Self {
            modified: file.modified().ok()?,
            length: file.len(),
        })
    }
}

#[derive(PartialEq, Eq)]
struct ChapterHead {
    document_id: Uuid,
    file_name: String,
    revision_id: Uuid,
    sha256: ContentHash,
}

struct WatchedChapter {
    head: ChapterHead,
    stamp: Option<FileStamp>,
    pending: Option<ContentHash>,
    problem: Option<String>,
    missing: bool,
}

impl ManuscriptWatcher {
    pub fn new(project: &Project) -> Self {
        Self {
            project: project.clone(),
            manifest_stamp: Vec::new(),
            chapters: Vec::new(),
            pending_new: HashMap::new(),
            until_full_check: 0,
        }
    }

    pub fn unavailable(&self, document_id: Uuid) -> bool {
        self.chapters
            .iter()
            .any(|entry| entry.head.document_id == document_id && entry.problem.is_some())
    }

    /// Sample external edits. Call at regular intervals so two equal samples
    /// represent a quiet period. Only settled chapters are reparsed.
    pub fn poll(&mut self) -> Result<WatchUpdate> {
        let full = self.until_full_check == 0;
        let mut update = WatchUpdate {
            refresh_search: self.reload_heads(full)?,
            ..WatchUpdate::default()
        };
        let new_chapters = self.sample_new_chapters()?;
        let mut settled = HashMap::new();
        for chapter in &mut self.chapters {
            let result = sample(&self.project, chapter, full);
            let missing = matches!(&result, Err(Error::Io { source, .. }) if source.kind() == ErrorKind::NotFound);
            update.visibility_changed |= chapter.missing != missing;
            chapter.missing = missing;
            match result {
                Ok(Some(hash)) => {
                    if chapter.pending.as_ref() == Some(&hash) {
                        settled.insert(chapter.head.document_id, (&chapter.head, hash.clone()));
                    }
                    chapter.pending = Some(hash);
                    chapter.problem = None;
                }
                Ok(None) => {}
                Err(error) => {
                    chapter.pending = None;
                    if missing {
                        chapter.stamp = None;
                    }
                    let message = error.to_string();
                    if chapter.problem.as_ref() != Some(&message) {
                        update.problems.push(WatchProblem {
                            file_name: chapter.head.file_name.clone(),
                            message: message.clone(),
                        });
                        chapter.problem = Some(message);
                    }
                }
            }
        }

        if !settled.is_empty() || !new_chapters.is_empty() {
            let result = self
                .project
                .record_observed_chapters(&settled, &new_chapters);
            let attempted: HashSet<_> = settled.into_keys().collect();
            for chapter in &mut self.chapters {
                if attempted.contains(&chapter.head.document_id) {
                    chapter.pending = None;
                    chapter.stamp = None;
                }
            }
            (update.recorded, update.discovered) = result?;
            if update.recorded != 0 || update.discovered != 0 {
                update.refresh_search = true;
                self.reload_heads(true)?;
            }
        }
        self.until_full_check = if full {
            VERIFY_EVERY - 1
        } else {
            self.until_full_check - 1
        };
        Ok(update)
    }

    fn sample_new_chapters(&mut self) -> Result<BTreeMap<String, ContentHash>> {
        let registered = self
            .chapters
            .iter()
            .map(|chapter| chapter.head.file_name.to_lowercase())
            .collect();
        let files = self.project.unregistered_chapter_names(&registered)?;
        let mut pending = HashMap::new();
        let mut settled = BTreeMap::new();
        for name in files {
            let Some((_, _, hash)) = self.project.read_unregistered_chapter(&name) else {
                continue;
            };
            if self.pending_new.get(&name) == Some(&hash) {
                settled.insert(name, hash);
            } else {
                pending.insert(name, hash);
            }
        }
        self.pending_new = pending;
        Ok(settled)
    }

    fn reload_heads(&mut self, full: bool) -> Result<bool> {
        // The author can add a book while the watcher runs.
        self.project = self.project.reopen()?;
        let stamp = self
            .project
            .manifest_paths()?
            .iter()
            .map(|path| Ok(storage::metadata(path)?.as_ref().and_then(FileStamp::of)))
            .collect::<Result<Vec<_>>>()?;
        if !full && stamp.iter().all(Option::is_some) && stamp == self.manifest_stamp {
            return Ok(false);
        }

        let manifest = self.project.manifest()?;
        let heads = manifest
            .chapters
            .into_iter()
            .map(|chapter| {
                let revision = chapter
                    .latest()
                    .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))?;
                Ok(ChapterHead {
                    document_id: chapter.document_id,
                    revision_id: revision.id,
                    sha256: revision.sha256.clone(),
                    file_name: chapter.file_name,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let changed = !self.chapters.iter().map(|entry| &entry.head).eq(&heads);
        if changed {
            let mut previous: HashMap<_, _> = self
                .chapters
                .drain(..)
                .map(|entry| (entry.head.document_id, entry))
                .collect();
            self.chapters = heads
                .into_iter()
                .map(|head| {
                    if let Some(entry) = previous.remove(&head.document_id)
                        && entry.head == head
                    {
                        return entry;
                    }
                    WatchedChapter {
                        head,
                        stamp: None,
                        pending: None,
                        problem: None,
                        missing: false,
                    }
                })
                .collect();
        }
        self.manifest_stamp = stamp;
        Ok(changed)
    }
}

fn sample(
    project: &Project,
    chapter: &mut WatchedChapter,
    full: bool,
) -> Result<Option<ContentHash>> {
    let path = project.manuscript_path(&chapter.head.file_name)?;
    let stamp = storage::metadata(&path)?.as_ref().and_then(FileStamp::of);
    if !full && chapter.pending.is_none() && stamp.is_some() && stamp == chapter.stamp {
        return Ok(None);
    }
    chapter.stamp = stamp;
    let bytes = storage::read(&path, storage::MAX_SOURCE_BYTES)?;
    utf8(&path, &bytes)?;
    chapter.problem = None;
    let hash = ContentHash::of(&bytes);
    if hash == chapter.head.sha256 {
        chapter.pending = None;
        Ok(None)
    } else {
        Ok(Some(hash))
    }
}

impl Project {
    fn unregistered_chapter_names(&self, registered: &HashSet<String>) -> Result<Vec<String>> {
        let mut names = Vec::new();
        for (prefix, directory) in self.chapter_folders()? {
            names.append(&mut unregistered_names(&prefix, &directory, registered)?);
        }
        Ok(names)
    }

    fn read_unregistered_chapter(&self, name: &str) -> Option<(PathBuf, Vec<u8>, ContentHash)> {
        let path = self.manuscript_path(name).ok()?;
        let bytes = storage::read(&path, storage::MAX_SOURCE_BYTES).ok()?;
        utf8(&path, &bytes).ok()?;
        let hash = ContentHash::of(&bytes);
        Some((path, bytes, hash))
    }

    fn record_observed_chapters(
        &self,
        settled: &HashMap<Uuid, (&ChapterHead, ContentHash)>,
        new_chapters: &BTreeMap<String, ContentHash>,
    ) -> Result<(usize, usize)> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        // A foreground configuration change must not leave the watcher
        // recording new bytes with a stale scene delimiter.
        let current = self.reopen()?;
        let mut recorded = 0;
        for chapter in &mut manifest.chapters {
            let Some((head, settled_sha256)) = settled.get(&chapter.document_id) else {
                continue;
            };
            let previous = chapter
                .latest()
                .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))?;
            if previous.id != head.revision_id
                || previous.sha256 != head.sha256
                || chapter.file_name != head.file_name
            {
                continue;
            }
            let Ok(path) = current.manuscript_path(&chapter.file_name) else {
                continue;
            };
            let Ok(bytes) = storage::read(&path, storage::MAX_SOURCE_BYTES) else {
                continue;
            };
            if ContentHash::of(&bytes) != *settled_sha256 {
                continue;
            }
            let revision = current.record_revision(&path, &bytes, Some(previous))?;
            chapter.revisions.push(revision);
            recorded += 1;
        }
        let discovered = if !new_chapters.is_empty() && !current.has_rename_journal()? {
            current.register_observed_chapters(&mut manifest, new_chapters)?
        } else {
            0
        };
        if recorded != 0 || discovered != 0 {
            self.write_manifest(&manifest)?;
        }
        Ok((recorded, discovered))
    }

    fn register_observed_chapters(
        &self,
        manifest: &mut Manifest,
        settled: &BTreeMap<String, ContentHash>,
    ) -> Result<usize> {
        let registered = manifest
            .chapters
            .iter()
            .map(|chapter| chapter.file_name.to_lowercase())
            .collect();
        let available: HashSet<_> = self
            .unregistered_chapter_names(&registered)?
            .into_iter()
            .collect();
        // An exact copy of a missing chapter might be an external rename. Leave
        // its identity for the author to resolve through the existing rename flow.
        let missing: HashSet<_> = manifest
            .chapters
            .iter()
            .filter_map(|chapter| {
                let path = self.manuscript_path(&chapter.file_name).ok()?;
                if storage::metadata(&path).ok()?.is_some() {
                    return None;
                }
                Some(chapter.latest()?.sha256.clone())
            })
            .collect();
        let mut discovered = 0;
        for (name, expected) in settled {
            if !available.contains(name) || missing.contains(expected) {
                continue;
            }
            let Some((path, bytes, hash)) = self.read_unregistered_chapter(name) else {
                continue;
            };
            if hash == *expected {
                self.append_chapter(manifest, name.clone(), &path, &bytes)?;
                discovered += 1;
            }
        }
        Ok(discovered)
    }
}

/// Chapter files of one folder that no manifest names. Two spellings of one name are left out.
fn unregistered_names(
    prefix: &str,
    directory: &Path,
    registered: &HashSet<String>,
) -> Result<Vec<String>> {
    let entries = match fs::read_dir(directory) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        result => storage::at(directory, result)?,
    };
    let mut files = HashMap::<String, Option<String>>::new();
    for entry in entries {
        let entry = storage::at(directory, entry)?;
        let file_name = entry.file_name();
        let Ok(name) = portable_file_name(Path::new(&file_name)) else {
            continue;
        };
        let folded = format!("{prefix}{name}").to_lowercase();
        if name.starts_with('.')
            || registered.contains(&folded)
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        files
            .entry(folded)
            .and_modify(|name| *name = None)
            .or_insert_with(|| Some(format!("{prefix}{name}")));
    }
    Ok(files.into_values().flatten().collect())
}
