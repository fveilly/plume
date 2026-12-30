use crate::alignment::{
    self, AlignmentPlan, AlignmentRecord, AlignmentReview, Pair, Passage, Passages,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION};
use narrative_project::{
    DraftRevision, PatchReview, Project, RevisionBinding, Scene, TargetRangeChange,
    TranslationArtifact, TranslationTrack,
    authoring::{EditScope, EditTarget, ScopedRange},
    preview_target_range, utf16_source_offset,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error("use a current aligned target group contained in one target scene")]
    InvalidGroup,
    #[error("the frozen source, target or alignment changed; reload the translation pair")]
    StalePair,
    #[error("the target editor buffer must match the pinned alignment, group and saved bytes")]
    ChangedBuffer,
    #[error("the target selection is outside the aligned group or splits a UTF-16 character")]
    InvalidSelection,
    #[error("the target edit must leave all target blocks assigned to alignment groups")]
    ChangedCoverage,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Buffer {
    pub target: RevisionBinding,
    pub alignment: ContentHash,
    pub group_id: Uuid,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub track: TranslationTrack,
    pub buffer: Buffer,
    pub selection_utf16: ByteRange,
}

#[derive(Debug, Serialize)]
pub struct Reconciliation {
    pub alignment_sha256: Option<ContentHash>,
    pub pending_plan: Option<AlignmentPlan>,
    pub pending_review: Option<AlignmentReview>,
}

struct Group {
    record: AlignmentRecord,
    pair: Pair,
    scene_id: Uuid,
    index: usize,
    range: ByteRange,
}

impl Group {
    fn load(
        project: &Project,
        track: &TranslationTrack,
        alignment: &ContentHash,
        group_id: Uuid,
    ) -> Result<Self, Error> {
        let record = alignment::load(project, track, alignment)?;
        let pair = alignment::load_pair(project, track, &record.plan)?;
        let review = alignment::validate(project, track, &record.plan, &pair)?;
        if !review.issues.is_empty() {
            return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
        }
        let index = record
            .plan
            .groups
            .iter()
            .position(|group| group.group_id == group_id)
            .ok_or(Error::InvalidGroup)?;
        let ids = &record.plan.groups[index].target_blocks;
        let first = *ids.first().ok_or(Error::InvalidGroup)?;
        let (scene, blocks) = pair
            .target
            .scenes
            .iter()
            .find_map(|scene| {
                let start = scene.blocks.iter().position(|block| block.id == first)?;
                let blocks = scene.blocks.get(start..start + ids.len())?;
                blocks
                    .iter()
                    .map(|block| &block.id)
                    .eq(ids.iter())
                    .then_some((scene, blocks))
            })
            .ok_or(Error::InvalidGroup)?;
        let range = (blocks[0].byte_range.start..blocks[blocks.len() - 1].byte_range.end).into();
        let scene_id = scene.id;
        Ok(Self {
            record,
            pair,
            scene_id,
            index,
            range,
        })
    }

    fn current(&self, project: &Project) -> Result<(), Error> {
        if !self.pair.source_current
            || !self.pair.target_current
            || self.pair.target.scene_separator != project.config().scene_separator
        {
            return Err(Error::StalePair);
        }
        Ok(())
    }

    fn buffer(&self, alignment: &ContentHash, buffer: &Buffer) -> Result<(), Error> {
        if &buffer.alignment != alignment
            || buffer.target != self.record.plan.target
            || buffer.group_id != self.record.plan.groups[self.index].group_id
            || self.range.slice(&self.pair.target_text) != Some(buffer.text.as_str())
        {
            return Err(Error::ChangedBuffer);
        }
        Ok(())
    }

    fn selection(&self, range: ByteRange) -> Result<&str, Error> {
        if range.start < self.range.start || range.end > self.range.end {
            return Err(Error::InvalidSelection);
        }
        range
            .slice(&self.pair.target_text)
            .ok_or(Error::InvalidSelection)
    }
}

pub fn pin(project: &Project, spec: Pin) -> Result<(EditScope, String), Error> {
    let buffer = &spec.buffer;
    let group = Group::load(project, &spec.track, &buffer.alignment, buffer.group_id)?;
    group.current(project)?;
    group.buffer(&buffer.alignment, buffer)?;
    let offset = |offset| {
        utf16_source_offset(&buffer.text, offset)
            .map(|offset| group.range.start + offset)
            .ok_or(Error::InvalidSelection)
    };
    let range = (offset(spec.selection_utf16.start)?..offset(spec.selection_utf16.end)?).into();
    let selected = group.selection(range)?.to_owned();
    let block_at = |offset| {
        group
            .pair
            .target
            .scenes
            .iter()
            .find(|scene| scene.id == group.scene_id)
            .and_then(|scene| {
                scene
                    .blocks
                    .iter()
                    .find(|block| block.byte_range.start <= offset && offset < block.byte_range.end)
            })
            .map(|block| block.id)
    };
    let scope = EditScope {
        id: Uuid::new_v4(),
        target: EditTarget::TranslationRange {
            track: spec.track,
            source: group.record.plan.source,
            target: group.record.plan.target,
            alignment: buffer.alignment.clone(),
            group_id: buffer.group_id,
            scene_id: group.scene_id,
            range: ScopedRange {
                id: Uuid::new_v4(),
                byte_range: range,
                start_block_id: block_at(range.start),
                end_block_id: block_at(if range.start == range.end {
                    range.end
                } else {
                    range.end - 1
                }),
            },
        },
    };
    Ok((scope, selected))
}

