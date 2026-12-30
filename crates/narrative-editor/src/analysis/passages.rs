//! Finds the words of a scene that show a sentence of a page.
//!
//! A note can tell several facts and has one quote, so a sentence written from it can rest on a
//! paragraph next to the one that tells it. The words that a sentence and a paragraph share say
//! which paragraph that is, without asking a model. The passages of the notes stay in the file.
//! Only what is shown changes, so the pages already written gain from it too.

use super::review::words;
use crate::Result;
use narrative_core::{ByteRange, SourceRef};
use narrative_project::{BlockKind, FrozenChapter, Project};
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

/// Words this short tell nothing of what a sentence is about. The others are compared by their
/// first letters, since a text on a book seldom has the endings the book uses.
const SHORT: usize = 3;
const STEM: usize = 5;
/// The share of a sentence that a paragraph has to tell, and how much more than the passage of
/// the note. Tried on the 1,083 passages of 50 pages on a French novel.
const TOLD: f64 = 0.4;
const MORE: f64 = 0.2;
/// The words it takes to recognise a paragraph.
const FEWEST: usize = 3;
/// The share from which the passage of the note is shown too, alone or beside the other one.
const STILL: f64 = 0.12;
const BESIDE: f64 = 0.08;
/// A shorter piece of a paragraph goes with the next one.
const PIECE: usize = 40;

struct Paragraph {
    source: SourceRef,
    /// A title announces what the scene tells, and shows nothing.
    is_title: bool,
    stems: HashSet<String>,
}

struct Chapter {
    text: String,
    scenes: Vec<Vec<Paragraph>>,
}

/// The chapters that some sentences cite.
#[derive(Default)]
pub(crate) struct Passages {
    chapters: HashMap<Uuid, Chapter>,
    /// Those asked for, also when they could not be read.
    known: HashSet<Uuid>,
}

impl Passages {
    pub(crate) fn new<'a>(
        project: &Project,
        noted: impl Iterator<Item = &'a SourceRef>,
    ) -> Result<Self> {
        let mut passages = Self::default();
        passages.add(project, noted)?;
        Ok(passages)
    }

    /// A chapter that cannot be read now is left out: its passages stay those of the notes.
    pub(crate) fn add<'a>(
        &mut self,
        project: &Project,
        noted: impl Iterator<Item = &'a SourceRef>,
    ) -> Result<()> {
        let cited = noted.map(|source| source.document_id);
        let cited: HashSet<_> = cited.filter(|id| !self.known.contains(id)).collect();
        if cited.is_empty() {
            return Ok(());
        }
        let chapters = project.readable_chapters(&cited)?.into_iter();
        let read = |chapter: FrozenChapter| {
            let id = chapter.chapter().document_id;
            let revision = chapter.revision();
            let scenes = revision.scenes.iter().map(|scene| {
                let blocks = scene.blocks.iter().filter_map(|block| {
                    let text = block.byte_range.slice(chapter.source())?;
                    Some(Paragraph {
                        source: revision.source_ref(id, block),
                        is_title: block.kind == BlockKind::Heading,
                        stems: stems(text),
                    })
                });
                blocks.collect()
            });
            let read = Chapter {
                scenes: scenes.collect(),
                text: chapter.source().to_owned(),
            };
            (id, read)
        };
        self.chapters.extend(chapters.map(read));
        self.known.extend(cited);
        Ok(())
    }

    /// The passages that show a sentence, from the current ones of its notes.
    pub(crate) fn behind(&self, sentence: &str, noted: &[SourceRef]) -> Vec<SourceRef> {
        let mut shown: Vec<SourceRef> = Vec::new();
        let mut read = HashSet::new();
        for source in noted {
            let place = self.chapters.get(&source.document_id).and_then(|chapter| {
                let mut scenes = chapter.scenes.iter();
                let scene = scenes.position(|scene| scene.iter().any(|it| holds(it, source)))?;
                Some((chapter, scene))
            });
            let found = match place {
                Some((_, scene)) if !read.insert((source.document_id, scene)) => continue,
                Some((chapter, scene)) => {
                    let scene = &chapter.scenes[scene];
                    let within = |source: &&SourceRef| scene.iter().any(|it| holds(it, source));
                    let noted: Vec<_> = noted.iter().filter(within).collect();
                    pointed(&chapter.text, scene, sentence, &noted)
                }
                None => vec![source.clone()],
            };
            for source in found {
                if !shown.contains(&source) {
                    shown.push(source);
                }
            }
        }
        shown
    }
}

