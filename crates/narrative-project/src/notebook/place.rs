//! Finds the passage of a note again after the text changed.
//!
//! The search always starts from the passage as it was chosen, and the note is never rewritten by
//! it. A passage counts as found when its text is unchanged, when its paragraph is the same one by
//! the identities of the project, or when the exact words are found once with what stood beside
//! them. It also counts as found when it was only reworded: what stood on both sides is still there
//! and nowhere else, and most of its words stand between. The nearest of several places is never taken for the right one: they are all shown.

use super::{NoteScope, NotebookError, find_chapter};
use crate::{
    Block, Chapter, Manifest, Project, RangeBuffer, Result, Revision, RevisionBinding, Scene,
    scene_layout, utf16_source_offset,
};
use narrative_core::{ByteRange, ContentHash};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Cow,
    collections::{HashMap, hash_map::Entry},
};
use uuid::Uuid;

/// How much of the text on each side of a passage is kept with it.
const CONTEXT_BYTES: usize = 200;
const PASSAGE_BYTES: usize = 64 * 1024;
/// How much of it must still stand beside the words to tell that they are the same passage.
const NEAR: usize = 24;
const TELLING: usize = 8;
/// More places than this are counted and not shown.
const SHOWN: usize = 20;
/// The same text can come back several times in the history of a chapter.
const EDITIONS: usize = 4;

/// The passage of a note as it was when the author chose it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NoteAnchor {
    /// The last saved revision of the chapter at that time.
    pub saved: RevisionBinding,
    /// The exact text of the chapter that `byte_range` counts in. It differs from the saved one
    /// for a passage chosen among unsaved changes.
    pub text_sha256: ContentHash,
    pub scene_id: Uuid,
    pub byte_range: ByteRange,
    pub quote: String,
    pub before: String,
    pub after: String,
    /// Whether the text just before the words told them from every equal place of the chapter.
    pub before_tells: bool,
    pub after_tells: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NotePlace {
    /// A note about no passage, whose book, chapter or scene is there.
    Here {
        #[serde(skip_serializing_if = "Option::is_none")]
        scene: Option<NoteScene>,
    },
    Attached {
        passage: NoteSpot,
        /// The passage was chosen in a text that is not saved yet.
        provisional: bool,
    },
    /// The words are there, but which place is meant is for the author to say.
    Candidates {
        passages: Vec<NoteSpot>,
        total: usize,
    },
    Missing,
    /// The chapter or the scene is not in the book any more.
    Removed,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct NoteScene {
    pub id: Uuid,
    pub number: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct NoteSpot {
    pub byte_range: ByteRange,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scene: Option<NoteScene>,
    pub before: String,
    pub after: String,
    /// The same place in the text the editor shows, when it shows it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selection_utf16: Option<ByteRange>,
}

/// A state of a chapter that places are looked for in.
struct Text<'a> {
    source: Cow<'a, str>,
    sha256: ContentHash,
    scenes: Cow<'a, [Scene]>,
    is_saved: bool,
}

/// Places in the recorded texts, each of which is read once.
pub(super) struct Places<'a> {
    project: &'a Project,
    manifest: &'a Manifest,
    texts: HashMap<Uuid, Option<Text<'a>>>,
}

impl<'a> Places<'a> {
    pub fn new(project: &'a Project, manifest: &'a Manifest) -> Self {
        Self {
            project,
            manifest,
            texts: HashMap::new(),
        }
    }

