use crate::{Blocker, TrackRules};
use narrative_core::SourceRef;
use narrative_project::{
    BlockKind, FrozenChapter, Term, TermScope, TermStatus, TermWord, term_words,
};
use pulldown_cmark::{Event, Parser, Tag};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::Range,
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct TermInventory {
    pub entries: Vec<Term>,
    pub occurrences: Vec<TermOccurrence>,
}

#[derive(Debug, Serialize)]
pub struct TermOccurrence {
    pub text: String,
    pub scene_id: Uuid,
    pub source_ref: SourceRef,
    #[serde(flatten)]
    pub recognition: Recognition,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Recognition {
    Glossary { entry_ids: Vec<Uuid> },
    PossibleName,
}

struct Form<'a> {
    entry_id: Uuid,
    scope: &'a TermScope,
    words: Vec<TermWord>,
    text: &'a str,
}

pub(crate) fn inventory(
    frozen: &FrozenChapter,
    terms: Vec<Term>,
    rules: Option<&TrackRules>,
    blockers: &mut Vec<Blocker>,
) -> TermInventory {
    let document = frozen.chapter().document_id;
    let revision = frozen.revision();
    let source = frozen.source();
    let forms = index_forms(&terms);
    let mut occurrences = Vec::new();
    for scene in &revision.scenes {
        for block in &scene.blocks {
            if matches!(
                block.kind,
                BlockKind::Code | BlockKind::Html | BlockKind::ThematicBreak
            ) {
                continue;
            }
            let block_text = &source[block.byte_range.start..block.byte_range.end];
            for range in prose_ranges(block_text) {
                let offset = block.byte_range.start + range.start;
                let text = &block_text[range];
                let base = revision.source_ref(document, block);
                occurrences.extend(scan(text, document, scene.id, &forms).into_iter().map(
                    |(start, end, recognition)| {
                        let mut source_ref = base.clone();
                        source_ref.byte_range = ((offset + start)..(offset + end)).into();
                        TermOccurrence {
                            text: text[start..end].to_owned(),
                            scene_id: scene.id,
                            source_ref,
                            recognition,
                        }
                    },
                ));
            }
        }
    }
    let mut matched = BTreeSet::<Uuid>::new();
    for occurrence in &occurrences {
        if let Recognition::Glossary { entry_ids } = &occurrence.recognition {
            matched.extend(entry_ids);
            if entry_ids.len() > 1 {
                blockers.push(Blocker::AmbiguousTerm {
                    source_ref: occurrence.source_ref.clone(),
                    entry_ids: entry_ids.clone(),
                });
            }
        }
    }
    let entries: Vec<_> = terms
        .into_iter()
        .filter(|term| matched.contains(&term.definition.entry_id))
        .collect();
    for term in &entries {
        if term.status != TermStatus::Approved
            && rules.is_some_and(|rules| {
                rules
                    .blocking_decision_priorities
                    .contains(&term.definition.priority)
            })
        {
            blockers.push(Blocker::BlockingTermUnapproved {
                entry_id: term.definition.entry_id,
            });
        }
    }
    TermInventory {
        entries,
        occurrences,
    }
}

fn index_forms(terms: &[Term]) -> HashMap<String, Vec<Form<'_>>> {
    let mut forms = HashMap::<_, Vec<_>>::new();
    for term in terms {
        for text in &term.definition.source_forms {
            let words = term_words(text);
            if let Some(first) = words.first() {
                forms.entry(first.key.clone()).or_default().push(Form {
                    entry_id: term.definition.entry_id,
                    scope: &term.definition.scope,
                    words,
                    text,
                });
            }
        }
    }
    forms
}

fn scan(
    text: &str,
    document: Uuid,
    scene: Uuid,
    forms: &HashMap<String, Vec<Form<'_>>>,
) -> Vec<(usize, usize, Recognition)> {
    let words = term_words(text);
    let mut found = BTreeMap::<_, BTreeSet<_>>::new();
    let mut covered = vec![false; words.len()];
    for (index, word) in words.iter().enumerate() {
        for form in forms.get(&word.key).into_iter().flatten() {
            let end = index + form.words.len();
            if form.scope.applies(document, scene)
                && let Some(candidate) = words.get(index..end)
                && matches_form(text, candidate, form.text, &form.words)
            {
                found
                    .entry((word.range.start, words[end - 1].range.end))
                    .or_default()
                    .insert(form.entry_id);
                covered[index..end].fill(true);
            }
        }
    }
    // Capitalisation yields review leads only. Skip the first word and words after sentence endings.
    for (index, pair) in words.windows(2).enumerate() {
        let word = &pair[1];
        let orthography = &text[word.range.clone()];
        let gap = &text[pair[0].range.end..word.range.start];
        if !covered[index + 1]
            && !gap.contains(['.', '!', '?', '…', '\n', '\r'])
            && orthography.starts_with(char::is_uppercase)
            && orthography.chars().any(char::is_lowercase)
        {
            found.entry((word.range.start, word.range.end)).or_default();
        }
    }
    found
        .into_iter()
        .map(|((start, end), ids)| {
            let recognition = if ids.is_empty() {
                Recognition::PossibleName
            } else {
                Recognition::Glossary {
                    entry_ids: ids.into_iter().collect(),
                }
            };
            (start, end, recognition)
        })
        .collect()
}

pub(crate) fn contains_form(markdown: &str, form: &str) -> bool {
    let expected = term_words(form);
    !expected.is_empty()
        && prose_ranges(markdown).any(|range| {
            let text = &markdown[range];
            term_words(text)
                .windows(expected.len())
                .any(|candidate| matches_form(text, candidate, form, &expected))
        })
}

fn prose_ranges(markdown: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut autolink = false;
    let mut image = false;
    let mut code = false;
    Parser::new(markdown)
        .into_offset_iter()
        .filter_map(move |(event, range)| {
            match event {
                Event::Start(Tag::Link {
                    link_type: pulldown_cmark::LinkType::Autolink | pulldown_cmark::LinkType::Email,
                    ..
                }) => autolink = true,
                Event::End(pulldown_cmark::TagEnd::Link) => autolink = false,
                Event::Start(Tag::Image { .. }) => image = true,
                Event::End(pulldown_cmark::TagEnd::Image) => image = false,
                Event::Start(Tag::CodeBlock(_)) => code = true,
                Event::End(pulldown_cmark::TagEnd::CodeBlock) => code = false,
                Event::Text(_) if !autolink && !image && !code => return Some(range),
                _ => {}
            }
            None
        })
}

fn matches_form(text: &str, candidate: &[TermWord], form: &str, expected: &[TermWord]) -> bool {
    candidate
        .iter()
        .zip(expected)
        .all(|(actual, expected)| actual.key == expected.key)
        && candidate
            .windows(2)
            .zip(expected.windows(2))
            .all(|(actual, expected)| {
                gap_key(&text[actual[0].range.end..actual[1].range.start])
                    == gap_key(&form[expected[0].range.end..expected[1].range.start])
            })
}

fn gap_key(gap: &str) -> String {
    let punctuation = gap.trim();
    if punctuation.is_empty() {
        return " ".to_owned();
    }
    punctuation
        .chars()
        .map(|ch| match ch {
            '’' | 'ʼ' => '\'',
            '‐' | '‑' => '-',
            _ => ch,
        })
        .collect()
}
