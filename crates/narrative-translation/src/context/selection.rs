use super::{Error, Excerpt, Mode, Replay, Scope, Selection};
use crate::alignment::{self, Passages};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    Block, BlockKind, FrozenChapter, Project, Revision, RevisionBinding, TranslationTrack,
};
use std::collections::HashSet;
use uuid::Uuid;

pub(super) struct Resolved {
    pub chapter: FrozenChapter,
    pub passages: SelectedPassages,
    pub preceding_source: Option<Excerpt>,
    pub preceding_target: Option<Excerpt>,
}

pub(super) struct SelectedPassages {
    pub scope: Scope,
    pub source: Vec<Excerpt>,
    pub target: Vec<Excerpt>,
}

pub(super) fn resolve(
    project: &Project,
    track: &TranslationTrack,
    selection: Selection,
    mode: Mode,
) -> Result<Resolved, Error> {
    match selection {
        Selection::Scene {
            chapter,
            scene,
            block,
        } => {
            if mode != Mode::Draft {
                return Err(Error::AuditRequiresAlignment);
            }
            let chapter = project.chapter(chapter)?;
            let selected = scene
                .checked_sub(1)
                .and_then(|index| chapter.revision().scenes.get(index))
                .ok_or(Error::UnknownScene(scene))?
                .id;
            scene_source(chapter, selected, block)
        }
        Selection::AlignedGroup {
            alignment,
            group_id,
        } => aligned_group(project, track, alignment, group_id, mode),
    }
}

pub(super) fn replay(
    project: &Project,
    track: &TranslationTrack,
    replay: &Replay,
) -> Result<Resolved, Error> {
    let selected = match &replay.scope {
        Scope::AlignedGroup {
            alignment_sha256,
            group_id,
        } => aligned_group(
            project,
            track,
            alignment_sha256.clone(),
            *group_id,
            replay.mode,
        )?,
        Scope::Scene { scene_id } | Scope::Block { scene_id, .. } => {
            if replay.mode != Mode::Draft {
                return Err(Error::AuditRequiresAlignment);
            }
            let chapter = project.chapter_by_id(replay.source.document_id)?;
            let block = match replay.scope {
                Scope::Block { block_id, .. } => Some(block_id),
                _ => None,
            };
            scene_source(chapter, *scene_id, block)?
        }
    };
    if selected.passages.source[0].revision != replay.source {
        return Err(Error::StaleSelection);
    }
    Ok(selected)
}

fn scene_source(
    chapter: FrozenChapter,
    scene_id: Uuid,
    block: Option<Uuid>,
) -> Result<Resolved, Error> {
    let revision = chapter.revision();
    let selected = revision
        .scenes
        .iter()
        .find(|scene| scene.id == scene_id)
        .ok_or(Error::StaleSelection)?;
    let (scope, range) = match block {
        Some(block_id) => {
            let block = selected
                .blocks
                .iter()
                .find(|block| block.id == block_id)
                .ok_or(Error::UnknownBlock(block_id))?;
            (
                Scope::Block {
                    scene_id: selected.id,
                    block_id,
                },
                block.byte_range,
            )
        }
        None => (
            Scope::Scene {
                scene_id: selected.id,
            },
            selected.byte_range,
        ),
    };
    let binding = RevisionBinding::new(chapter.chapter().document_id, revision);
    let text = range
        .slice(chapter.source())
        .ok_or(narrative_project::Error::InvalidRanges(revision.id))?;
    if text
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
    {
        return Err(Error::EmptySelection);
    }
    let source = vec![Excerpt {
        revision: binding.clone(),
        byte_range: range,
        block_id: block,
        text: text.to_owned(),
    }];
    let preceding_source = preceding_block(&chapter, &binding, range.start)?;
    Ok(Resolved {
        chapter,
        passages: SelectedPassages {
            scope,
            source,
            target: Vec::new(),
        },
        preceding_source,
        preceding_target: None,
    })
}