    pub fn of(&mut self, scope: &NoteScope) -> Result<NotePlace> {
        let here = |known| match known {
            true => NotePlace::Here { scene: None },
            false => NotePlace::Removed,
        };
        let document_id = match scope {
            NoteScope::Free => return Ok(here(true)),
            NoteScope::Book { book_id } => {
                let books = self.project.books();
                return Ok(here(
                    book_id.is_none_or(|id| books.iter().any(|book| book.id == id)),
                ));
            }
            NoteScope::Chapter { document_id } | NoteScope::Scene { document_id, .. } => {
                *document_id
            }
            NoteScope::Passage { anchor } => anchor.saved.document_id,
        };
        let Some((chapter, true)) = find_chapter(self.manifest, document_id) else {
            return Ok(NotePlace::Removed);
        };
        match scope {
            NoteScope::Scene { scene_id, .. } => {
                let scenes = chapter.latest().map(|latest| latest.scenes.as_slice());
                let scene = scene(chapter, scenes.unwrap_or_default(), *scene_id);
                Ok(scene.map_or(NotePlace::Removed, |scene| NotePlace::Here {
                    scene: Some(scene),
                }))
            }
            NoteScope::Passage { anchor } => {
                let text = match self.texts.entry(document_id) {
                    Entry::Occupied(known) => known.into_mut(),
                    Entry::Vacant(new) => new.insert(recorded(self.project, chapter)),
                };
                // A text that cannot be read leaves the note to its author.
                Ok(text
                    .as_ref()
                    .map_or(NotePlace::Missing, |text| place(chapter, anchor, text)))
            }
            _ => Ok(here(true)),
        }
    }
}

fn recorded<'a>(project: &Project, chapter: &'a Chapter) -> Option<Text<'a>> {
    let latest = chapter.latest()?;
    Some(Text {
        source: Cow::Owned(project.load_snapshot(latest).ok()?),
        sha256: latest.sha256.clone(),
        scenes: Cow::Borrowed(&latest.scenes),
        is_saved: true,
    })
}

/// The whole chapter as the editor holds it, and where the text of its page starts in it.
fn in_editor<'a>(
    project: &Project,
    chapter: &'a Chapter,
    buffer: &RangeBuffer,
) -> Result<(Text<'a>, usize)> {
    let base = chapter
        .revision(buffer.saved.revision_id)
        .filter(|base| base.sha256 == buffer.saved.sha256)
        .ok_or(NotebookError::UnknownScope)?;
    let saved = project.load_snapshot(base)?;
    let shown = match buffer.scene_id {
        None => ByteRange::from(0..saved.len()),
        Some(id) => {
            let mut scenes = base.scenes.iter();
            let scene = scenes.find(|scene| scene.id == id);
            scene.ok_or(NotebookError::UnknownScope)?.byte_range
        }
    };
    if shown.slice(&saved) == Some(&buffer.text) {
        return Ok((
            Text {
                source: Cow::Owned(saved),
                sha256: base.sha256.clone(),
                scenes: Cow::Borrowed(&base.scenes),
                is_saved: true,
            },
            shown.start,
        ));
    }
    let source = [&saved[..shown.start], &buffer.text, &saved[shown.end..]].concat();
    if source.len() as u64 > crate::MAX_SOURCE_BYTES {
        return Err(NotebookError::LongPassage.into());
    }
    let (scenes, _) = scene_layout::reconcile(
        &source,
        &base.scene_separator,
        Some((base, &saved)),
        base.manual_scene_starts.as_deref(),
    )?;
    Ok((
        Text {
            sha256: ContentHash::of(source.as_bytes()),
            source: Cow::Owned(source),
            scenes: Cow::Owned(scenes),
            is_saved: false,
        },
        shown.start,
    ))
}