fn holds(paragraph: &Paragraph, source: &SourceRef) -> bool {
    let range = paragraph.source.byte_range;
    paragraph.source.document_id == source.document_id
        && (range.start..range.end).contains(&source.byte_range.start)
}

fn stems(text: &str) -> HashSet<String> {
    let text = words(text);
    let telling = text.split(' ').filter(|word| {
        word.chars().count() > SHORT || word.contains(|letter: char| letter.is_numeric())
    });
    telling
        .map(|word| word.chars().take(STEM).collect())
        .collect()
}

/// The passages of one scene behind a sentence: those of its notes, unless another paragraph
/// clearly tells more of it.
fn pointed(
    text: &str,
    scene: &[Paragraph],
    sentence: &str,
    noted: &[&SourceRef],
) -> Vec<SourceRef> {
    let kept = || noted.iter().map(|source| (*source).clone()).collect();
    let weights = weights(scene, sentence);
    let total: f64 = weights.values().sum();
    if total <= 0.0 {
        return kept();
    }
    let share = |stems: &mut dyn Iterator<Item = &String>| {
        stems.filter_map(|stem| weights.get(stem)).sum::<f64>() / total
    };
    let told = |paragraph: &Paragraph| share(&mut paragraph.stems.iter());
    let is_noted = |paragraph: &Paragraph| noted.iter().any(|source| holds(paragraph, source));
    let before = scene.iter().filter(|it| is_noted(it)).map(told);
    let before = before.fold(0.0, f64::max);
    // The first of two that tell as much.
    let best = scene.iter().rev().filter(|it| !it.is_title);
    let Some(best) = best.max_by(|left, right| told(left).total_cmp(&told(right))) else {
        return kept();
    };
    let shared = best.stems.iter().filter(|it| weights.contains_key(*it));
    if is_noted(best) || told(best) < TOLD || told(best) - before < MORE || shared.count() < FEWEST
    {
        return kept();
    }
    let still = |source: &&&SourceRef| {
        let paragraph = scene.iter().find(|it| holds(it, source));
        paragraph.is_some_and(|it| {
            told(it) >= STILL || share(&mut it.stems.difference(&best.stems)) >= BESIDE
        })
    };
    let mut shown: Vec<_> = noted.iter().filter(still).map(|it| (*it).clone()).collect();
    let mut source = best.source.clone();
    if let Some(range) = telling_piece(text, best.source.byte_range, &weights) {
        source.byte_range = range;
    }
    shown.push(source);
    shown.sort_by_key(|source| source.byte_range.start);
    shown
}

/// What each word of a sentence tells: more when few paragraphs of the scene have it.
#[expect(clippy::cast_precision_loss)]
fn weights(scene: &[Paragraph], sentence: &str) -> HashMap<String, f64> {
    let count = scene.iter().filter(|it| !it.is_title).count() as f64;
    let weigh = |stem: String| {
        let having = scene
            .iter()
            .filter(|it| !it.is_title && it.stems.contains(&stem))
            .count() as f64;
        (stem, ((count + 1.0) / (having + 1.0)).ln())
    };
    stems(sentence).into_iter().map(weigh).collect()
}