fn aligned_group(
    project: &Project,
    track: &TranslationTrack,
    alignment_sha256: ContentHash,
    group_id: Uuid,
    mode: Mode,
) -> Result<Resolved, Error> {
    let record = alignment::load(project, track, &alignment_sha256)?;
    let plan = &record.plan;
    let pair = alignment::load_pair(project, track, plan)?;
    if !pair.source_current || !pair.target_current {
        return Err(Error::StaleAlignment);
    }
    let review = alignment::validate(project, track, plan, &pair)?;
    if !review.issues.is_empty() {
        return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
    }
    let chapter = project.chapter_by_id(plan.source.document_id)?;
    if RevisionBinding::new(chapter.chapter().document_id, chapter.revision()) != plan.source {
        return Err(Error::StaleAlignment);
    }
    let index = plan
        .groups
        .iter()
        .position(|group| group.group_id == group_id)
        .ok_or(Error::UnknownGroup(group_id))?;
    let group = &plan.groups[index];
    if group.source_blocks.is_empty() || group.target_blocks.is_empty() {
        return Err(if mode == Mode::BilingualAudit {
            Error::AuditRequiresAlignment
        } else {
            Error::NonBilingualGroup(group_id)
        });
    }
    let source_lookup = Passages::new(&pair.source, &pair.source_text, plan.source.document_id);
    let target_lookup = Passages::new(&pair.target, &pair.target_text, plan.target.document_id);
    let source = excerpts(&source_lookup, &group.source_blocks)?;
    let target = match mode {
        Mode::Draft => Vec::new(),
        Mode::BilingualAudit => excerpts(&target_lookup, &group.target_blocks)?,
    };
    let preceding_source = preceding_block(&chapter, &plan.source, source[0].byte_range.start)?;
    let (first_target, _) = target_lookup.get(group.target_blocks[0])?;
    let eligible_target: HashSet<_> = plan.groups[..index]
        .iter()
        .filter(|group| !group.source_blocks.is_empty())
        .flat_map(|group| group.target_blocks.iter().copied())
        .collect();
    let preceding_target = blocks_before(&pair.target, first_target.byte_range.start)
        .find(|block| eligible_target.contains(&block.id))
        .map(|block| block_excerpt(&target_lookup, block.id))
        .transpose()?;
    Ok(Resolved {
        chapter,
        passages: SelectedPassages {
            scope: Scope::AlignedGroup {
                alignment_sha256,
                group_id,
            },
            source,
            target,
        },
        preceding_source,
        preceding_target,
    })
}

fn preceding_block(
    chapter: &FrozenChapter,
    binding: &RevisionBinding,
    before: usize,
) -> Result<Option<Excerpt>, Error> {
    let revision = chapter.revision();
    let lookup = Passages::new(revision, chapter.source(), binding.document_id);
    blocks_before(revision, before)
        .next()
        .map(|block| block_excerpt(&lookup, block.id))
        .transpose()
}

fn blocks_before(revision: &Revision, before: usize) -> impl Iterator<Item = &Block> {
    revision
        .scenes
        .iter()
        .rev()
        .flat_map(|scene| scene.blocks.iter().rev())
        .filter(move |block| {
            block.byte_range.end <= before
                && matches!(
                    block.kind,
                    BlockKind::Heading
                        | BlockKind::Paragraph
                        | BlockKind::ListItem
                        | BlockKind::Quote
                )
        })
}

fn excerpts(lookup: &Passages<'_>, ids: &[Uuid]) -> Result<Vec<Excerpt>, Error> {
    ids.iter().map(|&id| block_excerpt(lookup, id)).collect()
}

fn block_excerpt(lookup: &Passages<'_>, id: Uuid) -> Result<Excerpt, Error> {
    let (
        SourceRef {
            document_id,
            revision_id,
            revision_sha256: sha256,
            byte_range,
            block_id,
        },
        text,
    ) = lookup.get(id)?;
    Ok(Excerpt {
        revision: RevisionBinding {
            document_id,
            revision_id,
            sha256,
        },
        byte_range,
        block_id: Some(block_id),
        text: text.to_owned(),
    })
}