/// The exact selection of an editor. Nothing is written, and no text may be edited because of it.
pub(super) fn anchor(
    project: &Project,
    chapter: &Chapter,
    buffer: &RangeBuffer,
    selection_utf16: ByteRange,
) -> Result<NoteAnchor> {
    let (text, page) = in_editor(project, chapter, buffer)?;
    let at = |offset| {
        utf16_source_offset(&buffer.text, offset)
            .map(|offset| page + offset)
            .ok_or(NotebookError::NoPassage)
    };
    let byte_range = ByteRange::from(at(selection_utf16.start)?..at(selection_utf16.end)?);
    let quote = byte_range
        .slice(&text.source)
        .filter(|quote| !quote.trim().is_empty())
        .ok_or(NotebookError::NoPassage)?;
    if quote.len() > PASSAGE_BYTES {
        return Err(NotebookError::LongPassage.into());
    }
    let scene_id = scene_around(&text.scenes, byte_range)
        .ok_or(NotebookError::SeveralScenes)?
        .id;
    let (before, after) = around(&text.source, byte_range, CONTEXT_BYTES);
    let mut equal = [0, 0];
    for (start, words) in text.source.match_indices(quote) {
        equal[0] += usize::from(follows(&text.source[..start], before));
        equal[1] += usize::from(precedes(&text.source[start + words.len()..], after));
    }
    Ok(NoteAnchor {
        saved: buffer.saved.clone(),
        text_sha256: text.sha256,
        scene_id,
        byte_range,
        quote: quote.to_owned(),
        before: before.to_owned(),
        after: after.to_owned(),
        before_tells: equal[0] == 1,
        after_tells: equal[1] == 1,
    })
}

pub(super) fn in_buffer(
    project: &Project,
    manifest: &Manifest,
    buffer: &RangeBuffer,
    anchors: &[(Uuid, &NoteAnchor)],
) -> Result<HashMap<Uuid, NotePlace>> {
    let Some((chapter, true)) = find_chapter(manifest, buffer.saved.document_id) else {
        return Err(NotebookError::UnknownScope.into());
    };
    let (text, page) = in_editor(project, chapter, buffer)?;
    let end = page + buffer.text.len();
    // The offsets of all places are counted in one pass over the page.
    let mut offsets = Vec::new();
    let mut places: HashMap<_, _> = anchors
        .iter()
        .map(|(id, anchor)| (*id, place(chapter, anchor, &text)))
        .collect();
    for spot in places.values().flat_map(spots) {
        let ByteRange { start, end: to } = spot.byte_range;
        if page <= start && to <= end {
            offsets.extend([start - page, to - page]);
        }
    }
    let offsets = editor_offsets(&buffer.text, offsets);
    for place in places.values_mut() {
        for spot in spots_mut(place) {
            let ByteRange { start, end: to } = spot.byte_range;
            if page <= start && to <= end {
                spot.selection_utf16 =
                    Some((offsets[&(start - page)]..offsets[&(to - page)]).into());
            }
        }
    }
    Ok(places)
}

fn spots(place: &NotePlace) -> &[NoteSpot] {
    match place {
        NotePlace::Attached { passage, .. } => std::slice::from_ref(passage),
        NotePlace::Candidates { passages, .. } => passages,
        _ => &[],
    }
}

fn spots_mut(place: &mut NotePlace) -> &mut [NoteSpot] {
    match place {
        NotePlace::Attached { passage, .. } => std::slice::from_mut(passage),
        NotePlace::Candidates { passages, .. } => passages,
        _ => &mut [],
    }
}

/// The other way around of `utf16_source_offset`: the page counts UTF-16 units, no byte order mark,
/// and one unit for each end of a line.
fn editor_offsets(text: &str, mut bytes: Vec<usize>) -> HashMap<usize, usize> {
    bytes.sort_unstable();
    bytes.dedup();
    let mut found = HashMap::with_capacity(bytes.len());
    let mut wanted = bytes.into_iter().peekable();
    let mut units = 0;
    let mut after_return = false;
    for (index, character) in text.char_indices() {
        while let Some(byte) = wanted.next_if(|byte| *byte <= index) {
            found.insert(byte, units);
        }
        let is_mark = index == 0 && character == '\u{feff}';
        let ends_line = after_return && character == '\n';
        if !is_mark && !ends_line {
            units += character.len_utf16();
        }
        after_return = character == '\r';
    }
    found.extend(wanted.map(|byte| (byte, units)));
    found
}

