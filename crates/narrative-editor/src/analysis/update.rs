//! Reads again only what the author changed in a scene.
//!
//! The paragraphs of the text last read are matched to those of the current one. What was found
//! in a paragraph that still says the same moves with it, and what was found in one that is gone
//! goes with it. The model reads the other paragraphs, with a few around them so that it knows
//! who is meant. It is not shown what was found before: a model given its earlier answers mostly
//! repeats them.
//!
//! A scene whose words changed by more than a third is read again as a whole.

use super::{
    BookScene, FIRST_VERSION_WITH_TRAITS, Found, SceneAnalysis, SceneText, comes_after, name_key,
    review::same_text,
};
use crate::Result;
use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    AnalysisStore, Project,
    analysis::{FoundEvent, SceneTime},
    folded_words,
};
use std::{
    cell::OnceCell,
    collections::{BTreeSet, HashMap, HashSet},
    fmt::Write as _,
};
use uuid::Uuid;

/// What the model is told besides the instructions for a whole scene.
pub(super) const INSTRUCTIONS: &str = r#"Only a part of the scene is given this time: the paragraphs the author changed, and a few around them marked (context). Use the marked ones to understand who and what is meant, and report nothing that they say.

Reply in the same shape with one more field before the others: {"said":"","names":[],"time":null,"events":[],"traits":[]}
said: what the paragraphs that are not marked say, in one or two short sentences, with a name in place of every "he", "her" or "his companion". Whoever acted or spoke just before is most often the one meant. In a dialogue, say who speaks and to whom.

Then report everything that said holds and the story bible needs, even when it is little: someone who is hurt or dies, an object that changes hands, what someone tells about their past or about another person. When it holds nothing of the kind, leave the lists empty. List under names only those that your events and traits use. The subject of a wound or a limp is the person, as a condition. Call an object what the paragraph calls it. Write every title and value in the language of the paragraphs, which source_locale gives, and never in the language of these instructions. Answer at once."#;

/// The words shown before a changed paragraph, so that the model knows who "he" is.
const WORDS_BEFORE: usize = 120;
/// Many short lines of a dialogue hold few names.
const MOST_BEFORE: usize = 8;
/// Two texts with more paragraphs than this between them, one times the other, have nothing
/// worth matching.
const MOST_COMPARED: usize = 4_000_000;
/// How a scene stands to the one before it is said in its first paragraphs.
const OPENING: usize = 3;

/// What a scene's current text has been read for.
pub(super) enum Standing {
    /// All of it.
    Read(SceneAnalysis),
    /// All but the paragraphs the author changed.
    Partly(Box<Carried>),
    Unread,
}

/// Finds what is known of each scene, from its text or from an earlier one.
pub(super) struct Readings<'a> {
    project: &'a Project,
    /// Whether an answer of the simulation gives way.
    real: bool,
    files: AnalysisStore<'a>,
    /// The texts that have been read. Most scenes need no list of them.
    texts: OnceCell<HashSet<ContentHash>>,
}

impl<'a> Readings<'a> {
    pub(super) fn new(project: &'a Project, real: bool) -> Self {
        Self {
            project,
            real,
            files: project.analysis_store(),
            texts: OnceCell::new(),
        }
    }

    pub(super) fn of(&self, item: &BookScene) -> Result<Standing> {
        if let Some(analysis) = super::current(&self.files, &item.scene.sha256, self.real)? {
            return Ok(Standing::Read(analysis));
        }
        Ok(match self.carried(item)? {
            Some(carried) if carried.changed.is_empty() => Standing::Read(carried.kept),
            Some(carried) => Standing::Partly(Box::new(carried)),
            None => Standing::Unread,
        })
    }

    /// The analysis of a scene that needs no more reading.
    pub(super) fn whole(&self, item: &BookScene) -> Result<Option<SceneAnalysis>> {
        Ok(match self.of(item)? {
            Standing::Read(analysis) => Some(analysis),
            Standing::Partly(_) | Standing::Unread => None,
        })
    }

