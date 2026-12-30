use super::{Change, ChapterBase, Classification, Limits, Node, Overlay};
use crate::{BlockKind, Chapter, Entity, Project, Result, manuscript::latest, term_words};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use uuid::Uuid;

#[derive(Debug, Deserialize, Serialize)]
pub struct Mention {
    pub scene_id: Uuid,
    pub classification: Classification,
    pub source: SourceRef,
    pub matched_text: String,
    pub changed_entities: Vec<Uuid>,
    pub possible_entities: Vec<Uuid>,
}

impl Mention {
    pub(super) fn ambiguous(&self) -> bool {
        self.possible_entities.len() > 1
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct MentionCoverage {
    pub chapters: Vec<ChapterScan>,
    pub manuscript_bytes_checked: usize,
    pub blocks_checked: usize,
    pub blocks_excluded: usize,
    pub ambiguous_mentions: usize,
    pub rename_forms_without_words: usize,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct ChapterScan {
    pub document_id: Uuid,
    pub file_name: String,
    pub state: ChapterScanState,
    pub identity_diagnostics: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChapterScanState {
    Scanned,
    OutsideScope,
    NoRename,
    StaleWorkingSource,
    MissingWorkingSource,
    UnresolvedSceneLayout,
    ByteLimit,
    MentionLimit,
}

#[derive(Default)]
struct Names {
    changed: BTreeSet<Uuid>,
    possible: BTreeSet<Uuid>,
}

struct Pattern {
    trailing_words: Vec<String>,
    changed: Vec<Uuid>,
    possible: Vec<Uuid>,
}

pub(super) fn scan<'a>(
    project: &Project,
    chapters: impl Iterator<Item = (&'a Chapter, &'a ChapterBase)>,
    entities: &[Entity],
    overlay: &[Overlay],
    scope: &HashSet<Uuid>,
    limits: Limits,
) -> Result<(Vec<Mention>, MentionCoverage)> {
    let mut coverage = MentionCoverage::default();
    let patterns = name_patterns(project, entities, overlay, &mut coverage)?;
    let mut mentions = Vec::new();
    let mut exhausted = false;
    for (chapter, base) in chapters {
        let revision = latest(chapter)?;
        let mut state = if !scope.contains(&chapter.document_id) {
            ChapterScanState::OutsideScope
        } else if base.working_sha256.is_none() {
            ChapterScanState::MissingWorkingSource
        } else if base.working_sha256.as_ref() != Some(&revision.sha256)
            || revision.scene_separator != project.config().scene_separator
        {
            ChapterScanState::StaleWorkingSource
        } else if !revision.scene_layout_resolved() {
            ChapterScanState::UnresolvedSceneLayout
        } else if patterns.is_empty() {
            ChapterScanState::NoRename
        } else if exhausted {
            ChapterScanState::MentionLimit
        } else {
            ChapterScanState::Scanned
        };
        if state == ChapterScanState::Scanned {
            let source = project.load_snapshot(revision)?;
            if source.len() > limits.manuscript_bytes - coverage.manuscript_bytes_checked {
                state = ChapterScanState::ByteLimit;
            } else {
                // Charge the full verified chapter to the byte budget, even if a mention cap
                // stops the search partway through. The chapter status records that truncation.
                coverage.manuscript_bytes_checked += source.len();
                'blocks: for scene in &revision.scenes {
                    for block in &scene.blocks {
                        if matches!(
                            block.kind,
                            BlockKind::Code | BlockKind::Html | BlockKind::ThematicBreak
                        ) {
                            coverage.blocks_excluded += 1;
                            continue;
                        }
                        coverage.blocks_checked += 1;
                        let text = block
                            .byte_range
                            .slice(&source)
                            .expect("project verified snapshot ranges");
                        let words = term_words(text);
                        for (index, word) in words.iter().enumerate() {
                            for pattern in patterns.get(&word.key).into_iter().flatten() {
                                let end = index + 1 + pattern.trailing_words.len();
                                let Some(tail) = words.get(index + 1..end) else {
                                    continue;
                                };
                                if !tail
                                    .iter()
                                    .map(|word| &word.key)
                                    .eq(&pattern.trailing_words)
                                {
                                    continue;
                                }
                                if mentions.len() == limits.mentions {
                                    exhausted = true;
                                    state = ChapterScanState::MentionLimit;
                                    break 'blocks;
                                }
                                let span = word.range.start..words[end - 1].range.end;
                                let mut reference = revision.source_ref(chapter.document_id, block);
                                reference.byte_range = (block.byte_range.start + span.start
                                    ..block.byte_range.start + span.end)
                                    .into();
                                let mention = Mention {
                                    scene_id: scene.id,
                                    classification: Classification::PossibleImpact,
                                    source: reference,
                                    matched_text: text[span].into(),
                                    changed_entities: pattern.changed.clone(),
                                    possible_entities: pattern.possible.clone(),
                                };
                                coverage.ambiguous_mentions += usize::from(mention.ambiguous());
                                mentions.push(mention);
                            }
                        }
                    }
                }
            }
        }
        coverage.chapters.push(ChapterScan {
            document_id: chapter.document_id,
            file_name: chapter.file_name.clone(),
            state,
            identity_diagnostics: revision.identity_diagnostics.len(),
        });
    }
    Ok((mentions, coverage))
}

fn name_patterns(
    project: &Project,
    entities: &[Entity],
    overlay: &[Overlay],
    coverage: &mut MentionCoverage,
) -> Result<BTreeMap<String, Vec<Pattern>>> {
    let mut names: BTreeMap<Vec<String>, Names> = BTreeMap::new();
    for change in overlay {
        let Node::Entity(entity) = change.active.node else {
            continue;
        };
        let locale_forms = entities
            .iter()
            .find(|entry| entry.id == entity)
            .and_then(|entry| {
                entry
                    .metadata
                    .locale_forms
                    .get(project.config().source_locale.as_str())
            });
        for operation in &change.changes {
            let Change::Rename { before, after } = operation else {
                continue;
            };
            for name in before
                .iter()
                .chain(after)
                .chain(locale_forms.into_iter().flatten())
            {
                let words = name_words(name);
                if words.is_empty() {
                    coverage.rename_forms_without_words += 1;
                    continue;
                }
                let names = names.entry(words).or_default();
                names.changed.insert(entity);
                names.possible.insert(entity);
            }
        }
    }
    if names.is_empty() {
        return Ok(BTreeMap::new());
    }
    let retired = project.retired_pages()?;
    for entity in entities {
        if retired.get(entity.id).is_some() {
            continue;
        }
        let locale_forms = entity
            .metadata
            .locale_forms
            .get(project.config().source_locale.as_str());
        for name in entity
            .metadata
            .source_names()
            .chain(locale_forms.into_iter().flatten().map(String::as_str))
        {
            if let Some(matches) = names.get_mut(&name_words(name)) {
                matches.possible.insert(entity.id);
            }
        }
    }
    let mut patterns: BTreeMap<String, Vec<Pattern>> = BTreeMap::new();
    for (words, names) in names {
        let mut words = words.into_iter();
        let first = words
            .next()
            .expect("name pattern contains at least one word");
        patterns.entry(first).or_default().push(Pattern {
            trailing_words: words.collect(),
            changed: names.changed.into_iter().collect(),
            possible: names.possible.into_iter().collect(),
        });
    }
    Ok(patterns)
}

fn name_words(text: &str) -> Vec<String> {
    term_words(text).into_iter().map(|word| word.key).collect()
}
