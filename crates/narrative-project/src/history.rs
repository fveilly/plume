//! The revisions of a chapter and how they are stored. Plume saves after each short pause, so a
//! long book collects tens of thousands of them, and each lists every paragraph of its chapter.
//! The manifest holds the latest revision of a chapter whole, and the ones just before it as
//! their differences from the next. The older ones are in packs, files that never change.

use crate::{
    Block, BlockKind, Chapter, Error, IdentityDiagnostic, MAX_METADATA_BYTES, Manifest, Project,
    Result, Revision, Scene, check_metadata_size, storage,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{
    collections::{BTreeMap, HashMap},
    ops::Deref,
    path::Path,
    sync::{Arc, Mutex, OnceLock, PoisonError},
};
use uuid::Uuid;

/// The format this version of Plume writes. Version 1 held every revision whole.
pub const MANIFEST_VERSION: u32 = 2;
pub(crate) const PACKS: &str = ".narrative/history";
const BACKUP: &str = "manifest-v1.json";
/// The rows of the recent revisions of a chapter that the manifest holds before they are packed.
/// An ordinary save changes a paragraph and its scene, so it has three.
const MAX_ROWS: usize = 256;

/// The revisions of a chapter, oldest first. One that is saved never changes.
#[derive(Clone, Debug, Default)]
pub struct History {
    revisions: Vec<Arc<Revision>>,
    /// The packs that hold the oldest ones, in the same order.
    packs: Vec<PackRef>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct PackRef {
    sha256: ContentHash,
    revisions: usize,
}

impl History {
    pub fn push(&mut self, revision: Revision) {
        self.revisions.push(Arc::new(revision));
    }

    pub(crate) fn pop(&mut self) {
        self.revisions.pop();
        while self.packed() > self.revisions.len() {
            self.packs.pop();
        }
    }

    pub(crate) fn extend(&mut self, revisions: Option<Revision>) {
        self.revisions.extend(revisions.map(Arc::new));
    }

    fn packed(&self) -> usize {
        self.packs.iter().map(|pack| pack.revisions).sum()
    }
}

impl Deref for History {
    type Target = [Arc<Revision>];

    fn deref(&self) -> &Self::Target {
        &self.revisions
    }
}

impl From<Vec<Revision>> for History {
    fn from(revisions: Vec<Revision>) -> Self {
        Self {
            revisions: revisions.into_iter().map(Arc::new).collect(),
            packs: Vec::new(),
        }
    }
}

impl<'a> IntoIterator for &'a History {
    type Item = &'a Arc<Revision>;
    type IntoIter = std::slice::Iter<'a, Arc<Revision>>;

    fn into_iter(self) -> Self::IntoIter {
        self.revisions.iter()
    }
}

/// Every revision whole, as `plume inspect --json` shows them.
impl Serialize for History {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter().map(|revision| &**revision))
    }
}

impl<'de> Deserialize<'de> for History {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Vec::<Revision>::deserialize(deserializer).map(Self::from)
    }
}

/// The scenes of a revision. Those of an older one are put together when they are first read.
#[derive(Clone)]
pub struct Scenes(Arc<Layout>);

struct Layout {
    scenes: OnceLock<Vec<Scene>>,
    packed: Option<(Arc<Vec<Rows>>, usize)>,
}

/// A scene without its blocks.
pub struct SceneOutline {
    pub id: Uuid,
    pub byte_range: ByteRange,
    pub sha256: ContentHash,
}

impl Scenes {
    /// The scenes without their blocks. To look through many revisions, this takes much less
    /// time and memory than the scenes themselves.
    pub fn outline(&self) -> Vec<SceneOutline> {
        let rows = match (self.0.scenes.get(), &self.0.packed) {
            (None, Some((rows, index))) => replay(&rows[..=*index], |rows| &rows.scenes),
            _ => flatten(self).0,
        };
        let mut end = 0;
        rows.into_iter()
            .map(|row| SceneOutline {
                id: row.id,
                byte_range: absolute(row.gap, row.length, &mut end),
                sha256: row.sha256,
            })
            .collect()
    }