    /// What the last reading of the scene still says about its current text.
    fn carried(&self, item: &BookScene) -> Result<Option<Carried>> {
        if self.texts.get().is_none() {
            let _ = self.texts.set(self.project.analyzed_texts()?);
        }
        let texts = self.texts.get().expect("the list was read");
        for revision in item.chapter.chapter().revisions.iter().rev() {
            // Most of the many versions are only looked through.
            let mut read = revision.scenes.outline().into_iter();
            if !read.any(|scene| scene.id == item.scene.id && texts.contains(&scene.sha256)) {
                continue;
            }
            let mut scenes = revision.scenes.iter();
            let Some(scene) = scenes.find(|scene| scene.id == item.scene.id) else {
                continue;
            };
            let Some(known) = super::current(&self.files, &scene.sha256, true)? else {
                continue;
            };
            if known.prompt_version < FIRST_VERSION_WITH_TRAITS {
                return Ok(None);
            }
            let chapter = self.project.load_snapshot(revision)?;
            let Some(before) = SceneText::new(&chapter, scene) else {
                return Ok(None);
            };
            return Ok(carry(&known, &before, &item.text, &item.scene.sha256));
        }
        Ok(None)
    }
}

/// A scene that may say what the Story Bible does not know yet.
pub(crate) struct NewText {
    pub scene_id: Uuid,
    pub document_id: Uuid,
    /// Where the scene starts in its chapter.
    pub start: usize,
    pub text: String,
    /// The paragraphs that changed, from one, or none when the whole scene is new.
    pub paragraphs: Vec<usize>,
}

/// The scenes that changed since they were read, in the order told, with those of `lost`, whose
/// words told something that is gone. A project without any reading has only these: its Story
/// Bible does not come from the text.
pub(crate) fn new_texts(project: &Project, lost: &HashSet<Uuid>) -> Result<Vec<NewText>> {
    let texts = project.analyzed_texts()?;
    if texts.is_empty() && lost.is_empty() {
        return Ok(Vec::new());
    }
    let readings = Readings::new(project, false);
    let mut found = Vec::new();
    for item in super::scenes(project)? {
        let is_lost = lost.contains(&item.scene.id);
        if !is_lost && (texts.is_empty() || texts.contains(&item.scene.sha256)) {
            continue;
        }
        let changed = match readings.of(&item)? {
            Standing::Read(_) if !is_lost => continue,
            Standing::Read(_) => BTreeSet::new(),
            Standing::Partly(carried) => carried.changed,
            Standing::Unread => BTreeSet::new(),
        };
        let start = item.scene.byte_range.start;
        // The tools count every block of a scene, also those that hold no prose.
        let number = |index: usize| {
            let place = start + item.text.paragraphs[index].start;
            let mut blocks = item.scene.blocks.iter();
            blocks.position(|block| block.byte_range.start == place)
        };
        found.push(NewText {
            scene_id: item.scene.id,
            document_id: item.document_id,
            start,
            paragraphs: changed
                .into_iter()
                .filter_map(number)
                .map(|at| at + 1)
                .collect(),
            text: item.text.text,
        });
    }
    Ok(found)
}

/// What stays of a reading once the text has changed.
pub(super) struct Carried {
    /// What was found in the paragraphs that still say the same.
    pub(super) kept: SceneAnalysis,
    /// The paragraphs to read, by position.
    pub(super) changed: BTreeSet<usize>,
    /// The paragraphs shown around them.
    context: BTreeSet<usize>,
    /// Whether the changed paragraphs can say when the scene takes place.
    tells_time: bool,
}

