//! Chooses which chapters of a book a request gets, and in what order. It reads nothing: whoever
//! calls it has the texts, and has already left out what the request may not see.

use crate::options::Treatment;
use narrative_project::{TermWord, folded_words};
use narrative_providers::{EvidenceRole, RequestEvidence};
use std::collections::{BTreeMap, BTreeSet};

/// Words shorter than this carry too little to rank chapters by.
pub const MIN_TERM_CHARS: usize = 3;
/// Bytes the paragraphs of a chapter left out may take in a request.
const PASSAGE_BYTES: usize = 2_400;

/// A chapter a request may get.
pub struct Offer {
    pub recorded_at_unix_ms: u64,
    /// Its number in the book.
    pub ordinal: usize,
    pub text: String,
    /// The summary of this very text, where there is one.
    pub summary: Option<String>,
    /// The last scene the text goes to, when it does not go to the end.
    pub until_scene: Option<usize>,
    /// Needed only to supply a paragraph of a chapter left out.
    pub paragraphs: Vec<Paragraph>,
}

/// A paragraph as the tools number it.
pub struct Paragraph {
    pub scene: usize,
    pub paragraph: usize,
    pub text: String,
}

/// The chapters of the book a request supplies whole, and the note that
/// tells the model which, placed before the task's question.
pub struct Supply {
    pub chapters: Vec<RequestEvidence>,
    pub note: RequestEvidence,
    /// What the best chapter left out says, when an experiment supplies it.
    pub passage: Option<Passage>,
    /// Every chapter of the book is supplied.
    pub whole: bool,
    /// Each supplied chapter's number and text.
    sources: Vec<(usize, String)>,
    /// The supplied chapters' numbers, in book order.
    pub ordinals: Vec<usize>,
    /// The chapters supplied as their summary, in book order.
    pub summarized: Vec<usize>,
    merge: bool,
}

/// Paragraphs of a chapter left out, or its number alone.
#[derive(Clone)]
pub struct Passage {
    pub ordinal: usize,
    pub evidence: RequestEvidence,
}

impl Supply {
    /// What comes after the chapters: it changes from one request to the next.
    pub fn tail(&self) -> impl Iterator<Item = &RequestEvidence> {
        [&self.note]
            .into_iter()
            .chain(self.passage.as_ref().map(|passage| &passage.evidence))
    }

    /// The task's evidence with a passage that is a supplied chapter in
    /// full replaced by a reference to it, so the chapter is sent once.
    pub fn refer(&self, evidence: &[RequestEvidence]) -> Vec<RequestEvidence> {
        evidence.iter().map(|item| self.referred(item)).collect()
    }

    fn referred(&self, item: &RequestEvidence) -> RequestEvidence {
        let text = item.text.trim();
        let chapter = match item.role {
            EvidenceRole::Selection => self
                .sources
                .iter()
                .find(|(_, chapter)| chapter.trim() == text),
            _ => None,
        };
        if let Some((ordinal, _)) = chapter {
            return RequestEvidence {
                role: EvidenceRole::Selection,
                text: format!(
                    "The passage is chapter {ordinal} in full, as supplied in the first message."
                ),
            };
        }
        if self.merge && matches!(item.role, EvidenceRole::SupportingExcerpt) && !text.is_empty() {
            let end = self
                .sources
                .iter()
                .find(|(_, chapter)| chapter.trim_end().ends_with(text));
            if let Some((ordinal, _)) = end {
                let first: String = text.chars().take(60).collect();
                return RequestEvidence {
                    role: EvidenceRole::SupportingExcerpt,
                    text: format!(
                        "The excerpt is the end of chapter {ordinal}, as supplied in the first message, from “{first}” on."
                    ),
                };
            }
        }
        item.clone()
    }
}