    /// The rows that make these scenes from those of the revision after it, if they are known.
    fn known_rows(&self, next: Option<&Self>) -> Option<Rows> {
        let (rows, index) = self.0.packed.as_ref()?;
        let is_same = match next.map(|next| next.0.packed.as_ref()) {
            None => *index == 0,
            Some(Some((others, other))) => Arc::ptr_eq(rows, others) && *index == other + 1,
            Some(None) => false,
        };
        is_same.then(|| rows[*index].clone())
    }
}

impl From<Vec<Scene>> for Scenes {
    fn from(scenes: Vec<Scene>) -> Self {
        Self(Arc::new(Layout {
            scenes: OnceLock::from(scenes),
            packed: None,
        }))
    }
}

impl Deref for Scenes {
    type Target = Vec<Scene>;

    fn deref(&self) -> &Self::Target {
        self.0.scenes.get_or_init(|| match &self.0.packed {
            Some((rows, index)) => unfold(&rows[..=*index]),
            None => Vec::new(),
        })
    }
}

impl<'a> IntoIterator for &'a Scenes {
    type Item = &'a Scene;
    type IntoIter = std::slice::Iter<'a, Scene>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl std::fmt::Debug for Scenes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.deref().fmt(formatter)
    }
}

impl Serialize for Scenes {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        self.deref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Scenes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        Vec::<Scene>::deserialize(deserializer).map(Self::from)
    }
}

/// Places count from the end of the row before, so that an edit leaves the rows after it alone.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct SceneRow {
    id: Uuid,
    gap: i64,
    length: i64,
    sha256: ContentHash,
    blocks: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
struct BlockRow {
    id: Uuid,
    kind: BlockKind,
    gap: i64,
    length: i64,
    sha256: ContentHash,
}

/// The rows of a list that replace some of another one.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Change<T> {
    at: usize,
    removed: usize,
    added: Vec<T>,
}

impl<T: Clone + PartialEq> Change<T> {
    fn between(from: &[T], to: &[T]) -> Self {
        let same = |(a, b): &(&T, &T)| a == b;
        let at = from.iter().zip(to).take_while(same).count();
        let after = from[at..].iter().rev().zip(to[at..].iter().rev());
        let end = after.take_while(same).count();
        Self {
            at,
            removed: from.len() - at - end,
            added: to[at..to.len() - end].to_vec(),
        }
    }

    /// The length of the list once changed, or none if the change is not for a list this long.
    fn length_after(&self, length: usize) -> Option<usize> {
        let rest = length.checked_sub(self.at.checked_add(self.removed)?)?;
        Some(self.at + self.added.len() + rest)
    }
}

/// The scenes and the blocks of a revision, from those of the one after it.
#[derive(Clone, Debug, Deserialize, Serialize)]
struct Rows {
    scenes: Change<SceneRow>,
    blocks: Change<BlockRow>,
}

impl Rows {
    fn count(&self) -> usize {
        1 + self.scenes.added.len() + self.blocks.added.len()
    }

    fn between(from: &[Scene], to: &[Scene]) -> Self {
        let ((scenes, blocks), (new_scenes, new_blocks)) = (flatten(from), flatten(to));
        Self {
            scenes: Change::between(&scenes, &new_scenes),
            blocks: Change::between(&blocks, &new_blocks),
        }
    }
}

/// How a revision is written: whole without a next one, or by what differs from it.
fn rows(revision: &Revision, next: Option<&Revision>) -> Rows {
    revision
        .scenes
        .known_rows(next.map(|next| &next.scenes))
        .unwrap_or_else(|| Rows::between(next.map_or(&[], |next| &next.scenes), &revision.scenes))
}

fn replay<T: Clone>(rows: &[Rows], part: impl Fn(&Rows) -> &Change<T>) -> Vec<T> {
    let mut list = Vec::new();
    for change in rows.iter().map(part) {
        let end = change.at + change.removed;
        list.splice(change.at..end, change.added.iter().cloned());
    }
    list
}

/// Where the next row counts from. The arithmetic wraps, so that any place comes back as it was.
fn relative(range: ByteRange, end: &mut usize) -> (i64, i64) {
    let gap = range.start.wrapping_sub(*end) as i64;
    *end = range.end;
    (gap, range.end.wrapping_sub(range.start) as i64)
}

