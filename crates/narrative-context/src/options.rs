//! What a request may read besides the passage it works on, and the measured changes to how its
//! context is built. Both are part of what the author approves.

use narrative_core::ContentHash;
use narrative_project::folded_words;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    str::FromStr,
};
use uuid::Uuid;

/// The choices of one request. The default is what Plume did before there was any.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextOptions {
    #[serde(skip_serializing_if = "Reading::is_whole")]
    pub reading: Reading,
    /// Only what this character is known to have lived through, as far as the passage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known_to: Option<Uuid>,
    /// The author's documents that this request may read, as the author saw them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<ReferenceRef>,
    /// Lets Plume add the notes that allow it, from a project that allows it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub automatic_notes: bool,
    /// Experiments. The interface never sets any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub treatments: Vec<Treatment>,
}

impl ContextOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn has(&self, treatment: Treatment) -> bool {
        self.treatments.contains(&treatment)
    }

    /// Whether the request must not see past the passage.
    pub fn is_bounded(&self) -> bool {
        self.reading == Reading::Here || self.known_to.is_some()
    }
}

/// How far a request may read in the book.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    #[default]
    Whole,
    /// To the end of the scene of the passage, and no further.
    Here,
}

impl Reading {
    fn is_whole(&self) -> bool {
        *self == Self::Whole
    }
}

/// A document of the project's library, in the version the author chose.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceRef {
    pub id: Uuid,
    pub sha256: ContentHash,
}

/// One change to how a request is built. Each is off until a benchmark with a real model shows
/// that it helps, and the interface has no way to turn one on.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Treatment {
    /// A correction of spelling or punctuation alone goes without the book, unless the passage has a
    /// name that the book spells otherwise.
    SkipBoundedEdits,
    /// Names the best chapter left out.
    PointToChapter,
    /// Supplies the best paragraph of the chapters left out.
    BestParagraph,
    /// The same with the paragraphs around it.
    BestPassage,
    /// Sends once an excerpt that a supplied chapter already has.
    MergeOverlaps,
    /// Chooses the chapters by what they bring for their size.
    PackByValue,
    /// Gives less room to the book for a change to one passage.
    LessForPassages,
    /// Starts every request that has the book with the same words.
    SharedStart,
    /// Puts the chapter worked on after the others.
    AnchorLast,
    /// Sends what matters in a long automatic note.
    ShortenNotes,
    /// Supplies the passages of the author's documents that share words with the task, and not
    /// their beginning.
    ReferencePassages,
    /// Lets the model search and read those documents.
    ReferenceTools,
}

impl Treatment {
    pub const ALL: [Self; 12] = [
        Self::SkipBoundedEdits,
        Self::PointToChapter,
        Self::BestParagraph,
        Self::BestPassage,
        Self::MergeOverlaps,
        Self::PackByValue,
        Self::LessForPassages,
        Self::SharedStart,
        Self::AnchorLast,
        Self::ShortenNotes,
        Self::ReferencePassages,
        Self::ReferenceTools,
    ];

    /// Its name in the benchmark reports.
    pub fn id(self) -> &'static str {
        match self {
            Self::SkipBoundedEdits => "R01",
            Self::PointToChapter => "R02a",
            Self::BestParagraph => "R02b",
            Self::BestPassage => "R02c",
            Self::MergeOverlaps => "R03a",
            Self::PackByValue => "R03b",
            Self::LessForPassages => "R03c",
            Self::SharedStart => "R04a",
            Self::AnchorLast => "R04b",
            Self::ShortenNotes => "N04",
            Self::ReferencePassages => "L02",
            Self::ReferenceTools => "L03",
        }
    }
}

impl fmt::Display for Treatment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.id())
    }
}

impl FromStr for Treatment {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|treatment| treatment.id().eq_ignore_ascii_case(text))
            .ok_or_else(|| format!("there is no experiment named {text}"))
    }
}