/// What a request is about, to rank the chapters it may get whole.
pub struct Relevance<'a> {
    /// The chapter the task works on, by number: always ranked first.
    pub anchor: Option<usize>,
    /// The words of the question, instruction or brief, with the other names of who is in it.
    pub query: &'a [String],
    /// The passage under work, whose words count half as much as the
    /// query's.
    pub passage: &'a str,
    /// Between 0 and 1: how much nearness to the anchor counts against
    /// shared words. Chapters just before the anchor are nearest.
    pub nearness: f64,
}

impl Relevance<'_> {
    /// One score per chapter, in book order: the anchor 2, others between
    /// 0 and 1. Shared words are weighed as BM25 weighs them, so a rare
    /// name counts far more than a word every chapter uses. The query and
    /// the passage are scored apart, each against its best chapter, so a
    /// long passage cannot drown a short question.
    fn scores(&self, offers: &[Offer], texts: &[&str]) -> Vec<f64> {
        let words = texts
            .iter()
            .map(|text| folded_words(text))
            .collect::<Vec<_>>();
        let passage = folded_words(self.passage)
            .into_iter()
            .map(|word| word.key)
            .filter(|key| key.chars().count() >= MIN_TERM_CHARS && !self.query.contains(key))
            .collect::<Vec<_>>();
        let by_query = self.normalized(offers, bm25(&words, self.query));
        let by_passage = self.normalized(offers, bm25(&words, &passage));
        let shared = match (
            by_query.iter().any(|score| *score > 0.0),
            passage.is_empty(),
        ) {
            (true, false) => by_query
                .iter()
                .zip(&by_passage)
                .map(|(query, passage)| (2.0 * query + passage) / 3.0)
                .collect(),
            (true, true) => by_query,
            (false, _) => by_passage,
        };
        shared
            .iter()
            .enumerate()
            .map(|(index, shared)| {
                let ordinal = offers[index].ordinal;
                let near = match self.anchor {
                    Some(anchor) if ordinal == anchor => return 2.0,
                    Some(anchor) if ordinal < anchor => 0.5f64.powi((anchor - ordinal - 1) as i32),
                    Some(anchor) => 0.5f64.powi((ordinal - anchor) as i32 + 1),
                    None => 0.0,
                };
                self.nearness * near + (1.0 - self.nearness) * shared
            })
            .collect()
    }

    /// Scores divided by the best one outside the anchor.
    fn normalized(&self, offers: &[Offer], scores: Vec<f64>) -> Vec<f64> {
        let highest = scores
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(offers[*index].ordinal) != self.anchor)
            .map(|(_, score)| *score)
            .fold(0.0, f64::max);
        scores
            .into_iter()
            .map(|score| if highest > 0.0 { score / highest } else { 0.0 })
            .collect()
    }
}

/// The BM25 score of every text for a set of terms.
pub(crate) fn bm25(texts: &[Vec<TermWord>], terms: &[String]) -> Vec<f64> {
    let terms = terms.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let frequencies = texts
        .iter()
        .map(|words| {
            let mut counts = BTreeMap::<&str, f64>::new();
            for word in words {
                if let Some(term) = terms.get(word.key.as_str()) {
                    *counts.entry(*term).or_default() += 1.0;
                }
            }
            counts
        })
        .collect::<Vec<_>>();
    let mut found = BTreeMap::<&str, f64>::new();
    for counts in &frequencies {
        for term in counts.keys() {
            *found.entry(*term).or_default() += 1.0;
        }
    }
    let count = texts.len() as f64;
    let average = (texts.iter().map(Vec::len).sum::<usize>() as f64 / count.max(1.0)).max(1.0);
    let (k1, b) = (1.2, 0.75);
    frequencies
        .iter()
        .zip(texts)
        .map(|(counts, words)| {
            let length = words.len() as f64;
            counts
                .iter()
                .map(|(term, frequency)| {
                    let found = found[term];
                    let rarity = (1.0 + (count - found + 0.5) / (found + 0.5)).ln();
                    rarity * frequency * (k1 + 1.0)
                        / (frequency + k1 * (1.0 - b + b * length / average))
                })
                .sum::<f64>()
        })
        .collect()
}

