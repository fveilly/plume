use crate::{
    alignment::{self, AlignmentRecord, Mapping},
    calibration::{self, CalibrationExample},
    pilot::{self, ReviewProgress},
};
use narrative_core::{ByteRange, ContentHash};
use narrative_project::{
    DraftRevision, Project, Revision, RevisionBinding, TranslationArtifact, TranslationDraftError,
    TranslationTrack, preview_target_edit,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error(transparent)]
    Review(#[from] pilot::Error),
    #[error(transparent)]
    Calibration(#[from] calibration::Error),
    #[error("the selected alignment does not belong to this chapter and track")]
    WrongAlignment,
    #[error("the source or target revision changed. Reload the pair before editing")]
    StalePair,
    #[error("select an aligned target group contained within one target scene")]
    GroupScope,
    #[error("the target draft must contain some text")]
    EmptyTarget,
}

pub fn related_examples(
    project: &Project,
    track: &TranslationTrack,
    document: Uuid,
    sha256: &ContentHash,
    group_id: Uuid,
) -> Result<Vec<CalibrationExample>, Error> {
    let record = alignment::load(project, track, sha256)?;
    if record.plan.source.document_id != document {
        return Err(Error::WrongAlignment);
    }
    let pair = alignment::load_pair(project, track, &record.plan)?;
    if !pair.source_current || !pair.target_current {
        return Err(Error::StalePair);
    }
    let group = record
        .plan
        .groups
        .iter()
        .find(|group| group.group_id == group_id)
        .ok_or(Error::GroupScope)?;
    let source = alignment::Passages::new(&pair.source, &pair.source_text, document);
    let Some(range) = span(&source, &group.source_blocks)? else {
        return Ok(Vec::new());
    };
    let query = range.slice(&pair.source_text).ok_or(Error::GroupScope)?;
    let examples = calibration::examples(project, track, None, false)?
        .into_iter()
        .filter(|example| {
            example.approval.alignment_sha256 != *sha256 || example.approval.group_id != group_id
        });
    Ok(calibration::ranked(examples, query)
        .into_iter()
        .take(3)
        .collect())
}

#[derive(Debug, Serialize)]
pub struct View {
    pub source: RevisionBinding,
    pub source_text: String,
    pub source_current: bool,
    pub target: Option<RevisionBinding>,
    pub target_text: String,
    pub target_current: bool,
    pub alignments: Vec<AlignmentChoice>,
    pub alignment: Option<ContentHash>,
    pub groups: Vec<Group>,
    pub progress: Option<ReviewProgress>,
}

#[derive(Debug, Serialize)]
pub struct AlignmentChoice {
    pub sha256: ContentHash,
    pub target_revision: Uuid,
    pub current: bool,
}

#[derive(Debug, Serialize)]
pub struct Group {
    pub id: Uuid,
    pub mapping: Mapping,
    pub source: Option<ByteRange>,
    pub target: Option<ByteRange>,
    pub editable: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftEdit {
    pub source: RevisionBinding,
    pub target: Option<RevisionBinding>,
    pub scope: Option<GroupEdit>,
    pub text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupEdit {
    pub alignment: ContentHash,
    pub group_id: Uuid,
}

pub fn inspect(
    project: &Project,
    track: &TranslationTrack,
    document: Uuid,
    selected: Option<ContentHash>,
) -> Result<View, Error> {
    let head = current_draft(project, track, document)?;
    let head_source_current = head
        .as_ref()
        .map(|(draft, _)| {
            project
                .translation_source_revision(&draft.source)
                .map(|(_, current)| current)
        })
        .transpose()?
        .unwrap_or(false);
    let mut alignments = Vec::new();
    let mut chosen = None;
    for sha256 in project.translation_artifact_ids(track, TranslationArtifact::Alignment)? {
        let record = alignment::load(project, track, &sha256)?;
        if record.plan.source.document_id != document {
            continue;
        }
        alignments.push(AlignmentChoice {
            target_revision: record.plan.target.revision_id,
            current: head_source_current
                && head.as_ref().is_some_and(|(draft, _)| {
                    draft.source == record.plan.source && draft.target == record.plan.target
                }),
            sha256: sha256.clone(),
        });
        if selected.as_ref() == Some(&sha256) {
            chosen = Some(record);
        }
    }
    if let Some(sha256) = selected {
        let record = chosen.ok_or(Error::WrongAlignment)?;
        return aligned(project, track, alignments, sha256, record);
    }
    let (source, source_text, source_current, target, target_text) = match head {
        Some((draft, target_text)) => {
            let (source, current) = project.translation_source_revision(&draft.source)?;
            (
                draft.source,
                project.load_snapshot(&source)?,
                current,
                Some(draft.target),
                target_text,
            )
        }
        None => {
            let source = project.chapter_by_id(document)?;
            (
                RevisionBinding::new(document, source.revision()),
                source.source().to_owned(),
                true,
                None,
                String::new(),
            )
        }
    };
    Ok(View {
        source,
        source_text,
        source_current,
        target,
        target_text,
        target_current: true,
        alignments,
        alignment: None,
        groups: Vec::new(),
        progress: None,
    })
}

fn aligned(
    project: &Project,
    track: &TranslationTrack,
    alignments: Vec<AlignmentChoice>,
    sha256: ContentHash,
    record: AlignmentRecord,
) -> Result<View, Error> {
    let pair = alignment::load_pair(project, track, &record.plan)?;
    let review = alignment::validate(project, track, &record.plan, &pair)?;
    if !review.issues.is_empty() {
        return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
    }
    let current = pair.source_current && pair.target_current;
    let source_passages = alignment::Passages::new(
        &pair.source,
        &pair.source_text,
        record.plan.source.document_id,
    );
    let target_passages = alignment::Passages::new(
        &pair.target,
        &pair.target_text,
        record.plan.target.document_id,
    );
    let groups = record
        .plan
        .groups
        .iter()
        .zip(review.groups)
        .map(|(group, mapping)| {
            let target = span(&target_passages, &group.target_blocks)?;
            let editable = current
                && target.is_some_and(|range| {
                    pair.target.scenes.iter().any(|scene| {
                        scene.byte_range.start <= range.start && scene.byte_range.end >= range.end
                    })
                });
            Ok(Group {
                id: group.group_id,
                mapping: mapping.mapping.ok_or(Error::WrongAlignment)?,
                source: span(&source_passages, &group.source_blocks)?,
                target,
                editable,
            })
        })
        .collect::<Result<_, Error>>()?;
    let progress = if current {
        Some(pilot::review_progress(project, track, &sha256)?)
    } else {
        None
    };
    Ok(View {
        source: record.plan.source,
        source_text: pair.source_text,
        source_current: pair.source_current,
        target: Some(record.plan.target),
        target_text: pair.target_text,
        target_current: pair.target_current,
        alignments,
        alignment: Some(sha256),
        groups,
        progress,
    })
}

fn span(
    passages: &alignment::Passages<'_>,
    ids: &[Uuid],
) -> Result<Option<ByteRange>, alignment::Error> {
    let Some((first, last)) = ids.first().zip(ids.last()) else {
        return Ok(None);
    };
    Ok(Some(
        (passages.get(*first)?.0.byte_range.start..passages.get(*last)?.0.byte_range.end).into(),
    ))
}

pub fn save(
    project: &Project,
    track: &TranslationTrack,
    edit: DraftEdit,
) -> Result<DraftRevision, Error> {
    let (_, source_current) = project.translation_source_revision(&edit.source)?;
    let head = current_draft(project, track, edit.source.document_id)?;
    if !source_current
        || head.as_ref().map(|(draft, _)| &draft.target) != edit.target.as_ref()
        || head
            .as_ref()
            .is_some_and(|(draft, _)| draft.source != edit.source)
    {
        return Err(Error::StalePair);
    }
    let text = if let Some(scope) = edit.scope {
        let (draft, target_text) = head.ok_or(Error::GroupScope)?;
        let alignment = alignment::load(project, track, &scope.alignment)?;
        if alignment.plan.source != edit.source || alignment.plan.target != draft.target {
            return Err(Error::StalePair);
        }
        let group = alignment
            .plan
            .groups
            .iter()
            .find(|group| group.group_id == scope.group_id)
            .ok_or(Error::GroupScope)?;
        replace_group(
            &draft.revision,
            target_text,
            &group.target_blocks,
            &edit.text,
        )?
    } else {
        edit.text
    };
    if text.trim().trim_start_matches('\u{feff}').trim().is_empty() {
        return Err(Error::EmptyTarget);
    }
    let base = edit
        .target
        .map(|binding| (binding.revision_id, binding.sha256));
    Ok(project.save_manual_translation_draft(track, edit.source, base, &text)?)
}

fn replace_group(
    revision: &Revision,
    mut text: String,
    blocks: &[Uuid],
    replacement: &str,
) -> Result<String, Error> {
    let mut edit = preview_target_edit(revision, &text, blocks, replacement)?;
    if edit.range.start == 0 && edit.before.starts_with('\u{feff}') {
        edit.replacement.insert(0, '\u{feff}');
    }
    text.replace_range(edit.range.start..edit.range.end, &edit.replacement);
    Ok(text)
}

fn current_draft(
    project: &Project,
    track: &TranslationTrack,
    document: Uuid,
) -> Result<Option<(DraftRevision, String)>, Error> {
    match project.translation_draft(track, document, None) {
        Ok((draft, _, text)) => Ok(Some((draft, text))),
        Err(narrative_project::Error::TranslationDraft(TranslationDraftError::MissingDraft(_))) => {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}