fn absolute(gap: i64, length: i64, end: &mut usize) -> ByteRange {
    let start = end.wrapping_add(gap as usize);
    *end = start.wrapping_add(length as usize);
    ByteRange { start, end: *end }
}

fn flatten(scenes: &[Scene]) -> (Vec<SceneRow>, Vec<BlockRow>) {
    let (mut scene_end, mut block_end) = (0, 0);
    let mut blocks = Vec::new();
    let rows = scenes
        .iter()
        .map(|scene| {
            blocks.extend(scene.blocks.iter().map(|block| {
                let (gap, length) = relative(block.byte_range, &mut block_end);
                BlockRow {
                    id: block.id,
                    kind: block.kind,
                    gap,
                    length,
                    sha256: block.sha256.clone(),
                }
            }));
            let (gap, length) = relative(scene.byte_range, &mut scene_end);
            SceneRow {
                id: scene.id,
                gap,
                length,
                sha256: scene.sha256.clone(),
                blocks: scene.blocks.len(),
            }
        })
        .collect();
    (rows, blocks)
}

/// The rows were checked when they were read, so each change fits the list before it.
fn unfold(rows: &[Rows]) -> Vec<Scene> {
    let mut blocks = replay(rows, |rows| &rows.blocks).into_iter();
    let (mut scene_end, mut block_end) = (0, 0);
    replay(rows, |rows| &rows.scenes)
        .into_iter()
        .map(|scene| Scene {
            id: scene.id,
            byte_range: absolute(scene.gap, scene.length, &mut scene_end),
            sha256: scene.sha256,
            blocks: blocks
                .by_ref()
                .take(scene.blocks)
                .map(|block| Block {
                    id: block.id,
                    kind: block.kind,
                    byte_range: absolute(block.gap, block.length, &mut block_end),
                    sha256: block.sha256,
                })
                .collect(),
        })
        .collect()
}

/// Whether each revision can be put together from the ones before it in the list.
fn are_whole(rows: &[Rows]) -> bool {
    let (mut scenes, mut blocks) = (Vec::new(), 0);
    rows.iter().all(|rows| {
        let is_known = rows.scenes.length_after(scenes.len()).is_some();
        let Some(length) = rows.blocks.length_after(blocks).filter(|_| is_known) else {
            return false;
        };
        blocks = length;
        let Change { at, removed, added } = &rows.scenes;
        scenes.splice(*at..at + removed, added.iter().map(|scene| scene.blocks));
        let listed = scenes
            .iter()
            .try_fold(0_usize, |sum, n| sum.checked_add(*n));
        listed == Some(blocks)
    })
}

/// A revision in a file. The first of a list is whole.
#[derive(Deserialize, Serialize)]
struct Entry {
    id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent_revision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restored_from_revision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    applied_patch_id: Option<ContentHash>,
    sha256: ContentHash,
    recorded_at_unix_ms: u64,
    scene_separator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    manual_scene_starts: Option<Vec<Uuid>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    identity_diagnostics: Vec<IdentityDiagnostic>,
    changes: Rows,
}

/// Newest first, like the entries.
fn entries(revisions: &[Arc<Revision>]) -> Vec<Entry> {
    let mut next = None;
    revisions
        .iter()
        .rev()
        .map(|revision| Entry {
            id: revision.id,
            parent_revision_id: revision.parent_revision_id,
            restored_from_revision_id: revision.restored_from_revision_id,
            applied_patch_id: revision.applied_patch_id.clone(),
            sha256: revision.sha256.clone(),
            recorded_at_unix_ms: revision.recorded_at_unix_ms,
            scene_separator: revision.scene_separator.clone(),
            manual_scene_starts: revision.manual_scene_starts.clone(),
            identity_diagnostics: revision.identity_diagnostics.clone(),
            changes: rows(revision, next.replace(&**revision)),
        })
        .collect()
}

