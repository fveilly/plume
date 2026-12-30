use crate::{alignment, context};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use narrative_project::{
    DraftRevision, Project, RevisionBinding, TargetEdit, TranslationArtifact, TranslationReference,
    TranslationTrack, preview_target_edit, validate_translation_fragment,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use uuid::Uuid;

/// Input extracted from an exported `translation context` preview.
#[derive(Debug, Deserialize)]
pub struct SavedContext {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub request_sha256: ContentHash,
    pub replay: context::Replay,
    pub request: Value,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftProposal {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub track_reference: String,
    pub request_sha256: ContentHash,
    pub replay: context::Replay,
    pub response: String,
    pub target_edit: Option<GroupEdit>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GroupEdit {
    pub base: RevisionBinding,
    pub edit: TargetEdit,
}

#[derive(Debug, Serialize)]
pub struct StagedResponse {
    pub path: PathBuf,
    pub sha256: ContentHash,
    pub proposal: DraftProposal,
}

#[derive(Debug, Serialize)]
pub struct AcceptedResponse {
    pub path: PathBuf,
    pub sha256: ContentHash,
    pub acceptance: DraftAcceptance,
    pub draft: Option<DraftRevision>,
}

#[derive(Debug, Serialize)]
pub struct DraftAcceptance {
    pub schema_version: u32,
    pub proposal_sha256: ContentHash,
    pub accepted_by: String,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Context(#[from] context::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("the supplied context does not match the reviewed drafting request")]
    WrongRequest,
    #[error(
        "the drafting request has changed; prepare a new context and review the response again"
    )]
    StaleRequest,
    #[error("draft responses require a context preview in draft mode")]
    WrongMode,
    #[error("the response contains the same bytes as the selected target passage")]
    NoChange,
    #[error("a nonempty author label is required to accept a draft response")]
    MissingActor,
    #[error("the stored draft proposal does not match this project, track, or target preview")]
    InvalidProposal,
}

pub fn stage(
    project: &Project,
    track: &TranslationTrack,
    preview: SavedContext,
    reviewed_sha256: &ContentHash,
    response: String,
) -> Result<StagedResponse, Error> {
    if preview.schema_version != SCHEMA_VERSION
        || preview.project_id != project.config().project_id
        || preview.request_sha256 != *reviewed_sha256
    {
        return Err(Error::WrongRequest);
    }
    let current = fresh_preview(project, track, &preview.replay, reviewed_sha256)?;
    if serde_json::to_value(current.request)? != preview.request {
        return Err(Error::WrongRequest);
    }
    let target_edit =
        response_edit(project, track, &preview.replay, &response)?.map(|(edit, _)| edit);
    let proposal = DraftProposal {
        schema_version: SCHEMA_VERSION,
        project_id: preview.project_id,
        track_reference: track.reference_path(TranslationReference::TrackRules),
        request_sha256: preview.request_sha256,
        replay: preview.replay,
        response,
        target_edit,
    };
    let (path, sha256) =
        project.store_translation_artifact(track, TranslationArtifact::DraftProposal, &proposal)?;
    Ok(StagedResponse {
        path,
        sha256,
        proposal,
    })
}

pub fn proposal(
    project: &Project,
    track: &TranslationTrack,
    sha256: &ContentHash,
) -> Result<DraftProposal, Error> {
    let record: DraftProposal =
        project.load_translation_artifact(track, TranslationArtifact::DraftProposal, sha256)?;
    if record.schema_version != SCHEMA_VERSION
        || record.project_id != project.config().project_id
        || record.track_reference != track.reference_path(TranslationReference::TrackRules)
        || record.replay.mode != context::Mode::Draft
    {
        return Err(Error::InvalidProposal);
    }
    Ok(record)
}

pub fn accept(
    project: &Project,
    track: &TranslationTrack,
    proposal_sha256: ContentHash,
    author: &str,
) -> Result<AcceptedResponse, Error> {
    let author = author.trim();
    if author.is_empty() {
        return Err(Error::MissingActor);
    }
    let record = proposal(project, track, &proposal_sha256)?;
    let acceptance = DraftAcceptance {
        schema_version: SCHEMA_VERSION,
        proposal_sha256,
        accepted_by: author.to_owned(),
    };
    let source = &record.replay.source;
    if record.target_edit.is_some() {
        let expected = Project::translation_artifact_hash(&acceptance)?;
        if let Some(draft) =
            project.applied_translation_draft(track, source.document_id, &expected)?
        {
            let (path, sha256) = project.store_translation_artifact(
                track,
                TranslationArtifact::DraftAcceptance,
                &acceptance,
            )?;
            return Ok(AcceptedResponse {
                path,
                sha256,
                acceptance,
                draft: Some(draft),
            });
        }
    }
    fresh_preview(project, track, &record.replay, &record.request_sha256)?;
    let current_edit = response_edit(project, track, &record.replay, &record.response)?;
    if current_edit.as_ref().map(|(edit, _)| edit) != record.target_edit.as_ref() {
        return Err(Error::InvalidProposal);
    }
    let (path, sha256) = project.store_translation_artifact(
        track,
        TranslationArtifact::DraftAcceptance,
        &acceptance,
    )?;
    let draft = current_edit
        .map(|(edit, mut text)| {
            let range = edit.edit.range;
            text.replace_range(range.start..range.end, &edit.edit.replacement);
            project.save_accepted_translation_draft(
                track,
                source.clone(),
                (edit.base.revision_id, edit.base.sha256),
                &text,
                sha256.clone(),
            )
        })
        .transpose()?;
    Ok(AcceptedResponse {
        path,
        sha256,
        acceptance,
        draft,
    })
}

fn fresh_preview(
    project: &Project,
    track: &TranslationTrack,
    replay: &context::Replay,
    sha256: &ContentHash,
) -> Result<context::ContextPacket, Error> {
    if replay.mode != context::Mode::Draft {
        return Err(Error::WrongMode);
    }
    let current = context::rebuild(project, track, replay)?;
    if current.request_sha256 != *sha256 || current.replay != *replay {
        return Err(Error::StaleRequest);
    }
    Ok(current)
}

fn response_edit(
    project: &Project,
    track: &TranslationTrack,
    replay: &context::Replay,
    response: &str,
) -> Result<Option<(GroupEdit, String)>, Error> {
    let context::Scope::AlignedGroup {
        alignment_sha256,
        group_id,
    } = &replay.scope
    else {
        validate_translation_fragment(response, &project.config().scene_separator)?;
        return Ok(None);
    };
    let alignment = alignment::load(project, track, alignment_sha256)?;
    let pair = alignment::load_pair(project, track, &alignment.plan)?;
    if !pair.source_current || !pair.target_current || alignment.plan.source != replay.source {
        return Err(Error::StaleRequest);
    }
    let group = alignment
        .plan
        .groups
        .iter()
        .find(|group| group.group_id == *group_id)
        .ok_or(Error::InvalidProposal)?;
    let edit = preview_target_edit(
        &pair.target,
        &pair.target_text,
        &group.target_blocks,
        response,
    )?;
    if edit.before == edit.replacement {
        return Err(Error::NoChange);
    }
    Ok(Some((
        GroupEdit {
            base: alignment.plan.target,
            edit,
        },
        pair.target_text,
    )))
}