/// None when so much changed that the whole scene has to be read.
fn carry(
    known: &SceneAnalysis,
    before: &SceneText,
    now: &SceneText,
    scene_sha256: &ContentHash,
) -> Option<Carried> {
    let old = before.keys();
    let new = now.keys();
    let pairs: HashMap<usize, usize> = aligned(&old, &new).into_iter().collect();
    let same: HashSet<usize> = pairs.values().copied().collect();
    let changed: BTreeSet<usize> = (0..new.len())
        .filter(|index| !same.contains(index))
        .collect();
    let words = |index: &usize| new[*index].len();
    let all: usize = (0..new.len()).map(|index| words(&index)).sum();
    if changed.iter().map(words).sum::<usize>() * 3 > all {
        return None;
    }

    let moved = |range: &ByteRange| {
        let mut paragraphs = before.paragraphs.iter();
        let place =
            paragraphs.position(|item| item.start <= range.start && range.end <= item.end)?;
        moved(
            (before, &before.paragraphs[place]),
            (now, &now.paragraphs[*pairs.get(&place)?]),
            range,
        )
    };
    let evidence: Vec<_> = known.events.iter().map(|it| moved(&it.evidence)).collect();
    let keep: Vec<_> = evidence.iter().map(Option::is_some).collect();
    let mut events = retain(&known.events, &keep);
    for (event, range) in events.iter_mut().zip(evidence.into_iter().flatten()) {
        event.evidence = range;
    }
    let traits: Vec<_> = known
        .traits
        .iter()
        .filter_map(|item| {
            let mut item = item.clone();
            item.evidence = moved(&item.evidence)?;
            Some(item)
        })
        .collect();
    let time = known.time.as_ref().and_then(|time| {
        Some(SceneTime {
            evidence: moved(&time.evidence)?,
            ..time.clone()
        })
    });
    let mut kept = SceneAnalysis {
        scene_sha256: scene_sha256.clone(),
        time,
        names: Vec::new(),
        events,
        traits,
        ..known.clone()
    };
    // A name goes when the scene no longer writes it, unless something found still needs it.
    for name in &known.names {
        let mut name = name.clone();
        name.evidence = now.first(&name.name);
        if name.evidence.is_some() || is_used(&kept, &name.name) {
            kept.names.push(name);
        }
    }
    let tells_time = kept.time.is_none()
        && (known.time.is_some() || changed.first().is_some_and(|first| *first < OPENING));

    let mut context = BTreeSet::new();
    for index in &changed {
        let mut shown = 0;
        for near in (0..*index).rev().take(MOST_BEFORE) {
            if shown >= WORDS_BEFORE {
                break;
            }
            shown += words(&near);
            context.insert(near);
        }
        context.extend(Some(index + 1).filter(|next| *next < new.len()));
    }
    context.retain(|index| !changed.contains(index));
    Some(Carried {
        kept,
        changed,
        context,
        tells_time,
    })
}

/// Whether a change or an event names it.
fn is_used(analysis: &SceneAnalysis, name: &str) -> bool {
    let key = name_key(name);
    let is = |other: &str| name_key(other) == key;
    analysis.traits.iter().any(|item| is(&item.subject))
        || analysis.events.iter().any(|event| {
            event.who.iter().any(|who| is(who))
                || event.changes.iter().any(|change| {
                    is(&change.subject)
                        || change.value.as_deref().is_some_and(is)
                        || change.believed_by.as_deref().is_some_and(is)
                })
        })
}

impl Carried {
    /// The paragraphs the model sees, under the numbers they have in the scene.
    pub(super) fn prompt(&self, scene: &SceneText, known: &[String]) -> String {
        let shown: Vec<_> = self.context.union(&self.changed).copied().collect();
        let mut words = HashSet::new();
        for index in &shown {
            let text = scene.paragraphs[*index]
                .slice(&scene.text)
                .unwrap_or_default();
            words.extend(capitals(text));
        }
        let mut names: Vec<String> = self.kept.names.iter().map(|it| it.name.clone()).collect();
        for name in known {
            // The text can write a part of a name, such as the family name alone.
            if !names.contains(name) && capitals(name).any(|word| words.contains(&word)) {
                names.push(name.clone());
            }
        }
        let is_context = |index: usize| !self.changed.contains(&index);
        let mut prompt = scene.lines(
            &names,
            shown.into_iter().map(|index| (index, is_context(index))),
        );
        // Said last, where a model that answers at once heeds it most.
        let numbers = self.changed.iter().map(|index| format!("[{}]", index + 1));
        let numbers = numbers.collect::<Vec<_>>().join(", ");
        let _ = writeln!(prompt, "\nReport only what these say: {numbers}");
        prompt
    }