/// Oldest first, or none if the list does not hold together.
fn revisions(entries: Vec<Entry>) -> Option<Vec<Arc<Revision>>> {
    let (entries, rows): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .map(|entry| {
            let revision = Revision {
                id: entry.id,
                parent_revision_id: entry.parent_revision_id,
                restored_from_revision_id: entry.restored_from_revision_id,
                applied_patch_id: entry.applied_patch_id,
                sha256: entry.sha256,
                recorded_at_unix_ms: entry.recorded_at_unix_ms,
                scene_separator: entry.scene_separator,
                manual_scene_starts: entry.manual_scene_starts,
                scenes: Vec::new().into(),
                identity_diagnostics: entry.identity_diagnostics,
            };
            (revision, entry.changes)
        })
        .unzip();
    if !are_whole(&rows) {
        return None;
    }
    let rows = Arc::new(rows);
    let mut revisions: Vec<_> = entries
        .into_iter()
        .enumerate()
        .map(|(index, mut revision)| {
            revision.scenes = Scenes(Arc::new(Layout {
                scenes: OnceLock::new(),
                packed: Some((rows.clone(), index)),
            }));
            Arc::new(revision)
        })
        .collect();
    revisions.reverse();
    Some(revisions)
}

#[derive(Deserialize, Serialize)]
struct Pack {
    schema_version: u32,
    document_id: Uuid,
    revisions: Vec<Entry>,
}

#[derive(Deserialize, Serialize)]
struct StoredManifest {
    schema_version: u32,
    chapters: Vec<StoredChapter>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    archived_chapters: Vec<StoredChapter>,
}

#[derive(Deserialize, Serialize)]
struct StoredChapter {
    document_id: Uuid,
    file_name: String,
    revisions: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    packs: Vec<PackRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    scene_titles: BTreeMap<Uuid, String>,
}

#[derive(Deserialize)]
struct Version {
    schema_version: u32,
}

/// The packs read so far, for every view of one open project.
#[derive(Clone, Default)]
pub(crate) struct Packs(Arc<Mutex<HashMap<ContentHash, PackRevisions>>>);

type PackRevisions = Arc<Vec<Arc<Revision>>>;

impl Manifest {
    /// Identifies this history: its chapters, their order and all their revisions.
    pub fn sha256(&self) -> Result<ContentHash> {
        #[derive(Serialize)]
        struct Part<'a> {
            document_id: Uuid,
            file_name: &'a str,
            scene_titles: &'a BTreeMap<Uuid, String>,
            revisions: Vec<(Uuid, &'a ContentHash)>,
            latest: Option<&'a Revision>,
        }
        let part = |chapters: &'_ [Chapter]| -> Result<Vec<u8>> {
            let parts = chapters.iter().map(|chapter| Part {
                document_id: chapter.document_id,
                file_name: &chapter.file_name,
                scene_titles: &chapter.scene_titles,
                revisions: chapter
                    .revisions
                    .iter()
                    .map(|r| (r.id, &r.sha256))
                    .collect(),
                latest: chapter.latest(),
            });
            Ok(serde_json::to_vec(&parts.collect::<Vec<_>>())?)
        };
        let mut bytes = part(&self.chapters)?;
        bytes.push(b'\n');
        bytes.extend(part(&self.archived_chapters)?);
        Ok(ContentHash::of(&bytes))
    }

    /// Whether this is the history that `sha256` identified. A record made before the second
    /// format counted the whole file, and still counts while that file is the one in use.
    pub(crate) fn is(&self, sha256: &ContentHash) -> Result<bool> {
        Ok(self.sha256()? == *sha256
            || (self.schema_version == SCHEMA_VERSION
                && ContentHash::of(&serde_json::to_vec(self)?) == *sha256))
    }

    /// The history without the packs, for another project that does not have them.
    pub(crate) fn unpacked(mut self) -> Self {
        for chapter in self.chapters.iter_mut().chain(&mut self.archived_chapters) {
            chapter.revisions.packs.clear();
        }
        self
    }
}

