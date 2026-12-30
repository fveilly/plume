use super::PacketBlock;
use narrative_core::{ByteRange, SourceRef};
use narrative_project::{
    canon::EntityRef,
    extraction::{CatalogName, Category, EntityLink, Identity, MentionKind},
    normalize_catalog_name, term_words,
};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Serialize)]
pub struct Match {
    pub source: SourceRef,
    pub text: String,
    pub options: Vec<MatchOption>,
}

#[derive(Debug, Serialize)]
pub struct MatchOption {
    pub entity: EntityRef,
    pub kind: MentionKind,
}

impl Match {
    pub(super) fn identity(&self) -> Identity {
        let link = |option: &MatchOption| EntityLink::Catalog {
            entity: option.entity.clone(),
        };
        match self.options.as_slice() {
            [only] => Identity::Linked { target: link(only) },
            options => Identity::Ambiguous {
                possibilities: options.iter().map(link).collect(),
            },
        }
    }

    pub(super) fn category(&self) -> Category {
        let kind = self.options[0].kind;
        if self.options.iter().all(|option| option.kind == kind) {
            kind.category()
        } else {
            Category::CharactersAndMentions
        }
    }
}

struct Pattern<'a> {
    key: String,
    word_count: usize,
    entry: &'a CatalogName,
}

pub(super) fn scan(blocks: &[PacketBlock], catalog: &[CatalogName]) -> Vec<Match> {
    let mut patterns: HashMap<String, Vec<Pattern<'_>>> = HashMap::new();
    for entry in catalog {
        for form in &entry.forms {
            let words = term_words(form);
            if let Some(first) = words.first() {
                patterns
                    .entry(first.key.clone())
                    .or_default()
                    .push(Pattern {
                        key: normalize_catalog_name(form),
                        word_count: words.len(),
                        entry,
                    });
            }
        }
    }

    let mut matches = Vec::new();
    for block in blocks {
        let words = term_words(&block.text);
        let mut index = 0;
        while let Some(word) = words.get(index) {
            let start = word.range.start;
            let mut end = start;
            let mut length = 0;
            let mut options = BTreeMap::new();
            for pattern in patterns.get(&word.key).into_iter().flatten() {
                if pattern.word_count < length {
                    continue;
                }
                let Some(last) = words.get(index + pattern.word_count - 1) else {
                    continue;
                };
                let candidate_end = last.range.end;
                if normalize_catalog_name(&block.text[start..candidate_end]) != pattern.key {
                    continue;
                }
                if pattern.word_count > length {
                    length = pattern.word_count;
                    end = candidate_end;
                    options.clear();
                }
                let entry = pattern.entry;
                options
                    .entry(entry.entity.entity_id)
                    .or_insert_with(|| MatchOption {
                        entity: entry.entity.clone(),
                        kind: entry.kind,
                    });
            }
            if length > 0 {
                let mut source = block.source.clone();
                let base = source.byte_range.start;
                source.byte_range = ByteRange {
                    start: base + start,
                    end: base + end,
                };
                matches.push(Match {
                    source,
                    text: block.text[start..end].to_owned(),
                    options: options.into_values().collect(),
                });
            }
            index += length.max(1);
        }
    }
    matches
}
