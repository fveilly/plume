use super::{
    ArtifactRef, DraftContent, DraftProposal, Error, FormatVersion, GenerationTarget, Preview,
    Result, StageProgress, State, build_preview, compile_stage, load, pinned_rules, require_idle,
    save_checkpoint, save_head, staged_text, store, view,
};
use narrative_core::ContentHash;
use narrative_project::Project;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read};
use uuid::Uuid;

const MAX_EVENT_BYTES: u64 = 128 * 1024;
const MAX_EVENTS: usize = 256;

#[derive(Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
enum Event {
    Delta { text: String },
    Complete,
    Incomplete,
}

#[derive(Serialize)]
struct ApprovedStage {
    schema_version: FormatVersion<1>,
    id: Uuid,
    preview: Preview,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    external: bool,
}

pub fn submit_external(
    project: &Project,
    id: Uuid,
    approval: &ContentHash,
    text: &str,
) -> Result<ArtifactRef> {
    let _lock = project.generation_storage().lock_execution(id)?;
    let mut state = load(project, id)?;
    require_idle(&state)?;
    let preview = checked_preview(project, &state, approval)?;
    if text.is_empty() || text.len() > preview.max_new_output_units {
        return Err(Error::InvalidChunk);
    }
    let index = preview.stage - 1;
    let run_id = record_approval(project, &mut state, preview, true)?;
    let mut draft = staged_text(project, &state, index)?.unwrap_or_default();
    draft.push_str(text);
    spend_output(&mut state, text.len())?;
    finish(
        project,
        &mut state,
        run_id,
        index,
        &draft,
        Some("External draft".into()),
    )
}

/// Read a local mock stream. A process can inspect or cancel the run between events.
pub fn run_mock(
    project: &Project,
    id: Uuid,
    approval: &ContentHash,
    input: impl BufRead,
) -> Result<super::View> {
    let (mut state, run_id, index, available) = {
        let _lock = project.generation_storage().lock_execution(id)?;
        let mut state = load(project, id)?;
        require_idle(&state)?;
        let preview = checked_preview(project, &state, approval)?;
        let index = preview.stage - 1;
        if matches!(
            state.checkpoint.stages[index].progress,
            StageProgress::Pending
        ) {
            state.checkpoint.stages[index].progress = StageProgress::Incomplete {
                partial_sha256: None,
            };
        }
        let available = preview.max_new_output_units;
        let run_id = record_approval(project, &mut state, preview, false)?;
        state.head.active_run = Some(run_id);
        save_checkpoint(project, &mut state)?;
        (state, run_id, index, available)
    };
    let result = collect(project, &mut state, run_id, index, available, input);
    // A canceled writer must never clear a later run's marker or publish a result.
    let mut latest = load(project, id)?;
    if latest.head.active_run == Some(run_id) {
        latest.head.active_run = None;
        match save_head(project, &mut latest) {
            Ok(()) | Err(Error::Changed) => {}
            Err(error) => return Err(error),
        }
    }
    match result {
        Ok(()) | Err(Error::Changed) => view(project, load(project, id)?),
        Err(error) => Err(error),
    }
}

fn checked_preview(project: &Project, state: &State, approval: &ContentHash) -> Result<Preview> {
    let preview = build_preview(project, state)?;
    if preview.approval_sha256 != *approval {
        return Err(Error::ApprovalRequired);
    }
    Ok(preview)
}

fn record_approval(
    project: &Project,
    state: &mut State,
    preview: Preview,
    external: bool,
) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let index = preview.stage - 1;
    let approval = ApprovedStage {
        schema_version: FormatVersion,
        id,
        preview,
        external,
    };
    state.checkpoint.stages[index]
        .dependencies
        .push(ArtifactRef {
            id,
            sha256: store(project, &approval)?,
        });
    Ok(id)
}

fn spend_output(state: &mut State, bytes: usize) -> Result<()> {
    let remaining = state
        .checkpoint
        .remaining_tokens
        .as_mut()
        .ok_or(Error::InvalidArtifact)?;
    *remaining = remaining
        .checked_sub(bytes as u64)
        .ok_or(Error::InvalidArtifact)?;
    Ok(())
}

fn collect(
    project: &Project,
    state: &mut State,
    run_id: Uuid,
    index: usize,
    mut available: usize,
    mut input: impl BufRead,
) -> Result<()> {
    let mut draft = staged_text(project, state, index)?.unwrap_or_default();
    let mut line = Vec::new();
    for _ in 0..MAX_EVENTS {
        line.clear();
        if input
            .by_ref()
            .take(MAX_EVENT_BYTES + 1)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        if line.len() as u64 > MAX_EVENT_BYTES {
            return Err(Error::EventTooLarge);
        }
        match serde_json::from_slice::<Event>(&line)? {
            Event::Delta { text } => {
                if text.is_empty() || text.len() > available {
                    return Err(Error::InvalidChunk);
                }
                available -= text.len();
                spend_output(state, text.len())?;
                draft.push_str(&text);
                let partial = project
                    .generation_storage()
                    .put_artifact(draft.as_bytes())?;
                state.checkpoint.stages[index].progress = StageProgress::Incomplete {
                    partial_sha256: Some(partial),
                };
                save_checkpoint(project, state)?;
            }
            Event::Complete => {
                return finish(project, state, run_id, index, &draft, None).map(|_| ());
            }
            Event::Incomplete => return Ok(()),
        }
    }
    Err(Error::TooManyEvents)
}

fn finish(
    project: &Project,
    state: &mut State,
    run_id: Uuid,
    index: usize,
    draft: &str,
    label: Option<String>,
) -> Result<ArtifactRef> {
    pinned_rules(project, state)?;
    compile_stage(project, state, index, 1, 0)?;
    let scope = match state.checkpoint.stages[index].target {
        GenerationTarget::Chapter { .. } => None,
        GenerationTarget::Scene { .. } => Some(1),
    };
    project.validate_generated_unit(draft, scope)?;
    let markdown_sha256 = project
        .generation_storage()
        .put_artifact(draft.as_bytes())?;
    let content = match scope {
        Some(_) => DraftContent::CreateScene { markdown_sha256 },
        None => DraftContent::CreateChapter { markdown_sha256 },
    };
    let parents = index
        .checked_sub(1)
        .map(
            |previous| match &state.checkpoint.stages[previous].progress {
                StageProgress::Completed { candidate, .. } => Ok(candidate.clone()),
                _ => Err(Error::InvalidArtifact),
            },
        )
        .transpose()?
        .into_iter()
        .collect::<Vec<_>>();
    let stage = &mut state.checkpoint.stages[index];
    stage.dependencies.extend(parents.iter().cloned());
    let proposal = DraftProposal {
        schema_version: FormatVersion,
        id: Uuid::new_v4(),
        session_id: state.head.id,
        scope_id: state.plan.scope_id,
        label,
        parents,
        run_id,
        dependencies: stage.dependencies.clone(),
        content,
    };
    let reference = ArtifactRef {
        id: proposal.id,
        sha256: store(project, &proposal)?,
    };
    stage.progress = StageProgress::Completed {
        candidate: reference.clone(),
        actual_words: u32::try_from(draft.split_whitespace().count())
            .map_err(|_| Error::InvalidArtifact)?,
        provisional_state_sha256: None,
        accepted_revision: None,
    };
    state.head.active_run = None;
    save_checkpoint(project, state)?;
    Ok(reference)
}
