use super::{
    Error, ReviewBinding,
    audit::{self, ReviewRole},
    current_review,
};
use crate::context::{self, Mode, Replay, Selection, Spec};
use narrative_core::ContentHash;
use narrative_project::{Project, TranslationTrack, specialist::Binding};
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Translate,
    BilingualAudit,
    PrivateContinuityAudit,
    NativeLiteraryReview,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestedBy {
    Workflow,
    Selection,
}

/// Every pass the pair needs, each listed once however many ways it was asked
/// for. Planning sends nothing and approves nothing.
#[derive(Debug, Serialize)]
pub struct StagePlan {
    pub review_sha256: ContentHash,
    pub binding: ReviewBinding,
    pub stages: Vec<PlannedStage>,
    /// Groups a report must still account for although only one side has text.
    pub unpaired_groups: Vec<Uuid>,
    pub pending_requests: usize,
    pub pending_input_bytes: usize,
}

#[derive(Debug, Serialize)]
pub struct PlannedStage {
    pub stage: Stage,
    /// The specialist that can carry the pass out. The private continuity and
    /// native reviews stay with their local reviewer.
    pub role: Option<Binding>,
    pub requested_by: Vec<RequestedBy>,
    /// The target revision, or the active audits, that already cover the pass.
    pub recorded: Vec<ContentHash>,
    /// What is left to send. Empty once the pass is recorded.
    pub requests: Vec<PlannedRequest>,
}

#[derive(Debug, Serialize)]
pub struct PlannedRequest {
    pub group_id: Uuid,
    pub request_sha256: ContentHash,
    pub replay: Replay,
    pub input_bytes: usize,
}

/// Merges the translation roles chosen for a review with the passes the
/// workflow requires. Choosing roles can neither repeat nor remove a pass.
pub fn stage_plan(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
    selected: &[String],
    input_cap: usize,
    max_examples: usize,
) -> Result<StagePlan, Error> {
    let modes = [Mode::Draft, Mode::BilingualAudit];
    if let Some(unknown) = selected
        .iter()
        .find(|id| !modes.iter().any(|mode| mode.role_id() == id.as_str()))
    {
        return Err(Error::UnknownRole(unknown.clone()));
    }
    let state = current_review(project, track, alignment)?;
    let active = audit::active_audits(project, track, &state)?;
    let role = |mode: Mode| {
        project
            .load_specialist(mode.role_id())
            .map(|role| role.binding().clone())
            .map_err(context::Error::from)
    };
    let requested_by = |mode: Mode| {
        let chosen = selected.iter().any(|id| id == mode.role_id());
        [RequestedBy::Workflow]
            .into_iter()
            .chain(chosen.then_some(RequestedBy::Selection))
            .collect()
    };

    let mut stages = vec![PlannedStage {
        stage: Stage::Translate,
        role: Some(role(Mode::Draft)?),
        requested_by: requested_by(Mode::Draft),
        recorded: vec![state.binding.target.sha256.clone()],
        requests: Vec::new(),
    }];
    for review in state.required_roles() {
        let recorded = active
            .iter()
            .filter(|audit| audit.role == review)
            .map(|audit| audit.sha256.clone())
            .collect::<Vec<_>>();
        stages.push(match review {
            ReviewRole::Bilingual => PlannedStage {
                stage: Stage::BilingualAudit,
                role: Some(role(Mode::BilingualAudit)?),
                requested_by: requested_by(Mode::BilingualAudit),
                requests: if recorded.is_empty() {
                    state
                        .bilingual_groups()
                        .map(|group_id| {
                            let packet = context::build(
                                project,
                                track,
                                Spec {
                                    mode: Mode::BilingualAudit,
                                    selection: Selection::AlignedGroup {
                                        alignment: alignment.clone(),
                                        group_id,
                                    },
                                    input_cap,
                                    max_examples,
                                },
                            )?;
                            Ok(PlannedRequest {
                                group_id,
                                request_sha256: packet.request_sha256,
                                replay: packet.replay,
                                input_bytes: packet.input_bytes,
                            })
                        })
                        .collect::<Result<_, context::Error>>()?
                } else {
                    Vec::new()
                },
                recorded,
            },
            ReviewRole::PrivateContinuity | ReviewRole::NativeLiterary => PlannedStage {
                stage: if review == ReviewRole::PrivateContinuity {
                    Stage::PrivateContinuityAudit
                } else {
                    Stage::NativeLiteraryReview
                },
                role: None,
                requested_by: vec![RequestedBy::Workflow],
                recorded,
                requests: Vec::new(),
            },
        });
    }
    let paired = state.bilingual_groups().collect::<Vec<_>>();
    let requests = || stages.iter().flat_map(|stage| &stage.requests);
    Ok(StagePlan {
        pending_requests: requests().count(),
        pending_input_bytes: requests().map(|request| request.input_bytes).sum(),
        unpaired_groups: state
            .alignment
            .plan
            .groups
            .iter()
            .map(|group| group.group_id)
            .filter(|group| !paired.contains(group))
            .collect(),
        review_sha256: state.review_sha256,
        binding: state.binding,
        stages,
    })
}