/// Supplies as much of the book as fits, choosing the chapters most likely
/// to serve the request: the anchor, then by relevance, each kept when
/// `fits` still accepts the supply with it. The chapters left out are
/// supplied as their summaries where the current text has one, and those
/// summaries count in the ranking with the chapter's own words. Chapters
/// and then summaries are sent in the order of their latest revision,
/// oldest first, so an edit only invalidates the cached prompt from the
/// chapter it changed onward. Each entry starts with the chapter's number
/// in the book. `None` when nothing fits.
pub fn supply<E>(
    offers: &[Offer],
    relevance: &Relevance<'_>,
    treatments: &[Treatment],
    mut fits: impl FnMut(&Supply) -> Result<bool, E>,
) -> Result<Option<Supply>, E> {
    if offers.is_empty() {
        return Ok(None);
    }
    let has = |treatment| treatments.contains(&treatment);
    // Oldest revision first, as the cache wants.
    let mut stable = (0..offers.len()).collect::<Vec<_>>();
    stable.sort_by_key(|index| {
        let offer = &offers[*index];
        let is_last = has(Treatment::AnchorLast) && Some(offer.ordinal) == relevance.anchor;
        (is_last, offer.recorded_at_unix_ms, offer.ordinal)
    });
    let build = |chosen: &[usize], summarize: bool, passage: Option<Passage>| {
        let every = || stable.iter().map(|index| (index, &offers[*index]));
        let taken = every()
            .filter(|(index, _)| chosen.contains(index))
            .map(|(_, offer)| offer)
            .collect::<Vec<_>>();
        let summaries = every()
            .filter(|(index, _)| summarize && !chosen.contains(index))
            .filter_map(|(_, offer)| Some((offer.ordinal, offer.summary.as_deref()?)))
            .collect::<Vec<_>>();
        let sorted = |mut ordinals: Vec<usize>| {
            ordinals.sort_unstable();
            ordinals
        };
        let ordinals = sorted(taken.iter().map(|offer| offer.ordinal).collect());
        let summarized = sorted(summaries.iter().map(|(ordinal, _)| *ordinal).collect());
        let manuscript = |text| RequestEvidence {
            role: EvidenceRole::Manuscript,
            text,
        };
        let cut = offers
            .iter()
            .find_map(|offer| Some((offer.ordinal, offer.until_scene?)));
        Supply {
            chapters: taken
                .iter()
                .map(|offer| manuscript(format!("Chapter {}\n\n{}", offer.ordinal, offer.text)))
                .chain(summaries.iter().map(|(ordinal, summary)| {
                    manuscript(format!("Summary of chapter {ordinal}\n\n{summary}"))
                }))
                .collect(),
            note: RequestEvidence {
                role: EvidenceRole::AuthorInstruction,
                text: note(&ordinals, &summarized, offers.len(), cut),
            },
            passage,
            whole: taken.len() == offers.len(),
            sources: taken
                .iter()
                .map(|offer| (offer.ordinal, offer.text.clone()))
                .collect(),
            ordinals,
            summarized,
            merge: has(Treatment::MergeOverlaps),
        }
    };
    let every = (0..offers.len()).collect::<Vec<_>>();
    let whole = build(&every, false, None);
    if fits(&whole)? {
        return Ok(Some(whole));
    }
    // The summaries go in only if they fit on their own.
    let summarize =
        offers.iter().any(|offer| offer.summary.is_some()) && fits(&build(&[], true, None))?;
    let texts = offers
        .iter()
        .map(|offer| match &offer.summary {
            Some(summary) => format!("{}\n\n{summary}", offer.text),
            None => offer.text.clone(),
        })
        .collect::<Vec<_>>();
    let texts = texts.iter().map(String::as_str).collect::<Vec<_>>();
    let scores = relevance.scores(offers, &texts);
    let value = |index: usize| {
        let is_anchor = Some(offers[index].ordinal) == relevance.anchor;
        if has(Treatment::PackByValue) && !is_anchor {
            scores[index] / offers[index].text.len().max(1) as f64
        } else {
            scores[index]
        }
    };
    // Highest first; ties go to the more stable chapter.
    let mut ranked = every;
    ranked.sort_by(|left, right| {
        value(*right)
            .total_cmp(&value(*left))
            .then_with(|| {
                offers[*left]
                    .recorded_at_unix_ms
                    .cmp(&offers[*right].recorded_at_unix_ms)
            })
            .then_with(|| left.cmp(right))
    });
    let mut chosen = Vec::new();
    for index in &ranked {
        chosen.push(*index);
        if !fits(&build(&chosen, summarize, None))? {
            chosen.pop();
        }
    }
    let left_out = ranked
        .into_iter()
        .filter(|index| !chosen.contains(index) && scores[*index] > 0.0)
        .collect::<Vec<_>>();
    let passage = passage(offers, &left_out, relevance.query, treatments);
    if passage.is_some() {
        let supply = build(&chosen, summarize, passage);
        if fits(&supply)? {
            return Ok(Some(supply));
        }
    }
    Ok((!chosen.is_empty() || summarize).then(|| build(&chosen, summarize, None)))
}