    /// Joins what the changed paragraphs say to what the others said.
    pub(super) fn complete(mut self, found: Found, scene: &SceneText) -> SceneAnalysis {
        let is_read = |range: &ByteRange| {
            self.changed.iter().any(|index| {
                let paragraph = &scene.paragraphs[*index];
                paragraph.start <= range.start && range.end <= paragraph.end
            })
        };
        if self.tells_time {
            self.kept.time = found.time.filter(|time| is_read(&time.evidence));
        }
        let is_new = |event: &FoundEvent| {
            let mut kept = self.kept.events.iter();
            is_read(&event.evidence) && !kept.any(|other| same_text(&other.title, &event.title))
        };
        let keep: Vec<_> = found.events.iter().map(is_new).collect();
        let news = retain(&found.events, &keep);
        self.kept.events = joined(&self.kept.events, &news);
        for item in found.traits {
            let is_known = self.kept.traits.iter().any(|kept| {
                kept.kind == item.kind
                    && name_key(&kept.subject) == name_key(&item.subject)
                    && same_text(&kept.value, &item.value)
            });
            if is_read(&item.evidence) && !is_known {
                self.kept.traits.push(item);
            }
        }
        for name in found.names {
            let mut changed = self.changed.iter().map(|index| &scene.paragraphs[*index]);
            let is_written = changed.any(|range| scene.name_in(range, &name.name).is_some());
            let is_known = self.kept.names.iter().any(|kept| kept.name == name.name);
            if !is_known && (is_written || is_used(&self.kept, &name.name)) {
                self.kept.names.push(name);
            }
        }
        self.kept.dropped += found.dropped;
        self.kept
    }
}

/// The words of a text that start with a capital, which most names have.
fn capitals(text: &str) -> impl Iterator<Item = String> + '_ {
    folded_words(text).into_iter().filter_map(|word| {
        let written = &text[word.range];
        (written.starts_with(char::is_uppercase) && written.chars().count() > 2).then_some(word.key)
    })
}

impl SceneText {
    /// The words of each paragraph without case, accents or punctuation. A paragraph without a
    /// word is its own text.
    fn keys(&self) -> Vec<Vec<String>> {
        let text = |range: &ByteRange| range.slice(&self.text).unwrap_or_default();
        let keys = self.paragraphs.iter().map(|range| {
            let words: Vec<_> = folded_words(text(range))
                .into_iter()
                .map(|it| it.key)
                .collect();
            if words.is_empty() {
                vec![text(range).trim().to_owned()]
            } else {
                words
            }
        });
        keys.collect()
    }
}

/// The paragraphs both texts have, in the same order: the longest such list.
fn aligned(old: &[Vec<String>], new: &[Vec<String>]) -> Vec<(usize, usize)> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old_rest, new_rest) = (&old[start..], &new[start..]);
    let ends = old_rest.iter().rev().zip(new_rest.iter().rev());
    let end = ends.take_while(|(a, b)| a == b).count();
    let old_rest = &old_rest[..old_rest.len() - end];
    let new_rest = &new_rest[..new_rest.len() - end];
    let mut pairs: Vec<_> = (0..start).map(|index| (index, index)).collect();
    if old_rest.len().saturating_mul(new_rest.len()) <= MOST_COMPARED {
        let width = new_rest.len() + 1;
        // The most paragraphs in common from each pair of positions on.
        let mut common = vec![0_u32; (old_rest.len() + 1) * width];
        for a in (0..old_rest.len()).rev() {
            for b in (0..new_rest.len()).rev() {
                common[a * width + b] = if old_rest[a] == new_rest[b] {
                    common[(a + 1) * width + b + 1] + 1
                } else {
                    common[(a + 1) * width + b].max(common[a * width + b + 1])
                };
            }
        }
        let (mut a, mut b) = (0, 0);
        while a < old_rest.len() && b < new_rest.len() {
            if old_rest[a] == new_rest[b] {
                pairs.push((start + a, start + b));
                (a, b) = (a + 1, b + 1);
            } else if common[(a + 1) * width + b] >= common[a * width + b + 1] {
                a += 1;
            } else {
                b += 1;
            }
        }
    }
    pairs.extend(
        (1..=end)
            .rev()
            .map(|back| (old.len() - back, new.len() - back)),
    );
    pairs
}