impl Serialize for Treatment {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Treatment {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// Whether an instruction asks for spelling or punctuation alone. Every word has to be known, so
/// a name, a tone or any other wish makes it an ordinary request.
pub fn is_bounded_edit(instruction: &str) -> bool {
    const ASKS: [&str; 10] = [
        "corrige", "corriger", "corrigez", "correct", "fix", "corregir", "repare", "check",
        "verifie", "verifier",
    ];
    const ABOUT: [&str; 26] = [
        "orthographe",
        "ponctuation",
        "faute",
        "fautes",
        "accent",
        "accents",
        "typo",
        "typos",
        "coquille",
        "coquilles",
        "majuscule",
        "majuscules",
        "virgule",
        "virgules",
        "grammaire",
        "spelling",
        "punctuation",
        "grammar",
        "mistake",
        "mistakes",
        "comma",
        "commas",
        "ortografia",
        "puntuacion",
        "falta",
        "faltas",
    ];
    const FILLER: [&str; 38] = [
        "les",
        "le",
        "la",
        "l",
        "et",
        "de",
        "d",
        "des",
        "du",
        "uniquement",
        "seulement",
        "simplement",
        "juste",
        "only",
        "just",
        "the",
        "and",
        "of",
        "in",
        "any",
        "dans",
        "ce",
        "cette",
        "passage",
        "texte",
        "text",
        "scene",
        "this",
        "please",
        "stp",
        "svp",
        "y",
        "el",
        "los",
        "las",
        "solo",
        "frappe",
        "s",
    ];
    let words = folded_words(instruction);
    let any = |known: &[&str]| words.iter().any(|word| known.contains(&word.key.as_str()));
    any(&ASKS)
        && any(&ABOUT)
        && words.iter().all(|word| {
            let key = word.key.as_str();
            ASKS.contains(&key) || ABOUT.contains(&key) || FILLER.contains(&key)
        })
}

/// Whether `passage` has a name that no other part of the book spells that way, close to one that
/// the book has: it may be a mistake that the passage alone cannot tell. `book` may hold the
/// passage itself.
pub fn has_doubtful_name<'a>(passage: &str, book: impl Iterator<Item = &'a str>) -> bool {
    let mut own = BTreeMap::<&str, usize>::new();
    for word in words(passage).filter(|word| is_capitalized(word)) {
        *own.entry(word).or_default() += 1;
    }
    if own.is_empty() {
        return false;
    }
    let (mut counts, mut common) = (BTreeMap::<&str, usize>::new(), BTreeSet::new());
    for word in book.flat_map(words) {
        if is_capitalized(word) {
            *counts.entry(word).or_default() += 1;
        } else {
            common.insert(word);
        }
    }
    // A word that the book also writes without its capital only began a sentence.
    let names: Vec<_> = counts
        .keys()
        .filter(|word| !common.contains(word.to_lowercase().as_str()))
        .collect();
    own.iter().any(|(word, own)| {
        counts.get(word).is_none_or(|all| all <= own)
            && names.iter().any(|name| is_near(word, name))
    })
}

/// The words of three letters or more.
fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|letter: char| !letter.is_alphabetic())
        .filter(|word| word.chars().count() > 2)
}

fn is_capitalized(word: &str) -> bool {
    word.starts_with(char::is_uppercase)
}

/// Whether two different words are one or two letters apart, by their length.
fn is_near(left: &str, right: &str) -> bool {
    let (left, right): (Vec<_>, Vec<_>) = (left.chars().collect(), right.chars().collect());
    let most = if left.len().min(right.len()) < 4 {
        1
    } else {
        2
    };
    if left == right || left.len().abs_diff(right.len()) > most {
        return false;
    }
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (line, letter) in left.iter().enumerate() {
        let mut corner = std::mem::replace(&mut row[0], line + 1);
        for (at, other) in right.iter().enumerate() {
            let cost = corner + usize::from(letter != other);
            corner = row[at + 1];
            row[at + 1] = cost.min(corner + 1).min(row[at] + 1);
        }
    }
    row[right.len()] <= most
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_without_a_choice_leave_no_trace_in_a_request() {
        assert_eq!(
            serde_json::to_string(&ContextOptions::default()).unwrap(),
            "{}"
        );
        let options: ContextOptions =
            serde_json::from_str(r#"{"reading":"here","treatments":["r02B"]}"#).unwrap();
        assert!(options.is_bounded() && options.has(Treatment::BestParagraph));
        assert!(serde_json::from_str::<ContextOptions>(r#"{"treatments":["X9"]}"#).is_err());
        assert!(serde_json::from_str::<ContextOptions>(r#"{"everything":true}"#).is_err());
    }

    #[test]
    fn every_treatment_has_its_own_name() {
        for (index, treatment) in Treatment::ALL.into_iter().enumerate() {
            assert_eq!(treatment.id().parse(), Ok(treatment));
            assert!(
                Treatment::ALL[..index]
                    .iter()
                    .all(|other| other.id() != treatment.id())
            );
        }
    }

    #[test]
    fn a_name_that_the_book_spells_otherwise_is_doubtful() {
        let own = "Baudoin marchait vite. Le lendemin, il revint.";
        // One of the names only begins sentences.
        let book = ["Le quai était vide, le lendemain. On attendait Baudouin. Zélie dormait."];
        let doubtful =
            |passage: &str| has_doubtful_name(passage, book.into_iter().chain([passage]));
        assert!(doubtful(own));
        assert!(doubtful("Il vit Zelie."));
        // Known names, unknown ones unlike any other, and ordinary words settle nothing.
        assert!(!doubtful("Baudouin marchait vitte avec Zélie."));
        assert!(!doubtful("Il salua Ferdinand. Quay vide."));
        assert!(!doubtful("Lendemin de fête."));
        assert!(!doubtful("Le lendemin, il revint."));
    }

    #[test]
    fn only_a_correction_of_form_is_a_bounded_edit() {
        for text in [
            "Corrige l'orthographe.",
            "Corrige uniquement les fautes de frappe et la ponctuation",
            "Fix the spelling and punctuation only, please",
            "Corregir la ortografía",
        ] {
            assert!(is_bounded_edit(text), "{text}");
        }
        for text in [
            "",
            "Corrige la voix d'Iris et l'orthographe",
            "Corrige les fautes de Jo",
            "Corrige",
            "Corrige l'orthographe et rends la scène plus tendue",
            "Quelles fautes Iris a-t-elle commises ?",
            "La ponctuation",
        ] {
            assert!(!is_bounded_edit(text), "{text}");
        }
    }
}