/// What an experiment supplies of the chapters left out, given best first.
fn passage(
    offers: &[Offer],
    left_out: &[usize],
    query: &[String],
    treatments: &[Treatment],
) -> Option<Passage> {
    let around = match treatments {
        _ if treatments.contains(&Treatment::BestPassage) => 1,
        _ if treatments.contains(&Treatment::BestParagraph) => 0,
        _ if treatments.contains(&Treatment::PointToChapter) => {
            let ordinal = offers[*left_out.first()?].ordinal;
            return Some(Passage {
                ordinal,
                evidence: RequestEvidence {
                    role: EvidenceRole::AuthorInstruction,
                    text: format!(
                        "Of the chapters not supplied, chapter {ordinal} shares the most with this request: look there first."
                    ),
                },
            });
        }
        _ => return None,
    };
    let rows = left_out
        .iter()
        .flat_map(|index| (0..offers[*index].paragraphs.len()).map(move |at| (*index, at)))
        .collect::<Vec<_>>();
    let words = rows
        .iter()
        .map(|(index, at)| folded_words(&offers[*index].paragraphs[*at].text))
        .collect::<Vec<_>>();
    let scores = bm25(&words, query);
    // The first of the best, so that the same request always gets the same passage.
    let best = (0..rows.len())
        .filter(|row| scores[*row] > 0.0)
        .reduce(|best, row| {
            if scores[row] > scores[best] {
                row
            } else {
                best
            }
        })?;
    let (index, at) = rows[best];
    let offer = &offers[index];
    let scene = offer.paragraphs[at].scene;
    let mut kept = vec![at];
    let mut size = offer.paragraphs[at].text.len();
    if size > PASSAGE_BYTES {
        return None;
    }
    for near in (1..=around)
        .flat_map(|step| [at.checked_sub(step), Some(at + step)])
        .flatten()
    {
        let Some(paragraph) = offer.paragraphs.get(near) else {
            continue;
        };
        if paragraph.scene == scene && size + paragraph.text.len() <= PASSAGE_BYTES {
            size += paragraph.text.len();
            kept.push(near);
        }
    }
    kept.sort_unstable();
    let lines = kept
        .iter()
        .map(|at| &offer.paragraphs[*at])
        .map(|row| {
            format!(
                "[{}.{}, paragraph {}] {}",
                offer.ordinal, row.scene, row.paragraph, row.text
            )
        })
        .collect::<Vec<_>>();
    Some(Passage {
        ordinal: offer.ordinal,
        evidence: RequestEvidence {
            role: EvidenceRole::SupportingExcerpt,
            text: format!(
                "From chapter {}, which is not supplied whole:\n\n{}",
                offer.ordinal,
                lines.join("\n\n")
            ),
        },
    })
}