/// The sentence of a paragraph that tells the most, so that a preview shows it and not a page.
fn telling_piece(
    text: &str,
    paragraph: ByteRange,
    weights: &HashMap<String, f64>,
) -> Option<ByteRange> {
    let inside = paragraph.slice(text)?;
    let mut pieces: Vec<ByteRange> = Vec::new();
    let mut start = 0;
    for (at, piece) in inside.split_sentence_bound_indices() {
        let end = at + piece.len();
        let so_far = inside[start..end].trim();
        // "Mr. Fogg" is not the end of a sentence.
        let last = so_far.rsplit(char::is_whitespace).next();
        let is_abbreviation =
            last.is_some_and(|word| word.ends_with('.') && word.chars().count() <= SHORT + 1);
        if end < inside.len() && (is_abbreviation || so_far.chars().count() < PIECE) {
            continue;
        }
        if !so_far.is_empty() {
            let from = paragraph.start + start + inside[start..end].find(so_far)?;
            pieces.push(ByteRange {
                start: from,
                end: from + so_far.len(),
            });
        }
        start = end;
    }
    let told = |range: &ByteRange| {
        let stems = range.slice(text).map(stems).unwrap_or_default();
        let shared = stems.iter().filter_map(|stem| weights.get(stem));
        shared.sum::<f64>()
    };
    let scored = pieces.into_iter().rev().map(|piece| (told(&piece), piece));
    let best = scored.max_by(|(left, _), (right, _)| left.total_cmp(right));
    best.map(|(_, piece)| piece)
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_core::ContentHash;

    const SCENE: &str = "# Nora offers sixty thousand for the coal\n\n\
        The captain came up on deck, red with anger, and asked what was burning.\n\n\
        Mr. Vale waited. \"Stoke the furnaces until the coal is spent,\" said Nora to the engineer.\n\n\
        \"Here are sixty thousand,\" said Nora.\n\n\
        The captain counted the notes twice and forgot that he had been locked in.";

    fn scene() -> Vec<Paragraph> {
        let mut start = 0;
        let paragraphs = SCENE.split("\n\n").map(|text| {
            let range = ByteRange {
                start,
                end: start + text.len(),
            };
            start = range.end + 2;
            Paragraph {
                source: source(range),
                is_title: text.starts_with('#'),
                stems: stems(text),
            }
        });
        paragraphs.collect()
    }

    fn source(byte_range: ByteRange) -> SourceRef {
        SourceRef {
            document_id: Uuid::nil(),
            revision_id: Uuid::nil(),
            revision_sha256: ContentHash::of(SCENE.as_bytes()),
            block_id: Uuid::nil(),
            byte_range,
        }
    }

    /// The words shown for a sentence whose note quotes `noted`.
    fn shown(sentence: &str, noted: &str) -> Vec<&'static str> {
        let start = SCENE.find(noted).unwrap();
        let noted = source(ByteRange {
            start,
            end: start + noted.len(),
        });
        let found = pointed(SCENE, &scene(), sentence, &[&noted]);
        let words = found.iter().map(|it| it.byte_range.slice(SCENE).unwrap());
        words.collect()
    }

    #[test]
    fn a_sentence_leads_to_the_paragraph_that_tells_it() {
        // The note told both facts and quoted the second one.
        let paid = "Here are sixty thousand";
        assert_eq!(
            shown("Nora has the furnaces stoked until no coal is spent.", paid),
            [
                "Mr. Vale waited. \"Stoke the furnaces until the coal is spent,\" said Nora to the engineer."
            ]
        );
        // The note was right: neither its title nor a paragraph with a word more counts.
        assert_eq!(shown("Nora offers sixty thousand.", paid), [paid]);
        // Nothing tells it clearly.
        assert_eq!(shown("She pays without a word.", paid), [paid]);
    }

    #[test]
    fn a_sentence_can_rest_on_two_paragraphs() {
        let red = "red with anger";
        assert_eq!(
            shown(
                "The captain, red with anger, counted the notes twice and forgot.",
                red
            ),
            [
                red,
                "The captain counted the notes twice and forgot that he had been locked in."
            ]
        );
    }
}
