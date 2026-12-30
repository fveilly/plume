use narrative_project::term_words;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Lexical,
    Phrase,
    Exact,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Match {
    pub kind: MatchKind,
    pub similarity_per_mille: usize,
}

pub(crate) struct Query {
    words: Vec<String>,
    unique: HashSet<String>,
}

impl Query {
    pub(crate) fn new(text: &str) -> Option<Self> {
        let words = keys(text);
        if words.is_empty() {
            return None;
        }
        let unique = words.iter().cloned().collect();
        Some(Self { words, unique })
    }

    pub(crate) fn score<'a>(
        &self,
        passages: impl IntoIterator<Item = &'a str>,
        match_phrases: bool,
    ) -> Option<Match> {
        let mut words = Vec::new();
        let mut phrase = false;
        for passage in passages {
            let passage = keys(passage);
            if match_phrases
                && passage
                    .windows(self.words.len())
                    .any(|window| window == self.words)
            {
                phrase = true;
            }
            words.extend(passage);
        }
        if words == self.words {
            return Some(Match {
                kind: MatchKind::Exact,
                similarity_per_mille: 1000,
            });
        }
        let unique: HashSet<_> = words.into_iter().collect();
        let overlap = self.unique.intersection(&unique).count();
        let union = self.unique.len() + unique.len() - overlap;
        if phrase || (overlap >= 2 && overlap * 100 >= 30 * union) {
            let kind = if phrase {
                MatchKind::Phrase
            } else {
                MatchKind::Lexical
            };
            return Some(Match {
                kind,
                similarity_per_mille: (1000_u64 * overlap as u64 / union as u64) as usize,
            });
        }
        None
    }
}

fn keys(text: &str) -> Vec<String> {
    term_words(text).into_iter().map(|word| word.key).collect()
}