/// Where a passage is now, given its paragraph in both texts. They have the same words.
fn moved(
    (before, old): (&SceneText, &ByteRange),
    (now, new): (&SceneText, &ByteRange),
    range: &ByteRange,
) -> Option<ByteRange> {
    let (old_text, new_text) = (old.slice(&before.text)?, new.slice(&now.text)?);
    let (start, end) = (range.start - old.start, range.end - old.start);
    if old_text == new_text {
        return Some(ByteRange {
            start: new.start + start,
            end: new.start + end,
        });
    }
    let words = folded_words(old_text);
    let first = words.iter().position(|word| word.range.end > start)?;
    let last = words.iter().rposition(|word| word.range.start < end)?;
    let words = folded_words(new_text);
    (first <= last).then_some(())?;
    Some(ByteRange {
        start: new.start + words.get(first)?.range.start,
        end: new.start + words.get(last)?.range.end,
    })
}

/// The events to keep. One that came after an event left out comes after what that one followed.
fn retain(events: &[FoundEvent], keep: &[bool]) -> Vec<FoundEvent> {
    let mut places = vec![None; events.len()];
    for (place, index) in (0..events.len()).filter(|index| keep[*index]).enumerate() {
        places[index] = Some(place);
    }
    let kept = events.iter().zip(keep).filter(|(_, keep)| **keep);
    kept.map(|(event, _)| {
        let mut after = Vec::new();
        let mut seen = HashSet::new();
        let mut open = event.after.clone();
        open.reverse();
        while let Some(other) = open.pop() {
            if other >= events.len() || !seen.insert(other) {
                continue;
            }
            match places[other] {
                Some(place) => after.push(place),
                None => open.extend(&events[other].after),
            }
        }
        FoundEvent {
            after,
            ..event.clone()
        }
    })
    .collect()
}

/// Puts each new event where the scene tells it. The model did not see the events around it, so
/// it takes its place between them unless it was said to follow another one.
fn joined(kept: &[FoundEvent], news: &[FoundEvent]) -> Vec<FoundEvent> {
    let offset = kept.len();
    let all: Vec<_> = kept.iter().chain(news).cloned().collect();
    let mut order: Vec<usize> = (0..offset).collect();
    for new in offset..all.len() {
        let start = all[new].evidence.start;
        let before = order
            .iter()
            .rposition(|other| all[*other].evidence.start <= start);
        order.insert(before.map_or(0, |before| before + 1), new);
    }
    let mut places = vec![0; all.len()];
    for (place, index) in order.iter().enumerate() {
        places[*index] = place;
    }
    let mut events: Vec<_> = order
        .iter()
        .map(|index| {
            let mut event = all[*index].clone();
            let base = if *index < offset { 0 } else { offset };
            for other in &mut event.after {
                *other = places[base + *other];
            }
            event
        })
        .collect();
    for (place, index) in order.iter().enumerate() {
        if *index < offset || events[place].recalled {
            continue;
        }
        let told = |place: &usize| !events[*place].recalled;
        let previous = (0..place).rev().find(told);
        let next = (place + 1..events.len()).find(|next| order[*next] < offset && told(next));
        if let Some(next) = next {
            let follows = &events[next].after;
            let is_next = match previous {
                Some(previous) => follows.contains(&previous),
                None => follows.is_empty(),
            };
            if is_next && !comes_after(&events, place, next) {
                events[next].after.push(place);
            }
        }
        if let Some(previous) = previous.filter(|_| events[place].after.is_empty())
            && !comes_after(&events, previous, place)
        {
            events[place].after.push(previous);
        }
    }
    events
}

#[cfg(test)]
mod tests;