fn place(chapter: &Chapter, anchor: &NoteAnchor, text: &Text) -> NotePlace {
    let source = &*text.source;
    let quote = anchor.quote.as_str();
    if quote.is_empty() {
        return NotePlace::Missing;
    }
    let found_at = |byte_range: ByteRange| {
        let knows = |sha256: &ContentHash| {
            chapter
                .revisions
                .iter()
                .any(|known| known.sha256 == *sha256)
        };
        NotePlace::Attached {
            passage: spot(chapter, text, byte_range),
            provisional: !text.is_saved && !knows(&anchor.text_sha256),
        }
    };
    let attached = |start: usize| found_at((start..start + quote.len()).into());
    if anchor.text_sha256 == text.sha256 && anchor.byte_range.slice(source) == Some(quote) {
        return attached(anchor.byte_range.start);
    }
    let editions = chapter
        .revisions
        .iter()
        .rev()
        .filter(|revision| revision.sha256 == anchor.text_sha256)
        .take(EDITIONS);
    for edition in editions {
        if let Some(start) = carried(edition, anchor, text) {
            return attached(start);
        }
    }

    let found: Vec<_> = source
        .match_indices(quote)
        .map(|(start, _)| start)
        .collect();
    // What tells the words from others stands beside them. A single place needs one side of it, and
    // one place among several needs all of it.
    let sides = |start: usize| {
        let before = (anchor.before_tells).then(|| follows(&source[..start], &anchor.before));
        let after = &source[start + quote.len()..];
        let after = (anchor.after_tells).then(|| precedes(after, &anchor.after));
        before.into_iter().chain(after)
    };
    if let [start] = *found
        && sides(start).any(|same| same)
    {
        return attached(start);
    }
    let mut same = found
        .iter()
        .filter(|start| sides(**start).count() > 0 && sides(**start).all(|same| same));
    if let (Some(start), None) = (same.next(), same.next()) {
        return attached(*start);
    }
    if found.is_empty() {
        return reworded(anchor, source).map_or(NotePlace::Missing, found_at);
    }
    let passages = found
        .iter()
        .take(SHOWN)
        .map(|start| spot(chapter, text, (*start..start + quote.len()).into()))
        .collect();
    NotePlace::Candidates {
        passages,
        total: found.len(),
    }
}

/// Follows the paragraph of the passage by its identity from the text it was chosen in.
fn carried(edition: &Revision, anchor: &NoteAnchor, text: &Text) -> Option<usize> {
    let old = |byte| block_at(&edition.scenes, byte);
    let new = |id| blocks(&text.scenes).find(|block| block.id == id);
    let quote = anchor.quote.as_str();
    let ByteRange { start, end } = anchor.byte_range;
    let is_there = |start: usize| {
        text.source
            .get(start..)?
            .starts_with(quote)
            .then_some(start)
    };
    let first = old(start);
    let last = old(end.checked_sub(1)?);
    if let Some(first) = first
        && let Some(block) = new(first.id).filter(|block| block.sha256 == first.sha256)
        && let Some(start) = is_there(block.byte_range.start + (start - first.byte_range.start))
    {
        return Some(start);
    }
    if let Some(last) = last
        && let Some(block) = new(last.id).filter(|block| block.sha256 == last.sha256)
        && let Some(start) = (block.byte_range.start + (end - last.byte_range.start))
            .checked_sub(quote.len())
            .and_then(is_there)
    {
        return Some(start);
    }
    // The paragraph was edited beside the passage.
    let block = new(first
        .filter(|first| last.is_some_and(|last| last.id == first.id))?
        .id)?;
    let inside = block.byte_range.slice(&text.source)?;
    let mut places = inside.match_indices(quote);
    let (at, _) = places.next()?;
    places
        .next()
        .is_none()
        .then_some(block.byte_range.start + at)
}

