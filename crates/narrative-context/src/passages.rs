//! Cuts the author's documents into passages that can be found and cited, and ranks them by the
//! words they share with a question.

use crate::supply::{MIN_TERM_CHARS, bm25};
use narrative_project::{folded_words, library::Section};
use serde::Serialize;
use std::collections::BTreeSet;

/// How a document is cut. Each way was measured apart: see `plume research retrieval`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cut {
    /// Every paragraph alone.
    Paragraph,
    /// The paragraphs under one heading together, up to a size.
    Heading,
    /// The same, with the last paragraph of one passage again at the start of the next.
    HeadingWithOverlap,
}

pub const PASSAGE_BYTES: usize = 1_200;
/// What a passage repeats of the one before.
const OVERLAP_BYTES: usize = 300;

/// Paragraphs of one section, by their numbers from 1.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Passage {
    /// The section, from 1.
    pub section: usize,
    pub from: usize,
    pub to: usize,
    #[serde(skip)]
    pub text: String,
}

/// The paragraphs of a section, as they are numbered.
pub fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|it| !it.is_empty())
}

pub fn passages(sections: &[Section], cut: Cut) -> Vec<Passage> {
    let mut passages = Vec::new();
    for (index, section) in sections.iter().enumerate() {
        let all: Vec<_> = paragraphs(&section.text).collect();
        let mut from = 0;
        while from < all.len() {
            let mut to = from + 1;
            let mut size = all[from].len();
            while cut != Cut::Paragraph && to < all.len() && size + all[to].len() <= PASSAGE_BYTES {
                size += all[to].len();
                to += 1;
            }
            passages.push(Passage {
                section: index + 1,
                from: from + 1,
                to,
                text: all[from..to].join("\n\n"),
            });
            let repeats = cut == Cut::HeadingWithOverlap
                && to < all.len()
                && to > from + 1
                && all[to - 1].len() <= OVERLAP_BYTES;
            from = to - usize::from(repeats);
        }
    }
    passages
}

/// The passages that share a word with the question, the best first. The headings above a passage
/// count with its text. Equal scores keep the order of the document.
pub fn rank<'a>(
    documents: &[(&'a [Section], &'a [Passage])],
    query: &str,
) -> Vec<(usize, &'a Passage)> {
    let terms: BTreeSet<_> = folded_words(query)
        .into_iter()
        .map(|word| word.key)
        .filter(|key| key.chars().count() >= MIN_TERM_CHARS)
        .collect();
    let terms: Vec<_> = terms.into_iter().collect();
    let (places, words): (Vec<_>, Vec<_>) = documents
        .iter()
        .enumerate()
        .flat_map(|(document, (sections, passages))| {
            passages.iter().map(move |passage| {
                let headings = sections[passage.section - 1].headings.join(" ");
                let text = format!("{headings}\n{}", passage.text);
                ((document, passage), folded_words(&text))
            })
        })
        .unzip();
    let scores = bm25(&words, &terms);
    let mut order: Vec<_> = (0..places.len()).filter(|at| scores[*at] > 0.0).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]).then(a.cmp(b)));
    order.into_iter().map(|at| places[at]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(headings: &[&str], text: &str) -> Section {
        Section {
            headings: headings.iter().map(|it| (*it).to_owned()).collect(),
            page: None,
            text: text.to_owned(),
        }
    }

    #[test]
    fn passages_stay_under_their_heading_and_tell_their_place() {
        let long = "mot ".repeat(200);
        let sections = [
            section(&["Phares"], "Un.\n\nDeux.\n\n\n\nTrois."),
            section(
                &["Phares", "Lampes"],
                &format!("{long}\n\nCourt.\n\n{long}"),
            ),
        ];
        let numbers = |cut| -> Vec<_> {
            let cut = passages(&sections, cut);
            cut.iter().map(|it| (it.section, it.from, it.to)).collect()
        };
        assert_eq!(numbers(Cut::Paragraph).len(), 6);
        assert_eq!(numbers(Cut::Heading), [(1, 1, 3), (2, 1, 2), (2, 3, 3)]);
        assert_eq!(
            numbers(Cut::HeadingWithOverlap),
            [(1, 1, 3), (2, 1, 2), (2, 2, 3)]
        );
        assert_eq!(
            passages(&sections, Cut::Heading)[0].text,
            "Un.\n\nDeux.\n\nTrois."
        );
        assert!(passages(&[section(&[], "  \n\n ")], Cut::Heading).is_empty());
    }

    #[test]
    fn a_question_finds_a_passage_by_its_words_and_its_headings() {
        let sections = [
            section(&["Lampes"], "La mèche se coupe chaque soir."),
            section(&["Éloïse"], "Elle garde le feu."),
            section(&["Marées"], "La mer monte deux fois."),
        ];
        let cut = passages(&sections, Cut::Heading);
        let found = |query: &str| -> Vec<_> {
            let documents = [(&sections[..], &cut[..])];
            let ranked = rank(&documents, query);
            ranked.into_iter().map(|(_, it)| it.section).collect()
        };
        // Accents and capitals do not count, and a word of the heading does.
        assert_eq!(found("Que fait ELOISE ?"), [2]);
        assert_eq!(found("quand couper la meche"), [1]);
        assert!(found("volcan").is_empty());
        assert!(found("").is_empty());
    }
}