fn bound_group<'a>(
    project: &Project,
    scope: &'a EditScope,
) -> Result<(&'a TranslationTrack, Group, &'a ScopedRange), Error> {
    let EditTarget::TranslationRange {
        track,
        source,
        target,
        alignment,
        group_id,
        scene_id,
        range,
    } = &scope.target
    else {
        return Err(Error::InvalidGroup);
    };
    let group = Group::load(project, track, alignment, *group_id)?;
    if source != &group.record.plan.source
        || target != &group.record.plan.target
        || *scene_id != group.scene_id
    {
        return Err(Error::StalePair);
    }
    group.selection(range.byte_range)?;
    Ok((track, group, range))
}

pub fn evidence(project: &Project, scope: &EditScope) -> Result<(String, Vec<Passage>), Error> {
    let (_, group, range) = bound_group(project, scope)?;
    group.current(project)?;
    let source = Passages::new(
        &group.pair.source,
        &group.pair.source_text,
        group.record.plan.source.document_id,
    )
    .collect(&group.record.plan.groups[group.index].source_blocks)?;
    Ok((group.selection(range.byte_range)?.to_owned(), source))
}

pub fn review(
    project: &Project,
    scope: &EditScope,
    patch_id: ContentHash,
    replacement: &str,
) -> Result<PatchReview, Error> {
    let (track, group, range) = bound_group(project, scope)?;
    group.current(project)?;
    let target = &group.record.plan.target;
    let projected = preview_target_range(
        target.document_id,
        &group.pair.target,
        &group.pair.target_text,
        group.scene_id,
        range.byte_range,
        replacement,
    )?;
    rebound_blocks(
        &group,
        range.byte_range,
        replacement.len(),
        &projected.scenes,
    )?;
    Ok(PatchReview {
        schema_version: SCHEMA_VERSION,
        patch_id,
        file_name: format!("Target draft · {}", track.target),
        document_id: target.document_id,
        scene_id: Some(group.scene_id),
        base_revision_id: target.revision_id,
        base_revision: target.sha256.clone(),
        result_sha256: projected.result_sha256,
        hunks: projected.hunks,
    })
}

pub fn save(
    project: &Project,
    scope: &EditScope,
    buffer: &Buffer,
    replacement: &str,
    result: &ContentHash,
    acceptance: &impl Serialize,
) -> Result<DraftRevision, Error> {
    let (track, group, range) = bound_group(project, scope)?;
    let EditTarget::TranslationRange { alignment, .. } = &scope.target else {
        return Err(Error::InvalidGroup);
    };
    group.buffer(alignment, buffer)?;
    let acceptance_sha256 = Project::translation_artifact_hash(acceptance)?;
    if let Some(recorded) = project.applied_translation_draft(
        track,
        group.record.plan.source.document_id,
        &acceptance_sha256,
    )? {
        if recorded.source != group.record.plan.source
            || &recorded.target.sha256 != result
            || recorded.revision.parent_revision_id != Some(group.record.plan.target.revision_id)
        {
            return Err(Error::ChangedCoverage);
        }
        return Ok(recorded);
    }
    group.current(project)?;
    let (_, acceptance_sha256) = project.store_translation_artifact(
        track,
        TranslationArtifact::DraftAcceptance,
        acceptance,
    )?;
    Ok(project.save_accepted_translation_range(
        track,
        group.record.plan.source,
        TargetRangeChange {
            target: &group.record.plan.target,
            scene_id: group.scene_id,
            range: range.byte_range,
            replacement,
            result_sha256: result,
        },
        acceptance_sha256,
    )?)
}

pub fn reconcile(
    project: &Project,
    scope: &EditScope,
    draft: &DraftRevision,
    replacement_len: usize,
) -> Result<Reconciliation, Error> {
    let (track, group, range) = bound_group(project, scope)?;
    let blocks = rebound_blocks(
        &group,
        range.byte_range,
        replacement_len,
        &draft.revision.scenes,
    )?;
    let mut plan = group.record.plan;
    if draft.source != plan.source
        || draft.target.document_id != plan.target.document_id
        || draft.revision.parent_revision_id != Some(plan.target.revision_id)
    {
        return Err(Error::StalePair);
    }
    plan.target = draft.target.clone();
    let affected = &mut plan.groups[group.index];
    if affected.rationale.trim().is_empty() && affected.target_blocks.len() != blocks.len() {
        affected.rationale = format!(
            "The reviewed target range edit changed this group from {} to {} target blocks.",
            affected.target_blocks.len(),
            blocks.len(),
        );
    }
    affected.target_blocks = blocks;
    let review = alignment::check(project, track, &plan)?;
    if !review.issues.is_empty() || !review.additions_requiring_approval.is_empty() {
        return Ok(Reconciliation {
            alignment_sha256: None,
            pending_plan: Some(plan),
            pending_review: Some(review),
        });
    }
    let stored = alignment::record(project, track, plan, None)?;
    Ok(Reconciliation {
        alignment_sha256: Some(stored.sha256),
        pending_plan: None,
        pending_review: None,
    })
}

fn rebound_blocks(
    group: &Group,
    range: ByteRange,
    replacement_len: usize,
    scenes: &[Scene],
) -> Result<Vec<Uuid>, Error> {
    let projected_end = group.range.end - (range.end - range.start) + replacement_len;
    let scene = scenes
        .iter()
        .find(|scene| scene.id == group.scene_id)
        .ok_or(Error::ChangedCoverage)?;
    let mut target_blocks = Vec::new();
    for block in scene.blocks.iter().filter(|block| {
        block.byte_range.start < projected_end && group.range.start < block.byte_range.end
    }) {
        if block.byte_range.start < group.range.start || block.byte_range.end > projected_end {
            return Err(Error::ChangedCoverage);
        }
        target_blocks.push(block.id);
    }
    if target_blocks.is_empty() {
        return Err(Error::ChangedCoverage);
    }
    Ok(target_blocks)
}
