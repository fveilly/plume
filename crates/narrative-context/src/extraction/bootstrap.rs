pub mod external;
mod reconcile;
pub mod review;

use super::{
    CATEGORIES, Catalog, Error as ExtractionError, Limits, ReplyKind, compile_chapter_packet, hash,
    reply_fingerprint, run_mock,
};
use narrative_core::{ContentHash, Locale};
use narrative_project::{
    Error as ProjectError, Project, RevisionBinding, WorkflowStorage,
    canon::SceneRef,
    extraction::{
        ArtifactRef, Category, CoverageReason, FormatVersion, RejectedRecord, SceneArtifact,
        SourceStatus,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const EMPTY_REPLY: &str = r#"{"schema_version":1,"candidates":[]}"#;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Extraction(#[from] ExtractionError),
    #[error("invalid bootstrap JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("choose one or more distinct chapter numbers with extraction scenes")]
    EmptyOrDuplicateScope,
    #[error("the bootstrap record does not match the project, run or checkpoint")]
    InvalidCheckpoint,
    #[error("approve the exact saved bootstrap plan digest before running")]
    ApprovalRequired,
    #[error("the scene inputs changed; refresh the bootstrap plan before resuming")]
    ChangedPlan,
    #[error(
        "fixture replies must name scenes in the saved plan and the scene limit must be positive"
    )]
    InvalidRunScope,
    #[error(
        "select a current unresolved mention and an exact catalog choice from its possibilities"
    )]
    InvalidIdentityReview,
    #[error("the candidate or its exact evidence is outside this review or no longer current")]
    InvalidReview,
    #[error("provide an author and up to 32 distinct candidate dispositions")]
    InvalidReviewSpec,
    #[error(
        "a refactor requires current, approved evidence that supports the exact successor and its new dependency edges"
    )]
    InvalidRefactor,
    #[error("the scene already has a different result in this run")]
    SceneAlreadyCompleted,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    pub id: Uuid,
    previous_plan_sha256: Option<ContentHash>,
    chapters: Option<BTreeSet<Uuid>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scene_scope: Option<Vec<SceneRef>>,
    limits: Limits,
    locale: Locale,
    categories: Vec<Category>,
    pub units: Vec<Unit>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub scene: SceneRef,
    source_status: Option<SourceStatus>,
    pub request_sha256: Option<ContentHash>,
    input_units: Option<usize>,
    blocked: Option<CoverageReason>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Checkpoint {
    request_sha256: ContentHash,
    reply_sha256: ContentHash,
    fingerprint: ContentHash,
    #[serde(default)]
    external: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    addressed_mock: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Head {
    schema_version: FormatVersion<1>,
    plan_sha256: ContentHash,
    progress: Progress,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    completed: BTreeMap<Uuid, Checkpoint>,
    failed: BTreeMap<Uuid, CoverageReason>,
    archived: BTreeMap<Uuid, Vec<Checkpoint>>,
    identity_reviews: BTreeMap<Uuid, Vec<reconcile::IdentityReview>>,
    #[serde(default)]
    reviews: Vec<review::Receipt>,
}

#[derive(Debug, Serialize)]
pub struct View {
    pub plan: Plan,
    pub plan_sha256: ContentHash,
    pub estimate: Estimate,
    pub coverage: Vec<SceneCoverage>,
    pub unplanned_scenes: Vec<SceneRef>,
    pub reconciliation: reconcile::Reconciliation,
}

#[derive(Debug, Serialize)]
pub struct Estimate {
    input_units: u128,
    output_units_cap: u128,
    runnable_scenes: usize,
    cost: u32,
    route: &'static str,
}

#[derive(Debug, Serialize)]
pub struct SceneCoverage {
    scene: SceneRef,
    current_scene: Option<SceneRef>,
    result_scene: Option<SceneRef>,
    status: Status,
    reason: Option<CoverageReason>,
    dependency_fingerprint: Option<ContentHash>,
    pending_reviews: Vec<ArtifactRef>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    rejected_records: Vec<RejectedRecord>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Unscanned,
    Completed,
    Partial,
    Skipped,
    Failed,
    Stale,
}

pub fn prepare(project: &Project, chapters: &[usize], limits: Limits) -> Result<View, Error> {
    let project = project.reopen()?;
    let manifest = project.manifest()?;
    let selected = chapters
        .iter()
        .map(|&ordinal| {
            ordinal
                .checked_sub(1)
                .and_then(|index| manifest.chapters.get(index))
                .map(|chapter| chapter.document_id)
                .ok_or(ProjectError::UnknownChapter(ordinal))
        })
        .collect::<Result<BTreeSet<_>, _>>()?;
    if chapters.len() != selected.len() {
        return Err(Error::EmptyOrDuplicateScope);
    }
    let chapters = (!selected.is_empty()).then_some(selected);
    let plan = compile(&project, chapters, None, limits, None)?;
    if plan.units.is_empty() {
        return Err(Error::EmptyOrDuplicateScope);
    }
    save(&project, plan, Progress::default())
}

/// Prepare an incremental run on the exact current scenes selected by a committed edit.
pub fn prepare_scenes(
    project: &Project,
    scenes: Vec<SceneRef>,
    limits: Limits,
) -> Result<View, Error> {
    let project = project.reopen()?;
    let chapters = scenes
        .iter()
        .map(|scene| scene.source.document_id)
        .collect();
    let plan = compile(&project, Some(chapters), Some(scenes), limits, None)?;
    if plan.units.is_empty() {
        return Err(Error::EmptyOrDuplicateScope);
    }
    save(&project, plan, Progress::default())
}

pub fn inspect(project: &Project, id: Uuid) -> Result<View, Error> {
    let project = project.reopen()?;
    let (plan, head, _) = load(&project, id)?;
    view(&project, plan, &head)
}

/// Stage a bounded local v2 reply against one exact scene in a saved plan.
pub fn stage_addressed_mock(
    project: &Project,
    run: Uuid,
    scene: Uuid,
    request: &ContentHash,
    reply: &str,
) -> Result<external::Receipt, Error> {
    external::submit_reply(
        project,
        run,
        scene,
        request,
        reply,
        ReplyKind::AddressedMock,
    )
}

pub fn runs(project: &Project) -> Result<Vec<Uuid>, Error> {
    Ok(project.extraction_bootstrap_storage().ids()?)
}

#[derive(Debug, Serialize)]
pub struct CoverageView {
    pub plan_id: Uuid,
    pub plan_sha256: ContentHash,
    pub estimate: Estimate,
    pub coverage: Vec<SceneCoverage>,
    pub unplanned_scenes: Vec<SceneRef>,
}

pub fn coverage(project: &Project, id: Uuid) -> Result<CoverageView, Error> {
    let View {
        plan,
        plan_sha256,
        estimate,
        coverage,
        unplanned_scenes,
        ..
    } = inspect(project, id)?;
    Ok(CoverageView {
        plan_id: plan.id,
        plan_sha256,
        estimate,
        coverage,
        unplanned_scenes,
    })
}

pub fn refresh(project: &Project, id: Uuid) -> Result<View, Error> {
    let project = project.reopen()?;
    let _execution = project.extraction_bootstrap_storage().lock_execution(id)?;
    let (plan, mut head, _) = load(&project, id)?;
    let plan = compile(
        &project,
        plan.chapters,
        plan.scene_scope,
        plan.limits,
        Some(head.plan_sha256),
    )?;
    head.progress.failed.clear();
    save(&project, plan, head.progress)
}

pub fn review_identity(
    project: &Project,
    id: Uuid,
    candidate: &ContentHash,
    link_to: Option<Uuid>,
) -> Result<View, Error> {
    let project = project.reopen()?;
    let storage = project.extraction_bootstrap_storage();
    let _execution = storage.lock_execution(id)?;
    let (plan, mut head, expected) = load(&project, id)?;
    let report = view(&project, plan, &head)?;
    let review = report.reconciliation.review_identity(candidate, link_to)?;
    let reference = review.candidate.clone();
    let history = head
        .progress
        .identity_reviews
        .entry(review.candidate.id)
        .or_default();
    if history.last() != Some(&review) {
        history.push(review);
        let saved = storage.replace_checked(id, &expected, &serde_json::to_vec(&head)?, || {
            let (_, current) = review::find(&project, &head, candidate)
                .map_err(|_| ProjectError::StaleExtraction)?;
            let reviews =
                review::ReviewIndex::load(&project).map_err(|_| ProjectError::StaleExtraction)?;
            if !current || !reviews.status(&reference).open() {
                return Err(ProjectError::StaleExtraction);
            }
            Ok(())
        })?;
        if !saved {
            return Err(Error::InvalidCheckpoint);
        }
    }
    view(&project, report.plan, &head)
}

pub fn resume_mock(
    project: &Project,
    id: Uuid,
    approved: &ContentHash,
    replies: &BTreeMap<Uuid, serde_json::Value>,
    max_scenes: usize,
) -> Result<View, Error> {
    let project = project.reopen()?;
    let storage = project.extraction_bootstrap_storage();
    let _execution = storage.lock_execution(id)?;
    let (plan, mut head, mut expected) = load(&project, id)?;
    if &head.plan_sha256 != approved {
        return Err(Error::ApprovalRequired);
    }
    if max_scenes == 0
        || replies
            .keys()
            .any(|id| !plan.units.iter().any(|unit| unit.scene.scene_id == *id))
    {
        return Err(Error::InvalidRunScope);
    }
    let current = current_units(&project, &plan)?;
    if plan.units.len() != current.len()
        || plan.units.iter().any(|unit| {
            current.get(&unit.scene.scene_id).is_none_or(|now| {
                now.scene != unit.scene || now.request_sha256 != unit.request_sha256
            })
        })
    {
        return Err(Error::ChangedPlan);
    }
    for (unit, request) in plan
        .units
        .iter()
        .filter_map(|unit| {
            let request = unit.request_sha256.as_ref()?;
            (unit.blocked.is_none()
                && head
                    .progress
                    .completed
                    .get(&unit.scene.scene_id)
                    .is_none_or(|done| &done.request_sha256 != request))
            .then_some((unit, request))
        })
        .take(max_scenes)
        .collect::<Vec<_>>()
    {
        let scene_id = unit.scene.scene_id;
        let reply = replies
            .get(&scene_id)
            .map(serde_json::to_string)
            .transpose()?
            .unwrap_or_else(|| EMPTY_REPLY.into());
        match run_mock(&project, &unit.scene, plan.limits, request, &reply) {
            Ok(result) => {
                let previous = head.progress.completed.insert(
                    scene_id,
                    Checkpoint {
                        request_sha256: request.clone(),
                        reply_sha256: ContentHash::of(reply.as_bytes()),
                        fingerprint: result.artifact.result.dependency_fingerprint,
                        external: false,
                        addressed_mock: false,
                    },
                );
                if let Some(previous) = previous {
                    head.progress
                        .archived
                        .entry(scene_id)
                        .or_default()
                        .push(previous);
                }
                head.progress.failed.remove(&scene_id);
            }
            Err(error) => {
                let reason = match error {
                    ExtractionError::OutputBudget { .. } => CoverageReason::BudgetLimit,
                    ExtractionError::Json(_) | ExtractionError::InvalidEvidence(_) => {
                        CoverageReason::InvalidEvidence
                    }
                    other => return Err(other.into()),
                };
                head.progress.failed.insert(scene_id, reason);
            }
        }
        expected = publish_head(&storage, id, &expected, &head)?;
    }
    view(&project, plan, &head)
}

fn publish_head(
    storage: &WorkflowStorage<'_>,
    id: Uuid,
    expected: &ContentHash,
    head: &Head,
) -> Result<ContentHash, Error> {
    let bytes = serde_json::to_vec(head)?;
    if !storage.replace(id, expected, &bytes)? {
        return Err(Error::InvalidCheckpoint);
    }
    Ok(ContentHash::of(&bytes))
}

fn compile(
    project: &Project,
    chapters: Option<BTreeSet<Uuid>>,
    scene_scope: Option<Vec<SceneRef>>,
    limits: Limits,
    previous_plan_sha256: Option<ContentHash>,
) -> Result<Plan, Error> {
    if limits.input_cap == 0 || limits.output_cap == 0 {
        return Err(ExtractionError::InvalidBudget.into());
    }
    let mut plan = Plan {
        schema_version: FormatVersion,
        project_id: project.config().project_id,
        id: Uuid::new_v4(),
        previous_plan_sha256,
        chapters,
        scene_scope,
        limits,
        locale: project.config().source_locale.clone(),
        categories: CATEGORIES.to_vec(),
        units: Vec::new(),
    };
    plan.units = scan(project, &plan)?;
    if let Some(scope) = &plan.scene_scope
        && (scope.len() != plan.units.len()
            || plan.units.iter().any(|unit| !scope.contains(&unit.scene)))
    {
        return Err(Error::ChangedPlan);
    }
    Ok(plan)
}

fn scan(project: &Project, plan: &Plan) -> Result<Vec<Unit>, Error> {
    let mut units = Vec::new();
    let catalog = Catalog::load(project)?;
    let scope: Option<BTreeSet<_>> = plan.scene_scope.as_ref().map(|scenes| {
        scenes
            .iter()
            .map(|scene| (scene.source.document_id, scene.scene_id))
            .collect()
    });
    for chapter in project.manifest()?.chapters {
        if plan
            .chapters
            .as_ref()
            .is_some_and(|ids| !ids.contains(&chapter.document_id))
        {
            continue;
        }
        let Some(revision) = chapter.latest() else {
            continue;
        };
        let source = RevisionBinding::new(chapter.document_id, revision);
        let frozen = match project.chapter_by_id(chapter.document_id) {
            Ok(frozen) => Some((project.extraction_source_status(&frozen)?, frozen)),
            Err(error) if unavailable(&error) => None,
            Err(error) => return Err(error.into()),
        };
        for scene in &revision.scenes {
            if scope
                .as_ref()
                .is_some_and(|ids| !ids.contains(&(chapter.document_id, scene.id)))
            {
                continue;
            }
            let scene = SceneRef {
                scene_id: scene.id,
                source: source.clone(),
            };
            let unit = match &frozen {
                Some((status, frozen)) => {
                    let packet = compile_chapter_packet(
                        project,
                        frozen,
                        &scene,
                        plan.limits,
                        &catalog,
                        status,
                    )?;
                    let input_units = packet.estimate.input_tokens;
                    let blocked = if packet.request.blocks.is_empty() {
                        Some(CoverageReason::MissingInput)
                    } else if input_units > plan.limits.input_cap {
                        Some(CoverageReason::BudgetLimit)
                    } else {
                        None
                    };
                    Unit {
                        scene,
                        source_status: Some(packet.source_status),
                        request_sha256: Some(packet.request_sha256),
                        input_units: Some(input_units),
                        blocked,
                    }
                }
                None => Unit {
                    scene,
                    source_status: None,
                    request_sha256: None,
                    input_units: None,
                    blocked: Some(CoverageReason::MissingInput),
                },
            };
            units.push(unit);
        }
    }
    Ok(units)
}

fn unavailable(error: &ProjectError) -> bool {
    matches!(
        error,
        ProjectError::UnindexedChapter(_) | ProjectError::UnresolvedSceneLayout(_)
    ) || matches!(error, ProjectError::Io { source, .. }
            if source.kind() == std::io::ErrorKind::NotFound)
}

fn current_units(project: &Project, plan: &Plan) -> Result<BTreeMap<Uuid, Unit>, Error> {
    Ok(scan(project, plan)?
        .into_iter()
        .map(|unit| (unit.scene.scene_id, unit))
        .collect())
}

fn save(project: &Project, plan: Plan, progress: Progress) -> Result<View, Error> {
    let storage = project.extraction_bootstrap_storage();
    let head = Head {
        schema_version: FormatVersion,
        plan_sha256: storage.put_artifact(&serde_json::to_vec(&plan)?)?,
        progress,
    };
    let view = view(project, plan, &head)?;
    storage.create(view.plan.id, &serde_json::to_vec(&head)?)?;
    Ok(view)
}

fn load(project: &Project, id: Uuid) -> Result<(Plan, Head, ContentHash), Error> {
    let storage = project.extraction_bootstrap_storage();
    let bytes = storage.read(id)?;
    let head: Head = serde_json::from_slice(&bytes)?;
    let plan: Plan = serde_json::from_slice(&storage.artifact(&head.plan_sha256)?)?;
    if plan.id != id || plan.project_id != project.config().project_id {
        return Err(Error::InvalidCheckpoint);
    }
    Ok((plan, head, ContentHash::of(&bytes)))
}

fn view(project: &Project, plan: Plan, head: &Head) -> Result<View, Error> {
    let current = current_units(project, &plan)?;
    let mut coverage = Vec::new();
    let mut evidence = Vec::<(&SceneArtifact, bool)>::new();
    let artifacts = head
        .progress
        .completed
        .iter()
        .map(|(&id, checkpoint)| Ok((id, load_artifact(project, id, checkpoint)?)))
        .collect::<Result<BTreeMap<_, _>, Error>>()?;
    let mut planned_ids = BTreeSet::new();
    let mut estimate = Estimate {
        input_units: 0,
        output_units_cap: 0,
        runnable_scenes: 0,
        cost: 0,
        route: "offline_fixture",
    };
    for unit in &plan.units {
        let id = unit.scene.scene_id;
        planned_ids.insert(id);
        let now = current.get(&id);
        let artifact = artifacts.get(&id);
        let exact_plan = now.is_some_and(|now| {
            now.scene == unit.scene && now.request_sha256 == unit.request_sha256
        });
        let exact_result =
            head.progress
                .completed
                .get(&id)
                .zip(artifact)
                .is_some_and(|(done, artifact)| {
                    Some(&done.request_sha256) == unit.request_sha256.as_ref()
                        && artifact.scene == unit.scene
                });
        let failed = head.progress.failed.get(&id).copied();
        let status = if !exact_plan {
            Status::Stale
        } else if let Some(reason) = unit.blocked {
            coverage.push(scene_coverage(
                unit,
                now,
                Status::Skipped,
                Some(reason),
                artifact,
            ));
            if let Some(artifact) = artifact {
                evidence.push((artifact, false));
            }
            continue;
        } else if exact_result {
            if artifact.is_some_and(SceneArtifact::is_partial) {
                Status::Partial
            } else {
                Status::Completed
            }
        } else if failed.is_some() {
            Status::Failed
        } else if artifact.is_some() {
            Status::Stale
        } else {
            Status::Unscanned
        };
        if exact_plan && !exact_result {
            estimate.runnable_scenes += 1;
            estimate.input_units += unit.input_units.unwrap_or_default() as u128;
            estimate.output_units_cap += plan.limits.output_cap as u128;
        }
        if let Some(artifact) = artifact {
            evidence.push((artifact, exact_plan && exact_result));
        }
        coverage.push(scene_coverage(unit, now, status, failed, artifact));
    }
    for (id, artifact) in &artifacts {
        if !planned_ids.contains(id) {
            evidence.push((artifact, false));
            coverage.push(SceneCoverage {
                scene: artifact.scene.clone(),
                current_scene: None,
                result_scene: Some(artifact.scene.clone()),
                status: Status::Stale,
                reason: Some(CoverageReason::MissingInput),
                dependency_fingerprint: Some(artifact.result.dependency_fingerprint.clone()),
                pending_reviews: Vec::new(),
                rejected_records: artifact
                    .addressed_reply
                    .as_ref()
                    .map(|reply| reply.rejected.clone())
                    .unwrap_or_default(),
            });
        }
    }
    let archived = head
        .progress
        .archived
        .iter()
        .flat_map(|(&id, checkpoints)| checkpoints.iter().map(move |checkpoint| (id, checkpoint)))
        .map(|(id, checkpoint)| load_artifact(project, id, checkpoint))
        .collect::<Result<Vec<_>, _>>()?;
    evidence.extend(archived.iter().map(|artifact| (artifact, false)));
    let unplanned_scenes = current
        .into_iter()
        .filter(|(id, _)| !planned_ids.contains(id))
        .map(|(_, unit)| unit.scene)
        .collect();
    let reviews = review::ReviewIndex::load(project)?;
    for scene in &mut coverage {
        scene
            .pending_reviews
            .retain(|reference| reviews.status(reference).pending());
    }
    Ok(View {
        plan,
        plan_sha256: head.plan_sha256.clone(),
        estimate,
        coverage,
        unplanned_scenes,
        reconciliation: reconcile::collect(
            project,
            &evidence,
            &head.progress.identity_reviews,
            &reviews,
        )?,
    })
}

fn load_artifact(
    project: &Project,
    scene: Uuid,
    checkpoint: &Checkpoint,
) -> Result<SceneArtifact, Error> {
    let kind = match (checkpoint.external, checkpoint.addressed_mock) {
        (false, false) => ReplyKind::Mock,
        (true, false) => ReplyKind::External,
        (false, true) => ReplyKind::AddressedMock,
        (true, true) => return Err(Error::InvalidCheckpoint),
    };
    if reply_fingerprint(&checkpoint.request_sha256, &checkpoint.reply_sha256, kind)?
        != checkpoint.fingerprint
    {
        return Err(Error::InvalidCheckpoint);
    }
    let artifact = project
        .cached_scene_extraction(&checkpoint.fingerprint)?
        .ok_or_else(|| ProjectError::UnknownExtractionArtifact(checkpoint.fingerprint.clone()))?;
    if artifact.scene.scene_id != scene
        || artifact
            .addressed_reply
            .as_ref()
            .map(|reply| ContentHash::of(reply.raw_json.as_bytes()))
            != checkpoint
                .addressed_mock
                .then(|| checkpoint.reply_sha256.clone())
    {
        return Err(Error::InvalidCheckpoint);
    }
    Ok(artifact)
}

fn scene_coverage(
    unit: &Unit,
    current: Option<&Unit>,
    status: Status,
    reason: Option<CoverageReason>,
    artifact: Option<&SceneArtifact>,
) -> SceneCoverage {
    SceneCoverage {
        scene: unit.scene.clone(),
        current_scene: current.map(|now| now.scene.clone()),
        result_scene: artifact.map(|artifact| artifact.scene.clone()),
        status,
        reason,
        dependency_fingerprint: artifact
            .map(|artifact| artifact.result.dependency_fingerprint.clone()),
        pending_reviews: artifact
            .filter(|_| matches!(status, Status::Completed | Status::Partial))
            .map(|artifact| artifact.coverage.pending_reviews.clone())
            .unwrap_or_default(),
        rejected_records: artifact
            .and_then(|artifact| artifact.addressed_reply.as_ref())
            .map(|reply| reply.rejected.clone())
            .unwrap_or_default(),
    }
}