fn note(
    whole: &[usize],
    summarized: &[usize],
    total: usize,
    cut: Option<(usize, usize)>,
) -> String {
    const ORDER: &str =
        "numbered as the tools number them; the chapters that changed least come first.";
    let limit = cut.map_or(String::new(), |(chapter, scene)| {
        format!(
            " The author has kept this request to what comes before the end of scene {scene} of chapter {chapter}: that is the book here, and nothing after it is available."
        )
    });
    if whole.len() == total {
        return format!(
            "The whole book is supplied in the first message, one entry per chapter, {ORDER} Work from it directly. Call tools only to count exactly, to list every mention of a name, or to check a detail you are unsure of.{limit}"
        );
    }
    let list = |ordinals: &[usize], one: &str, many: &str| match ordinals {
        [single] => format!("{one} {single}"),
        [rest @ .., last] => format!(
            "{many} {} and {last}",
            rest.iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        [] => String::new(),
    };
    let mut note = if whole.is_empty() {
        format!("No chapter of the book's {total} is supplied whole.")
    } else {
        let verb = if whole.len() == 1 { "is" } else { "are" };
        format!(
            "{} of the book's {total} {verb} supplied whole in the first message, {ORDER}",
            list(whole, "Chapter", "Chapters")
        )
    };
    if !summarized.is_empty() {
        note.push_str(&format!(
            " {} {}. A model wrote each summary from its chapter: they tell where to look, not the exact wording, numbers or every mention.",
            if whole.is_empty() {
                "The first message supplies the summaries of"
            } else {
                "Summaries follow for"
            },
            list(summarized, "chapter", "chapters")
        ));
    }
    note.push_str(if whole.is_empty() {
        " Use the tools to read, search and count in the chapters."
    } else {
        " Work from the chapters supplied directly, and use the tools for the other chapters: to search them, count exactly, list every mention of a name, or check a detail."
    });
    note + &limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Infallible;

    fn offer(ordinal: usize, recorded: u64, text: &str) -> Offer {
        Offer {
            recorded_at_unix_ms: recorded,
            ordinal,
            text: text.into(),
            summary: None,
            until_scene: None,
            paragraphs: text
                .split("\n\n")
                .enumerate()
                .map(|(index, text)| Paragraph {
                    scene: 1,
                    paragraph: index + 1,
                    text: text.into(),
                })
                .collect(),
        }
    }

    fn book() -> Vec<Offer> {
        vec![
            offer(
                1,
                40,
                "Mina confie le sceau de cuivre à Jo.\n\nLe vent tourne.",
            ),
            offer(
                2,
                10,
                "Le greffier range trois registres.\n\nLe coffre reste fermé.\n\nIl pleut.",
            ),
            offer(3, 30, "Iris lit une lettre au phare."),
        ]
    }

    fn supplied(
        offers: &[Offer],
        anchor: usize,
        query: &[&str],
        treatments: &[Treatment],
        most: usize,
    ) -> Supply {
        let query = query
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>();
        let relevance = Relevance {
            anchor: Some(anchor),
            query: &query,
            passage: "",
            nearness: 0.5,
        };
        let fits = |supply: &Supply| Ok::<_, Infallible>(supply.ordinals.len() <= most);
        supply(offers, &relevance, treatments, fits)
            .unwrap()
            .unwrap()
    }

    fn texts(supply: &Supply) -> Vec<&str> {
        supply.chapters.iter().map(|item| &item.text[..9]).collect()
    }

    #[test]
    fn a_book_that_fits_goes_whole_oldest_text_first() {
        let supply = supplied(&book(), 1, &["sceau"], &[], 3);
        assert!(supply.whole && supply.passage.is_none());
        assert_eq!(texts(&supply), ["Chapter 2", "Chapter 3", "Chapter 1"]);
        let last = supplied(&book(), 2, &[], &[Treatment::AnchorLast], 3);
        assert_eq!(texts(&last), ["Chapter 3", "Chapter 1", "Chapter 2"]);
    }

    #[test]
    fn what_is_left_out_is_supplied_only_by_its_experiment() {
        let offers = book();
        let query = ["coffre"];
        assert!(supplied(&offers, 3, &query, &[], 1).passage.is_none());
        let text = |treatment| {
            let supply = supplied(&offers, 3, &query, &[treatment], 1);
            assert_eq!(supply.ordinals, [3]);
            let passage = supply.passage.expect("a passage");
            assert_eq!(passage.ordinal, 2);
            passage.evidence.text
        };
        assert!(text(Treatment::PointToChapter).contains("chapter 2"));
        let one = text(Treatment::BestParagraph);
        assert!(one.contains("[2.1, paragraph 2] Le coffre") && !one.contains("registres"));
        let near = text(Treatment::BestPassage);
        assert!(near.contains("registres") && near.contains("Il pleut"));
        // Nothing shares a word with the request: nothing is guessed.
        let none = supplied(&offers, 3, &["dragon"], &[Treatment::BestParagraph], 1);
        assert!(none.passage.is_none());
    }

    #[test]
    fn a_smaller_chapter_that_says_as_much_is_packed_first() {
        let long = format!("Le sceau.\n\n{}", "Rien de plus. ".repeat(400));
        let offers = [
            offer(1, 1, "Début."),
            offer(2, 2, &long),
            offer(3, 3, "Le sceau brille."),
        ];
        let packed = supplied(&offers, 1, &["sceau"], &[Treatment::PackByValue], 2);
        assert_eq!(packed.ordinals, [1, 3]);
    }

    #[test]
    fn an_excerpt_the_chapter_already_has_goes_once_only_in_the_experiment() {
        let offers = book();
        let excerpt = RequestEvidence {
            role: EvidenceRole::SupportingExcerpt,
            text: "Le vent tourne.".into(),
        };
        let kept = supplied(&offers, 1, &[], &[], 3).refer(std::slice::from_ref(&excerpt));
        assert_eq!(kept[0].text, excerpt.text);
        let merged = supplied(&offers, 1, &[], &[Treatment::MergeOverlaps], 3).refer(&[excerpt]);
        assert!(merged[0].text.contains("end of chapter 1"));
    }

    #[test]
    fn the_note_says_which_chapters_are_supplied() {
        assert!(note(&[1, 2, 3], &[], 3, None).starts_with("The whole book is supplied"));
        assert!(note(&[2], &[], 5, None).starts_with("Chapter 2 of the book's 5 is"));
        let some = note(&[1, 3, 4], &[], 6, None);
        assert!(
            some.starts_with("Chapters 1, 3 and 4 of the book's 6"),
            "{some}"
        );
        assert!(some.contains("use the tools for the other chapters"));
        let summarized = note(&[1], &[2, 3], 3, None);
        assert!(
            summarized.contains("Summaries follow for chapters 2 and 3."),
            "{summarized}"
        );
        let only = note(&[], &[4], 4, None);
        assert!(only.starts_with("No chapter of the book's 4 is supplied whole. The first message supplies the summaries of chapter 4."), "{only}");
        assert!(note(&[1, 2], &[], 2, Some((2, 3))).contains("end of scene 3 of chapter 2"));
    }

    #[test]
    fn a_missing_chapter_does_not_shift_the_one_worked_on() {
        // Chapter 2 has no file: chapter 3 is second in the list.
        let offers = [
            offer(1, 1, "Le sceau."),
            offer(3, 2, "La lettre."),
            offer(4, 3, "Le sceau."),
        ];
        assert_eq!(supplied(&offers, 3, &["sceau"], &[], 1).ordinals, [3]);
    }
}