/// Where the words of the passage were changed in place. Each side must be found once, so that no
/// other place can be meant, and a passage replaced by another one is not the same.
fn reworded(anchor: &NoteAnchor, source: &str) -> Option<ByteRange> {
    let once = |side: &str| {
        let mut places = source.match_indices(side).map(|(start, _)| start);
        places
            .next()
            .filter(|_| tells(side) && places.next().is_none())
    };
    let (before, after) = (near_end(&anchor.before), near_start(&anchor.after));
    let start = once(before)? + before.len();
    let between = source.get(start..once(after)?)?;
    let paragraphs = |text: &str| text.lines().filter(|line| !line.trim().is_empty()).count();
    if paragraphs(between) != paragraphs(&anchor.quote) {
        return None;
    }
    let words = |text: &str| {
        text.split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let (old, mut new) = (words(&anchor.quote), words(between));
    let length = new.len();
    let kept = old.iter().filter(|word| {
        let at = new.iter().position(|other| other == *word);
        at.map(|at| new.swap_remove(at)).is_some()
    });
    let kept = kept.count();
    if kept == 0 || kept * 2 < old.len() || kept * 3 < length {
        return None;
    }
    let start = start + (between.len() - between.trim_start().len());
    Some((start..start + between.trim().len()).into())
}

fn blocks(scenes: &[Scene]) -> impl Iterator<Item = &Block> {
    scenes.iter().flat_map(|scene| &scene.blocks)
}

fn block_at(scenes: &[Scene], byte: usize) -> Option<&Block> {
    blocks(scenes).find(|block| (block.byte_range.start..block.byte_range.end).contains(&byte))
}

/// Whether some text says enough to know a place by.
fn tells(text: &str) -> bool {
    text.chars()
        .filter(|letter| letter.is_alphanumeric())
        .count()
        >= TELLING
}

fn near_end(before: &str) -> &str {
    let from = before.char_indices().rev().nth(NEAR - 1);
    from.map_or(before, |(index, _)| &before[index..])
}

fn near_start(after: &str) -> &str {
    let to = after.char_indices().nth(NEAR);
    to.map_or(after, |(index, _)| &after[..index])
}

fn follows(text: &str, before: &str) -> bool {
    let near = near_end(before);
    tells(near) && text.ends_with(near)
}

fn precedes(text: &str, after: &str) -> bool {
    let near = near_start(after);
    tells(near) && text.starts_with(near)
}

/// At most so many bytes on each side of a range, cut between characters.
fn around(source: &str, range: ByteRange, bytes: usize) -> (&str, &str) {
    let mut start = range.start.saturating_sub(bytes);
    while !source.is_char_boundary(start) {
        start += 1;
    }
    let mut end = (range.end + bytes).min(source.len());
    while !source.is_char_boundary(end) {
        end -= 1;
    }
    (&source[start..range.start], &source[range.end..end])
}

fn scene_around(scenes: &[Scene], range: ByteRange) -> Option<&Scene> {
    scenes
        .iter()
        .find(|scene| scene.byte_range.start <= range.start && range.end <= scene.byte_range.end)
}

fn spot(chapter: &Chapter, text: &Text, byte_range: ByteRange) -> NoteSpot {
    let (before, after) = around(&text.source, byte_range, CONTEXT_BYTES / 2);
    NoteSpot {
        byte_range,
        scene: scene_around(&text.scenes, byte_range)
            .and_then(|found| scene(chapter, &text.scenes, found.id)),
        before: before.to_owned(),
        after: after.to_owned(),
        selection_utf16: None,
    }
}

fn scene(chapter: &Chapter, scenes: &[Scene], id: Uuid) -> Option<NoteScene> {
    let index = scenes.iter().position(|scene| scene.id == id)?;
    Some(NoteScene {
        id,
        number: index + 1,
        title: chapter.scene_titles.get(&id).cloned(),
    })
}