impl Project {
    pub(crate) fn read_history(&self, path: &Path) -> Result<Manifest> {
        let bytes = storage::read(path, MAX_METADATA_BYTES)?;
        let version = serde_json::from_slice::<Version>(&bytes)?.schema_version;
        if version == SCHEMA_VERSION {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        if version != MANIFEST_VERSION {
            return Err(Error::UnsupportedManifest(version));
        }
        let stored: StoredManifest = serde_json::from_slice(&bytes)?;
        let chapters = |stored: Vec<StoredChapter>| {
            stored
                .into_iter()
                .map(|chapter| self.read_chapter(chapter))
                .collect::<Result<Vec<_>>>()
        };
        Ok(Manifest {
            schema_version: version,
            chapters: chapters(stored.chapters)?,
            archived_chapters: chapters(stored.archived_chapters)?,
        })
    }

    fn read_chapter(&self, stored: StoredChapter) -> Result<Chapter> {
        let mut all = Vec::new();
        for pack in &stored.packs {
            let revisions = self.read_pack(pack, stored.document_id)?;
            all.extend(revisions.iter().cloned());
        }
        all.extend(
            revisions(stored.revisions)
                .ok_or_else(|| Error::MissingRevision(stored.file_name.clone()))?,
        );
        Ok(Chapter {
            document_id: stored.document_id,
            file_name: stored.file_name,
            revisions: History {
                revisions: all,
                packs: stored.packs,
            },
            scene_titles: stored.scene_titles,
        })
    }

    fn read_pack(&self, pack: &PackRef, document_id: Uuid) -> Result<PackRevisions> {
        let known = || self.packs.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(revisions) = known().get(&pack.sha256) {
            return Ok(revisions.clone());
        }
        let bytes = storage::read(&self.pack_path(&pack.sha256)?, MAX_METADATA_BYTES)?;
        let corrupt = || Error::CorruptHistory(pack.sha256.clone());
        if ContentHash::of(&bytes) != pack.sha256 {
            return Err(corrupt());
        }
        let read: Pack = serde_json::from_slice(&bytes)?;
        let revisions = Some(read)
            .filter(|read| read.schema_version == SCHEMA_VERSION && read.document_id == document_id)
            .and_then(|read| revisions(read.revisions))
            .filter(|revisions| revisions.len() == pack.revisions)
            .ok_or_else(corrupt)?;
        let revisions = Arc::new(revisions);
        known().insert(pack.sha256.clone(), revisions.clone());
        Ok(revisions)
    }

    fn pack_path(&self, sha256: &ContentHash) -> Result<std::path::PathBuf> {
        self.checked_file_path(&format!("{PACKS}/{}.json", sha256.as_str()))
    }

    /// The file of a history. The packs it names are in place when this returns.
    pub(crate) fn history_bytes(&self, manifest: &Manifest) -> Result<Vec<u8>> {
        let chapters = |chapters: &[Chapter]| {
            chapters
                .iter()
                .map(|chapter| self.store_chapter(chapter))
                .collect::<Result<Vec<_>>>()
        };
        let stored = StoredManifest {
            schema_version: MANIFEST_VERSION,
            chapters: chapters(&manifest.chapters)?,
            archived_chapters: chapters(&manifest.archived_chapters)?,
        };
        let mut bytes = serde_json::to_vec(&stored)?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn store_chapter(&self, chapter: &Chapter) -> Result<StoredChapter> {
        let history = &chapter.revisions;
        let mut packs = history.packs.clone();
        let mut recent = &history.revisions[history.packed()..];
        let mut from = 0;
        let mut count = 0;
        // The latest revision always stays in the manifest.
        for index in 0..recent.len().saturating_sub(1) {
            count += rows(&recent[index], Some(&recent[index + 1])).count();
            if count >= MAX_ROWS {
                packs.push(self.store_pack(chapter.document_id, &recent[from..=index])?);
                (from, count) = (index + 1, 0);
            }
        }
        recent = &recent[from..];
        Ok(StoredChapter {
            document_id: chapter.document_id,
            file_name: chapter.file_name.clone(),
            revisions: entries(recent),
            packs,
            scene_titles: chapter.scene_titles.clone(),
        })
    }

    fn store_pack(&self, document_id: Uuid, revisions: &[Arc<Revision>]) -> Result<PackRef> {
        let mut bytes = serde_json::to_vec(&Pack {
            schema_version: SCHEMA_VERSION,
            document_id,
            revisions: entries(revisions),
        })?;
        bytes.push(b'\n');
        let sha256 = ContentHash::of(&bytes);
        storage::mkdir(&self.path(PACKS)?)?;
        let path = self.pack_path(&sha256)?;
        check_metadata_size(&path, &bytes)?;
        let is_there = storage::metadata(&path)?.is_some();
        // One that a sync left unfinished is written again.
        if !is_there || storage::read(&path, MAX_METADATA_BYTES)? != bytes {
            storage::write(&path, &bytes, is_there)?;
            storage::sync_parent(&path)?;
        }
        Ok(PackRef {
            sha256,
            revisions: revisions.len(),
        })
    }

    /// Keeps a copy of a history in the first format before the second replaces it.
    pub(crate) fn back_up_history(&self, manifest: &Manifest, path: &Path) -> Result<()> {
        if manifest.schema_version != SCHEMA_VERSION {
            return Ok(());
        }
        let backup = path.with_file_name(BACKUP);
        if storage::metadata(&backup)?.is_some() || storage::metadata(path)?.is_none() {
            return Ok(());
        }
        let bytes = storage::read(path, MAX_METADATA_BYTES)?;
        let old: Manifest = match serde_json::from_slice::<Version>(&bytes)?.schema_version {
            SCHEMA_VERSION => serde_json::from_slice(&bytes)?,
            _ => return Ok(()),
        };
        if old.chapters.is_empty() && old.archived_chapters.is_empty() {
            return Ok(());
        }
        storage::write(&backup, &bytes, false)?;
        storage::sync_parent(&backup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scenes with this many blocks, each block with a length that its number gives.
    fn scenes(blocks: &[&[u8]]) -> Vec<Scene> {
        let mut end = 0;
        blocks
            .iter()
            .map(|numbers| {
                let start = end;
                let blocks: Vec<_> = numbers
                    .iter()
                    .map(|number| {
                        let start = end + 2;
                        end = start + usize::from(*number);
                        Block {
                            id: Uuid::from_u128(u128::from(*number)),
                            kind: BlockKind::Paragraph,
                            byte_range: ByteRange { start, end },
                            sha256: ContentHash::of(&[*number]),
                        }
                    })
                    .collect();
                Scene {
                    id: Uuid::from_u128(1000 + start as u128),
                    byte_range: ByteRange { start, end },
                    sha256: ContentHash::of(numbers),
                    blocks,
                }
            })
            .collect()
    }

    fn revision(blocks: &[&[u8]]) -> Arc<Revision> {
        Arc::new(Revision {
            id: Uuid::new_v4(),
            parent_revision_id: None,
            restored_from_revision_id: None,
            applied_patch_id: None,
            sha256: ContentHash::of(format!("{blocks:?}").as_bytes()),
            recorded_at_unix_ms: 1,
            scene_separator: "***".into(),
            manual_scene_starts: None,
            scenes: scenes(blocks).into(),
            identity_diagnostics: Vec::new(),
        })
    }

    fn text(revisions: &[Arc<Revision>]) -> String {
        let whole: Vec<&Revision> = revisions.iter().map(|revision| &**revision).collect();
        serde_json::to_string(&whole).unwrap()
    }

    #[test]
    fn revisions_come_back_as_they_were() {
        let all: Vec<_> = [
            &[][..],
            &[&[1, 2, 3][..]],
            &[&[1, 9, 3]],
            &[&[1, 9], &[3]],
            &[&[1, 9], &[], &[3, 4, 5]],
            &[&[7, 8, 1, 9], &[3, 4, 5]],
            &[&[3, 4, 5]],
            &[&[3, 4, 5]],
            &[&[5, 4, 3]],
            &[],
            &[&[6]],
        ]
        .map(revision)
        .into();
        let read = revisions(entries(&all)).unwrap();
        for (one, other) in all.iter().zip(&read).rev() {
            let outline = other.scenes.outline();
            assert_eq!(outline.len(), one.scenes.len());
            assert!(
                outline
                    .iter()
                    .zip(&one.scenes)
                    .all(|(a, b)| a.id == b.id && a.byte_range == b.byte_range)
            );
        }
        assert_eq!(text(&all), text(&read));
        // Written again from what was read, whole or in part.
        let json = |list: &[Arc<Revision>]| serde_json::to_string(&entries(list)).unwrap();
        assert_eq!(json(&all), json(&read));
        assert_eq!(json(&all[2..6]), json(&read[2..6]));
    }

    #[test]
    fn what_the_first_format_identified_still_counts_while_it_is_in_use() {
        let mut manifest = Manifest {
            schema_version: SCHEMA_VERSION,
            chapters: vec![Chapter {
                document_id: Uuid::new_v4(),
                file_name: "01.md".into(),
                revisions: vec![Revision::clone(&revision(&[&[1, 2]]))].into(),
                scene_titles: BTreeMap::new(),
            }],
            archived_chapters: Vec::new(),
        };
        let old = ContentHash::of(&serde_json::to_vec(&manifest).unwrap());
        assert!(manifest.is(&old).unwrap());
        assert!(manifest.is(&manifest.sha256().unwrap()).unwrap());
        let known = manifest.sha256().unwrap();
        manifest.schema_version = MANIFEST_VERSION;
        assert!(manifest.is(&known).unwrap());
        assert!(!manifest.is(&old).unwrap());
        manifest.chapters[0]
            .revisions
            .push(Revision::clone(&revision(&[&[1]])));
        assert!(!manifest.is(&known).unwrap());
        manifest.chapters[0].revisions.pop();
        assert!(manifest.is(&known).unwrap());
    }

    /// A book of 500,000 words with 100,000 saves. Run it alone, with `--release --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "a measure, not a check"]
    fn a_long_book_after_years_of_saves() {
        const CHAPTERS: usize = 100;
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        let text = |save: usize| -> String {
            let line = "word ".repeat(33);
            (0..150)
                .map(|block| {
                    let times = (save + 149 - block) / 150;
                    format!("{line}{block} {times}\n\n")
                })
                .collect()
        };
        let open = || Project::open(&root).unwrap();
        for chapter in 0..CHAPTERS {
            let path = scratch.path().join(format!("{chapter:03}.md"));
            std::fs::write(&path, format!("{chapter}\n\n{}", text(0))).unwrap();
            open().import(&path).unwrap();
        }
        let size = |project: &Project| {
            let path = project.path(crate::MANIFEST).unwrap();
            storage::metadata(&path).unwrap().unwrap().len() as f64 / 1e6
        };
        let mut saves = 0;
        for round in 0..100 {
            let project = open();
            let mut manifest = project.manifest().unwrap();
            for (index, chapter) in manifest.chapters.iter_mut().enumerate() {
                let mut before = format!("{index}\n\n{}", text(round * 10));
                for save in round * 10 + 1..=round * 10 + 10 {
                    let text = format!("{index}\n\n{}", text(save));
                    let last = chapter.latest().unwrap();
                    let (scenes, diagnostics) =
                        crate::scene_layout::reconcile(&text, "***", Some((last, &before)), None)
                            .unwrap();
                    let revision = project
                        .new_revision(&text, Some(last.id), scenes, diagnostics, None)
                        .unwrap();
                    before = text;
                    chapter.revisions.push(revision);
                    saves += 1;
                }
            }
            project.write_manifest(&manifest).unwrap();
            if [0, 9, 49, 99].contains(&round) {
                let start = std::time::Instant::now();
                let project = open();
                let manifest = project.manifest().unwrap();
                let first = start.elapsed();
                let start = std::time::Instant::now();
                project.manifest().unwrap();
                let again = start.elapsed();
                let start = std::time::Instant::now();
                project.write_manifest(&manifest).unwrap();
                println!(
                    "{saves} saves: manifest {:.1} MB, {} packs, opened in {first:?}, read again in {again:?}, written in {:?}",
                    size(&project),
                    std::fs::read_dir(root.join(PACKS)).map_or(0, Iterator::count),
                    start.elapsed(),
                );
            }
        }
    }

    #[test]
    fn a_revision_that_does_not_fit_the_next_is_refused() {
        let all = [revision(&[&[1, 2]]), revision(&[&[1, 2, 3], &[4]])];
        let broken = |break_it: fn(&mut Rows)| {
            let mut entries = entries(&all);
            break_it(&mut entries[1].changes);
            revisions(entries).is_none()
        };
        assert!(!broken(|_| {}));
        assert!(broken(|rows| rows.blocks.at = 9));
        assert!(broken(|rows| rows.blocks.removed = usize::MAX));
        assert!(broken(|rows| rows.scenes.added[0].blocks = usize::MAX));
    }
}
