//! Portable M0 editorial council contracts. Execution policy remains with the host.

use crate::{
    DecisionRef, Project, Revision, RevisionBinding, Scene,
    artifact::FormatVersion,
    dispatch_budget::{AttemptBinding, AttemptId, DispatchBudget, Estimate, Limits},
    knowledge::{FactPin, SourceAnchor},
    specialist::{self, Binding, ContextSource, Disposition, Permission, Permissions, Task},
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    num::NonZeroU8,
};
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

const MAX_STAGES: usize = 16;
const MAX_ATTEMPTS: u8 = 8;
const MAX_FINDINGS: usize = 32;
const MAX_EVIDENCE: usize = 16;
/// How many characters one finding can rely on.
pub const MAX_RELIED_CHARACTERS: usize = 8;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] crate::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("invalid council plan: {0}")]
    Plan(&'static str),
    #[error("approve the exact council plan for this project before opening its budget")]
    Approval,
    #[error("the council review scope does not resolve to the pinned source")]
    Scope,
    #[error("the council review scope is historical")]
    Historical,
    #[error("council run does not match the approved plan, stages or attempts")]
    Run,
    #[error("council finding {0} has invalid evidence, provenance or visibility")]
    Finding(Uuid),
    #[error("author disposition does not match an exact current finding and scope")]
    Disposition,
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub source: RevisionBinding,
    pub target: Target,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Chapter,
    Scene { scene_id: Uuid },
    Selection { scene_id: Uuid, range: ByteRange },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    AuthorOnly,
    ReaderAtScope,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub schema_version: FormatVersion<1>,
    /// Also the stable ID of the shared dispatch ledger.
    pub id: Uuid,
    pub project_id: Uuid,
    pub scope: Scope,
    pub preset_sha256: Option<ContentHash>,
    pub stages: Vec<Stage>,
    pub limits: Limits,
    pub max_parallel: NonZeroU8,
    /// The earlier council this one rechecks on newer text. Its roles that
    /// this plan does not run keep their carried-over findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follows: Option<ContentHash>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    /// The run ID used by every reservation and usage receipt for this stage.
    pub id: Uuid,
    pub purpose: Purpose,
    pub visibility: Visibility,
    pub context_manifest_sha256: ContentHash,
    pub dependency_sha256: ContentHash,
    pub request_sha256: ContentHash,
    pub model: Model,
    pub estimate: Estimate,
    pub reasoning_reserve: u64,
    pub max_attempts: NonZeroU8,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Purpose {
    Specialist {
        role: Binding,
        task: Task,
        permissions: Permissions,
        required_context: BTreeSet<ContextSource>,
    },
    Synthesis,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub connection: String,
    pub model_id: String,
    pub billing: Billing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    Local,
    MeteredApi,
    SubscriptionAllowance,
}

impl Plan {
    pub fn fingerprint(&self) -> Result<ContentHash> {
        self.validate()?;
        fingerprint(self)
    }

    /// Approval and provider eligibility are established by the host. This only opens accounting.
    pub fn open_budget<'a>(
        &self,
        project: &'a Project,
        approved_plan: &ContentHash,
    ) -> Result<DispatchBudget<'a>> {
        if self.project_id != project.config().project_id || self.fingerprint()? != *approved_plan {
            return Err(Error::Approval);
        }
        Ok(project.open_dispatch_budget(self.id, approved_plan.clone(), self.limits)?)
    }

    /// The approved plan's usage, read without creating or rewriting its
    /// ledger.
    pub fn budget_status(
        &self,
        project: &Project,
        approved_plan: &ContentHash,
    ) -> Result<crate::dispatch_budget::Status> {
        if self.project_id != project.config().project_id || self.fingerprint()? != *approved_plan {
            return Err(Error::Approval);
        }
        Ok(project.dispatch_budget_status(self.id, approved_plan.clone(), self.limits)?)
    }

    /// Check the current saved scope before new execution or author action.
    /// Historical budget reconciliation uses the original plan independently.
    pub fn require_current(&self, project: &Project) -> Result<()> {
        if self.project_id != project.config().project_id {
            return Err(Error::Scope);
        }
        let frozen = project
            .chapter_by_id(self.scope.source.document_id)
            .map_err(|error| match error {
                crate::Error::UnknownDocument(_)
                | crate::Error::UnindexedChapter(_)
                | crate::Error::UnresolvedSceneLayout(_) => Error::Historical,
                crate::Error::Io { ref source, .. } if source.kind() == io::ErrorKind::NotFound => {
                    Error::Historical
                }
                other => Error::Project(other),
            })?;
        if self.scope.source
            != RevisionBinding::new(frozen.chapter().document_id, frozen.revision())
        {
            return Err(Error::Historical);
        }
        self.scope
            .target
            .resolve(frozen.revision(), frozen.source())?;
        Ok(())
    }

    fn validate(&self) -> Result<()> {
        if self.id.is_nil()
            || self.project_id.is_nil()
            || self.stages.is_empty()
            || self.stages.len() > MAX_STAGES
            || usize::from(self.max_parallel.get()) > self.stages.len()
        {
            return Err(Error::Plan("invalid stage count, concurrency or identity"));
        }
        if matches!(self.scope.target, Target::Selection { range, .. } if range.start >= range.end)
        {
            return Err(Error::Scope);
        }
        let mut stage_ids = BTreeSet::new();
        let mut role_ids = BTreeSet::new();
        let mut input = 0u128;
        let mut output = 0u128;
        let mut cost = 0u128;
        for (index, stage) in self.stages.iter().enumerate() {
            if stage.id.is_nil()
                || !stage_ids.insert(stage.id)
                || stage.max_attempts.get() > MAX_ATTEMPTS
                || stage.model.connection.trim().is_empty()
                || stage.model.model_id.trim().is_empty()
                || stage.estimate.input_tokens == 0
                || stage.estimate.output_tokens <= stage.reasoning_reserve
                || (self.limits.cost_micros.is_some() && stage.estimate.cost_micros.is_none())
                || (stage.model.billing == Billing::MeteredApi && self.limits.cost_micros.is_none())
            {
                return Err(Error::Plan("invalid stage identity, model or reserve"));
            }
            match &stage.purpose {
                Purpose::Specialist {
                    role,
                    task,
                    permissions,
                    required_context,
                } => {
                    if !specialist::valid_id(&role.id)
                        || !role_ids.insert(role.id.as_str())
                        || !self.scope.target.supports(*task)
                        || !permissions.contains(&Permission::ReportFinding)
                        || !required_context.contains(&ContextSource::ExactScope)
                        || required_context
                            .iter()
                            .any(|source| !permissions.contains(&source.permission()))
                    {
                        return Err(Error::Plan("invalid role, task or context grant"));
                    }
                }
                Purpose::Synthesis => {
                    // This first contract keeps summaries private. Reader reports project findings.
                    if index == 0
                        || index + 1 != self.stages.len()
                        || stage.visibility != Visibility::AuthorOnly
                    {
                        return Err(Error::Plan("synthesis must follow the specialist stages"));
                    }
                }
            }
            input += u128::from(stage.estimate.input_tokens);
            output += u128::from(stage.estimate.output_tokens);
            cost += u128::from(stage.estimate.cost_micros.unwrap_or(0));
        }
        if self.stages.len() as u64 > self.limits.calls
            || input > u128::from(self.limits.input_tokens)
            || output > u128::from(self.limits.output_tokens)
            || self
                .limits
                .cost_micros
                .is_some_and(|cap| cost > u128::from(cap))
        {
            return Err(Error::Plan("the aggregate ceiling cannot fit all stages"));
        }
        Ok(())
    }
}

impl Stage {
    /// Whether the stage's request held something from this source.
    pub fn received(&self, source: ContextSource) -> bool {
        matches!(&self.purpose, Purpose::Specialist { required_context, .. }
            if required_context.contains(&source))
    }
}

impl Target {
    fn supports(&self, task: Task) -> bool {
        matches!(
            (self, task),
            (_, Task::Consult)
                | (Self::Chapter, Task::ReviewChapter)
                | (Self::Scene { .. }, Task::ReviewScene)
                | (Self::Selection { .. }, Task::ReviewSelection)
        )
    }

    /// The bytes of `revision` the target covers, if it exists there.
    pub fn resolve_range(&self, revision: &Revision, text: &str) -> Option<ByteRange> {
        self.resolve(revision, text).ok().map(|(_, range)| range)
    }

    fn resolve<'a>(&self, revision: &'a Revision, text: &str) -> Result<(&'a [Scene], ByteRange)> {
        let (scenes, range) = match *self {
            Self::Chapter => (revision.scenes.as_slice(), (0..text.len()).into()),
            Self::Scene { scene_id } | Self::Selection { scene_id, .. } => {
                let scene = revision
                    .scenes
                    .iter()
                    .find(|scene| scene.id == scene_id)
                    .ok_or(Error::Scope)?;
                let range = match *self {
                    Self::Selection { range, .. } if contains(scene.byte_range, range) => range,
                    Self::Selection { .. } => return Err(Error::Scope),
                    _ => scene.byte_range,
                };
                (std::slice::from_ref(scene), range)
            }
        };
        if range.start >= range.end || range.slice(text).is_none() {
            return Err(Error::Scope);
        }
        Ok((scenes, range))
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub schema_version: FormatVersion<1>,
    pub plan_sha256: ContentHash,
    /// One entry per approved stage, in plan order, including incomplete stages.
    pub stages: Vec<StageRun>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StageRun {
    pub stage_id: Uuid,
    /// Contiguous reservation numbers starting at one for this stage.
    pub attempts: u8,
    pub outcome: Outcome,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Pending,
    Interrupted,
    Failed,
    Completed {
        result_sha256: ContentHash,
        findings: Vec<Finding>,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub id: Uuid,
    pub kind: FindingKind,
    pub category: String,
    pub severity: Severity,
    pub summary: String,
    pub rationale: String,
    pub visibility: Visibility,
    pub evidence: Vec<Anchor>,
    /// What the finding rests on besides the passages it cites, as its
    /// reviewer stated it. A finding without it rests on those alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relies_on: Option<Reliance>,
}

/// Text outside its cited passages that a finding depends on.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Reliance {
    /// The finding judges everything the role read, such as its pacing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whole_text: bool,
    /// Characters whose other appearances the finding compares, named as in
    /// the reviewed text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<String>,
}

impl Reliance {
    /// Keeps what the reviewed text supports: names found in it, once each.
    /// `None` when nothing is left.
    pub fn grounded(whole_text: bool, characters: &[String], text: &str) -> Option<Self> {
        let mut kept: Vec<String> = Vec::new();
        for name in characters.iter().map(|name| name.trim()) {
            if kept.len() < MAX_RELIED_CHARACTERS
                && !kept.iter().any(|known| known == name)
                && mentions(text, name)
            {
                kept.push(name.to_owned());
            }
        }
        (whole_text || !kept.is_empty()).then_some(Self {
            whole_text,
            characters: kept,
        })
    }
}

/// Whether `text` has `name` as whole words, with the same capitals.
fn mentions(text: &str, name: &str) -> bool {
    let name = name.trim().nfc().collect::<String>();
    if name.is_empty() {
        return false;
    }
    let text = text.nfc().collect::<String>();
    text.match_indices(&name).any(|(start, _)| {
        !text[..start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
            && !text[start + name.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    EvidenceConflict,
    LiteraryJudgement,
    ReaderReactionSimulation,
    MarketHypothesis,
    StrengthToPreserve,
    Question,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Advisory,
    Warning,
    Blocking,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub anchor: SourceAnchor,
    pub visibility: Visibility,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorDecision {
    pub schema_version: FormatVersion<1>,
    pub plan_sha256: ContentHash,
    pub stage_id: Uuid,
    pub finding_id: Uuid,
    pub finding_sha256: ContentHash,
    pub disposition: Disposition,
    pub actor: String,
    pub reason: Option<String>,
    /// The saved revision the author saw when deciding, when it is newer
    /// than the reviewed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<RevisionBinding>,
    /// The canon change the author proposed in answer to the finding.
    /// Proposing it approves nothing: the change awaits its own review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<CouncilProposal>,
}

/// A change to the project's canon proposed from a council finding.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CouncilProposal {
    /// A new decision, or a revision of an existing one, in the decision
    /// registry.
    Decision {
        decision_id: Uuid,
        revision: crate::DecisionRevision,
        /// The approved revision the proposal would replace, when it revises
        /// an existing decision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<crate::DecisionRevision>,
    },
}

/// Where a finding's cited evidence stands in the chapter's latest saved
/// revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Carried {
    /// The council reviewed the latest revision.
    Current,
    /// Every cited block is unchanged; its spans are rebound to the latest
    /// revision, in evidence order.
    Moved { sources: Vec<SourceRef> },
    /// A cited block changed or was removed: the finding is stale.
    Changed,
}

/// A council's findings and target, reconciled with the chapter's latest
/// saved revision by block identity.
#[derive(Debug, Serialize)]
pub struct Reconciliation {
    pub latest: RevisionBinding,
    pub findings: BTreeMap<Uuid, Carried>,
    /// Findings whose cited passages are unchanged while other text they
    /// rely on changed: their judgement is worth checking again.
    pub affected: BTreeSet<Uuid>,
    /// Whether any block the council read changed, was added or removed.
    pub scope_changed: bool,
    /// The council's target in the latest revision, if it still exists.
    pub target: Option<Target>,
    /// The narrowest target in the latest revision that covers what changed
    /// within the council's target: the edited and added blocks, and the
    /// blocks around a removed one. A selection when they share a scene.
    /// `None` when nothing the council read changed.
    pub edited: Option<Target>,
}

/// A checked, local view. This is intentionally separate from portable, deserializable records.
pub struct ValidatedRun<'a> {
    plan: &'a Plan,
    run: &'a Run,
}

impl Run {
    /// Validate stored evidence against exact source bytes. Historical snapshots remain inspectable.
    pub fn validate<'a>(&'a self, plan: &'a Plan, project: &Project) -> Result<ValidatedRun<'a>> {
        self.check_plan(plan)?;
        if plan.project_id != project.config().project_id {
            return Err(Error::Scope);
        }
        let manifest = project.manifest()?;
        let binding = &plan.scope.source;
        let revision = manifest
            .chapters
            .iter()
            .chain(&manifest.archived_chapters)
            .find(|chapter| chapter.document_id == binding.document_id)
            .and_then(|chapter| chapter.revision(binding.revision_id))
            .filter(|revision| {
                revision.sha256 == binding.sha256 && revision.scene_layout_resolved()
            })
            .ok_or(Error::Scope)?;
        let text = project.load_snapshot(revision)?;
        let (scenes, range) = plan.scope.target.resolve(revision, &text)?;
        let blocks: HashMap<_, _> = scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .map(|block| (block.id, block.byte_range))
            .collect();
        let mut ids = BTreeSet::new();
        for (stage, result) in plan.stages.iter().zip(&self.stages) {
            let Outcome::Completed { findings, .. } = &result.outcome else {
                continue;
            };
            if findings.len() > MAX_FINDINGS
                || (matches!(stage.purpose, Purpose::Synthesis) && !findings.is_empty())
            {
                return Err(Error::Run);
            }
            for finding in findings {
                let shareable = finding.visibility == Visibility::ReaderAtScope;
                if finding.id.is_nil()
                    || !ids.insert(finding.id)
                    || finding.category.trim().is_empty()
                    || finding.summary.trim().is_empty()
                    || finding.rationale.trim().is_empty()
                    || finding.evidence.is_empty()
                    || finding.evidence.len() > MAX_EVIDENCE
                    || finding.relies_on.as_ref().is_some_and(|relied| {
                        Reliance::grounded(
                            relied.whole_text,
                            &relied.characters,
                            range.slice(&text).unwrap_or_default(),
                        )
                        .as_ref()
                            != Some(relied)
                    })
                    || (shareable && stage.visibility != Visibility::ReaderAtScope)
                {
                    return Err(Error::Finding(finding.id));
                }
                for anchor in &finding.evidence {
                    let source = &anchor.anchor.source;
                    if source.document_id != binding.document_id
                        || source.revision_id != binding.revision_id
                        || source.revision_sha256 != binding.sha256
                        || !contains(range, source.byte_range)
                        || !blocks
                            .get(&source.block_id)
                            .is_some_and(|block| contains(*block, source.byte_range))
                        || !anchor.anchor.is_well_formed()
                        || anchor.anchor.quote.trim().is_empty()
                        || source.byte_range.slice(&text) != Some(anchor.anchor.quote.as_str())
                        || (shareable && anchor.visibility != Visibility::ReaderAtScope)
                    {
                        return Err(Error::Finding(finding.id));
                    }
                }
            }
        }
        Ok(ValidatedRun { plan, run: self })
    }

    /// Verify that recorded attempts used the shared budget. Its ledger stays authoritative.
    pub fn check_budget(&self, plan: &Plan, budget: &DispatchBudget<'_>) -> Result<()> {
        self.check_plan(plan)?;
        if !budget.matches(plan.project_id, plan.id, &self.plan_sha256, plan.limits) {
            return Err(Error::Run);
        }
        let attempts = plan
            .stages
            .iter()
            .zip(&self.stages)
            .flat_map(|(stage, result)| {
                (1..=result.attempts).map(|number| AttemptBinding {
                    id: AttemptId {
                        run_id: stage.id,
                        number,
                    },
                    request_sha256: &stage.request_sha256,
                    estimate: stage.estimate,
                    requires_receipt: number == result.attempts
                        && matches!(result.outcome, Outcome::Completed { .. }),
                })
            });
        Ok(budget.check_attempts(attempts)?)
    }

    fn check_plan(&self, plan: &Plan) -> Result<()> {
        if self.plan_sha256 != plan.fingerprint()? || self.stages.len() != plan.stages.len() {
            return Err(Error::Run);
        }
        for (stage, result) in plan.stages.iter().zip(&self.stages) {
            if result.stage_id != stage.id
                || result.attempts > stage.max_attempts.get()
                || (result.attempts == 0) != matches!(result.outcome, Outcome::Pending)
            {
                return Err(Error::Run);
            }
        }
        Ok(())
    }
}

impl ValidatedRun<'_> {
    /// Return only findings at the caller's exact reader grant, with no private stage metadata.
    pub fn reader_findings(
        &self,
        project_id: Uuid,
        granted_scope: &Scope,
    ) -> impl Iterator<Item = &Finding> {
        let permitted = project_id == self.plan.project_id && granted_scope == &self.plan.scope;
        self.run
            .stages
            .iter()
            .filter(move |_| permitted)
            .filter_map(|stage| match &stage.outcome {
                Outcome::Completed { findings, .. } => Some(findings),
                _ => None,
            })
            .flatten()
            .filter(|finding| finding.visibility == Visibility::ReaderAtScope)
    }

    /// Reconciles the run with the chapter's latest saved revision. A
    /// finding carries over only when every block it cites is unchanged,
    /// by identity and content; edited, ambiguous or removed blocks make it
    /// stale.
    pub fn reconcile(&self, project: &Project) -> Result<Reconciliation> {
        let binding = &self.plan.scope.source;
        let frozen = project
            .chapter_by_id(binding.document_id)
            .map_err(|_| Error::Historical)?;
        let latest = RevisionBinding::new(binding.document_id, frozen.revision());
        if latest == *binding {
            self.plan.require_current(project)?;
        }
        self.reconcile_with(project, latest, frozen.revision(), frozen.source())
    }

    /// Reconciles the run with a given saved revision of its chapter, such
    /// as the one a later council read.
    pub fn reconcile_at(
        &self,
        project: &Project,
        later: &RevisionBinding,
    ) -> Result<Reconciliation> {
        let manifest = project.manifest()?;
        let revision = manifest
            .chapters
            .iter()
            .find(|chapter| {
                chapter.document_id == later.document_id
                    && chapter.document_id == self.plan.scope.source.document_id
            })
            .and_then(|chapter| chapter.revision(later.revision_id))
            .filter(|revision| revision.sha256 == later.sha256 && revision.scene_layout_resolved())
            .ok_or(Error::Historical)?;
        let text = project.load_snapshot(revision)?;
        self.reconcile_with(project, later.clone(), revision, &text)
    }

    fn reconcile_with(
        &self,
        project: &Project,
        latest: RevisionBinding,
        new_revision: &Revision,
        new_text: &str,
    ) -> Result<Reconciliation> {
        let binding = &self.plan.scope.source;
        let findings = self
            .run
            .stages
            .iter()
            .filter_map(|stage| match &stage.outcome {
                Outcome::Completed { findings, .. } => Some(findings),
                _ => None,
            });
        if latest == *binding {
            return Ok(Reconciliation {
                latest,
                findings: findings
                    .flatten()
                    .map(|finding| (finding.id, Carried::Current))
                    .collect(),
                affected: BTreeSet::new(),
                scope_changed: false,
                target: Some(self.plan.scope.target.clone()),
                edited: None,
            });
        }
        let manifest = project.manifest()?;
        let reviewed = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == binding.document_id)
            .and_then(|chapter| chapter.revision(binding.revision_id))
            .filter(|revision| revision.sha256 == binding.sha256)
            .ok_or(Error::Scope)?;
        let old_text = project.load_snapshot(reviewed)?;
        let old_blocks: HashMap<Uuid, &crate::Block> = reviewed
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .map(|block| (block.id, block))
            .collect();
        let new_blocks: HashMap<Uuid, &crate::Block> = new_revision
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .map(|block| (block.id, block))
            .collect();
        // A block carries over when the latest revision has it with the
        // same content; spans inside it shift with it.
        let carry = |source: &SourceRef| -> Option<SourceRef> {
            let old = old_blocks.get(&source.block_id)?;
            let new = new_blocks
                .get(&source.block_id)
                .filter(|new| new.sha256 == old.sha256 && new.kind == old.kind)?;
            let range = source.byte_range;
            if !contains(old.byte_range, range) || range.start >= range.end {
                return None;
            }
            let mut rebound = new_revision.source_ref(binding.document_id, new);
            rebound.byte_range = (new.byte_range.start + (range.start - old.byte_range.start)
                ..new.byte_range.start + (range.end - old.byte_range.start))
                .into();
            (range.slice(&old_text) == rebound.byte_range.slice(new_text)).then_some(rebound)
        };
        let findings = findings.flatten().collect::<Vec<_>>();
        let relying = findings.clone();
        let findings: BTreeMap<_, _> = findings
            .into_iter()
            .map(|finding| {
                let sources = finding
                    .evidence
                    .iter()
                    .map(|anchor| carry(&anchor.anchor.source))
                    .collect::<Option<Vec<_>>>();
                let state = match sources {
                    Some(sources) if !sources.is_empty() => Carried::Moved { sources },
                    _ => Carried::Changed,
                };
                (finding.id, state)
            })
            .collect();
        let target = match self.plan.scope.target {
            Target::Chapter => Some(Target::Chapter),
            Target::Scene { scene_id } => new_revision
                .scenes
                .iter()
                .any(|scene| scene.id == scene_id)
                .then_some(Target::Scene { scene_id }),
            Target::Selection { scene_id, range } => {
                let scene = new_revision
                    .scenes
                    .iter()
                    .find(|scene| scene.id == scene_id);
                // An offset inside an unchanged block moves with that block.
                let edge = |at: usize, end: bool| {
                    let old = old_blocks.values().find(|block| {
                        let range = block.byte_range;
                        range.start <= at && (at < range.end || (end && at == range.end))
                    })?;
                    let new = new_blocks
                        .get(&old.id)
                        .filter(|new| new.sha256 == old.sha256 && new.kind == old.kind)?;
                    Some(new.byte_range.start + (at - old.byte_range.start))
                };
                match (scene, edge(range.start, false), edge(range.end, true)) {
                    (Some(scene), Some(start), Some(end))
                        if scene.byte_range.start <= start
                            && start < end
                            && end <= scene.byte_range.end =>
                    {
                        Some(Target::Selection {
                            scene_id,
                            range: (start..end).into(),
                        })
                    }
                    (Some(_), ..) => Some(Target::Scene { scene_id }),
                    (None, ..) => None,
                }
            }
        };
        let read = |revision: &Revision, text: &str, target: &Target| {
            target.resolve(revision, text).map(|(scenes, range)| {
                scenes
                    .iter()
                    .flat_map(|scene| &scene.blocks)
                    .filter(|block| {
                        block.byte_range.start < range.end && range.start < block.byte_range.end
                    })
                    .map(|block| (block.id, block.sha256.clone()))
                    .collect::<Vec<_>>()
            })
        };
        let before = read(reviewed, &old_text, &self.plan.scope.target)?;
        let after = target
            .as_ref()
            .and_then(|target| read(new_revision, new_text, target).ok());
        let scope_changed = after.as_ref().is_none_or(|after| *after != before);
        // The text that differs, as it was and as it is.
        let differs = |blocks: &[(Uuid, ContentHash)], others: &[(Uuid, ContentHash)]| {
            let others = others.iter().cloned().collect::<HashMap<_, _>>();
            blocks
                .iter()
                .filter(|(id, sha256)| others.get(id) != Some(sha256))
                .map(|(id, _)| *id)
                .collect::<Vec<_>>()
        };
        let after = after.unwrap_or_default();
        let differing = differs(&before, &after)
            .into_iter()
            .filter_map(|id| old_blocks.get(&id)?.byte_range.slice(&old_text))
            .chain(
                differs(&after, &before)
                    .into_iter()
                    .filter_map(|id| new_blocks.get(&id)?.byte_range.slice(new_text)),
            )
            .collect::<Vec<_>>();
        let affected = relying
            .into_iter()
            .filter(|finding| matches!(findings.get(&finding.id), Some(Carried::Moved { .. })))
            .filter(|finding| {
                finding.relies_on.as_ref().is_some_and(|relied| {
                    (relied.whole_text && scope_changed)
                        || (!differing.is_empty()
                            && relied
                                .characters
                                .iter()
                                .flat_map(|name| known_names(project, name))
                                .any(|name| differing.iter().any(|text| mentions(text, &name))))
                })
            })
            .map(|finding| finding.id)
            .collect();
        let edited = target.as_ref().and_then(|target| {
            edited(
                reviewed,
                new_revision,
                &before,
                target.resolve(new_revision, new_text).ok()?,
                target,
            )
        });
        Ok(Reconciliation {
            latest,
            findings,
            affected,
            scope_changed,
            target,
            edited,
        })
    }

    /// Recheck current source before admitting a disposition. This does not grant author authority.
    pub fn check_decision(&self, project: &Project, decision: &AuthorDecision) -> Result<()> {
        if project.config().project_id != self.plan.project_id
            || decision.plan_sha256 != self.run.plan_sha256
            || decision.actor.trim().is_empty()
        {
            return Err(Error::Disposition);
        }
        let finding = self
            .run
            .stages
            .iter()
            .find(|stage| stage.stage_id == decision.stage_id)
            .and_then(|stage| match &stage.outcome {
                Outcome::Completed { findings, .. } => findings
                    .iter()
                    .find(|finding| finding.id == decision.finding_id),
                _ => None,
            })
            .ok_or(Error::Disposition)?;
        if decision.finding_sha256 != finding.fingerprint()? {
            return Err(Error::Disposition);
        }
        // The author decides on what the latest text still shows: the
        // reviewed revision, or a cited passage carried over unchanged.
        match self.reconcile(project)?.findings.get(&finding.id) {
            Some(Carried::Current | Carried::Moved { .. }) => Ok(()),
            _ => Err(Error::Historical),
        }
    }
}

/// The names a character goes by: the one given, with the names and aliases
/// of the catalog entity it alone designates. An ambiguous name stands only
/// for itself.
fn known_names(project: &Project, name: &str) -> Vec<String> {
    let mut names = vec![name.to_owned()];
    if let Ok(crate::NameResolution::Unique { entity_id }) = project.catalog_resolve(name, None)
        && let Ok(entity) = project.catalog_entity(entity_id, None)
    {
        names.extend(entity.metadata.source_names().map(str::to_owned));
    }
    names
}

/// The narrowest target covering what changed between the blocks a
/// council read (`before`, by id and content) and the latest revision's
/// blocks within its target.
fn edited(
    reviewed: &Revision,
    latest: &Revision,
    before: &[(Uuid, ContentHash)],
    (scenes, range): (&[Scene], ByteRange),
    target: &Target,
) -> Option<Target> {
    let read = before.iter().cloned().collect::<HashMap<_, _>>();
    let scene_of = latest
        .scenes
        .iter()
        .flat_map(|scene| {
            scene
                .blocks
                .iter()
                .map(move |block| (block.id, (scene.id, block.byte_range)))
        })
        .collect::<HashMap<_, _>>();
    let mut spans = Vec::new();
    for scene in scenes {
        for block in &scene.blocks {
            let inside = block.byte_range.start < range.end && range.start < block.byte_range.end;
            if inside && read.get(&block.id) != Some(&block.sha256) {
                spans.push((scene.id, block.byte_range));
            }
        }
    }
    // A block removed from a scene where nothing took its place leaves its
    // neighbours in that scene to read again.
    let order = reviewed
        .scenes
        .iter()
        .flat_map(|scene| scene.blocks.iter().map(move |block| (scene.id, block)))
        .filter(|(_, block)| read.contains_key(&block.id))
        .collect::<Vec<_>>();
    let mut around = Vec::new();
    for (index, (scene, block)) in order.iter().enumerate() {
        if scene_of.contains_key(&block.id) || spans.iter().any(|(edited, _)| edited == scene) {
            continue;
        }
        let neighbours = [index.checked_sub(1), index.checked_add(1)];
        for (neighbour_scene, neighbour) in neighbours
            .into_iter()
            .flatten()
            .filter_map(|neighbour| order.get(neighbour))
        {
            if neighbour_scene == scene
                && let Some(found) = scene_of.get(&neighbour.id)
            {
                around.push(*found);
            }
        }
    }
    spans.extend(around);
    let (scene_id, _) = *spans.first()?;
    if spans.iter().all(|(scene, _)| *scene == scene_id) {
        let start = spans.iter().map(|(_, range)| range.start).min()?;
        let end = spans.iter().map(|(_, range)| range.end).max()?;
        return Some(Target::Selection {
            scene_id,
            range: (start..end).into(),
        });
    }
    Some(target.clone())
}

impl Finding {
    pub fn fingerprint(&self) -> Result<ContentHash> {
        fingerprint(self)
    }
}

const PLANS: &str = ".narrative/council/plans";
const RUNS: &str = ".narrative/council/runs";
const REVIEWS: &str = ".narrative/council/reviews";
const DECISIONS: &str = ".narrative/council/decisions";

/// A plan as the host saved it: the portable contract and the author's
/// instruction every specialist stage receives. Each stage's request hash
/// binds the instruction, so the plan fingerprint approves it too.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPlan {
    pub plan: Plan,
    pub instruction: Option<String>,
    /// The findings the author kept or dismissed in earlier councils that
    /// this plan tells their role about. Each stage's request hash binds
    /// what is sent of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settled: Vec<SettledFinding>,
    /// The approved decisions the author shares with the roles that read as
    /// the author. Each stage's request hash binds what is sent of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intent: Vec<DecisionRef>,
    /// The style rules the plan's roles were sent, if any. Plans saved
    /// before this was recorded have none, so nothing tells whether their
    /// style changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_sha256: Option<ContentHash>,
    /// The approved facts the reviewed chapter rests on, as they were. None were sent to a role.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<FactPin>,
}

/// A finding the author kept as intentional or dismissed in an earlier
/// council, on a passage that has not changed since.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SettledFinding {
    /// The role that made the finding, the only one told about it.
    pub role: String,
    pub plan_sha256: ContentHash,
    pub finding_id: Uuid,
    pub disposition: Disposition,
    pub reason: Option<String>,
    pub summary: String,
    pub quote: String,
    /// The first cited span, in the revision the new plan reviews.
    pub source: SourceRef,
}

impl Project {
    /// Saves a plan under its fingerprint, which is also what the author
    /// approves. A plan is written once and never replaced.
    pub fn save_council_plan(&self, saved: &SavedPlan) -> Result<ContentHash> {
        if saved.plan.project_id != self.config().project_id {
            return Err(Error::Scope);
        }
        let sha256 = saved.plan.fingerprint()?;
        crate::storage::mkdir(&self.path(".narrative/council")?)?;
        crate::storage::mkdir(&self.path(PLANS)?)?;
        let path = self.checked_file_path(&format!("{PLANS}/{sha256}.json"))?;
        if crate::storage::metadata(&path)?.is_some() {
            let existing = self.council_plan(&sha256)?;
            if existing.instruction != saved.instruction || existing.settled != saved.settled {
                return Err(Error::Plan(
                    "a different plan is saved under this fingerprint",
                ));
            }
            return Ok(sha256);
        }
        crate::write_json(&path, saved, false)?;
        crate::storage::sync_parent(&path)?;
        Ok(sha256)
    }

    pub fn council_plan(&self, sha256: &ContentHash) -> Result<SavedPlan> {
        let path = self.checked_file_path(&format!("{PLANS}/{sha256}.json"))?;
        let bytes = crate::storage::read(&path, crate::MAX_METADATA_BYTES)?;
        let saved: SavedPlan = serde_json::from_slice(&bytes)?;
        if saved.plan.project_id != self.config().project_id || saved.plan.fingerprint()? != *sha256
        {
            return Err(Error::Approval);
        }
        Ok(saved)
    }

    /// Replaces the run's checkpoint after it was checked against its plan.
    pub fn save_council_run(&self, plan: &Plan, run: &Run) -> Result<()> {
        run.check_plan(plan)?;
        crate::storage::mkdir(&self.path(".narrative/council")?)?;
        crate::storage::mkdir(&self.path(RUNS)?)?;
        let path = self.checked_file_path(&format!("{RUNS}/{}.json", run.plan_sha256))?;
        crate::write_json(&path, run, true)?;
        Ok(crate::storage::sync_parent(&path)?)
    }

    /// Records which saved specialist review each completed stage wrote,
    /// by stage ID, beside the run checkpoint.
    pub fn save_council_reviews(
        &self,
        plan: &Plan,
        reviews: &std::collections::BTreeMap<Uuid, Uuid>,
    ) -> Result<()> {
        if reviews
            .keys()
            .any(|stage| !plan.stages.iter().any(|planned| planned.id == *stage))
        {
            return Err(Error::Plan("unknown stage in council reviews"));
        }
        crate::storage::mkdir(&self.path(".narrative/council")?)?;
        crate::storage::mkdir(&self.path(REVIEWS)?)?;
        let path = self.checked_file_path(&format!("{REVIEWS}/{}.json", plan.fingerprint()?))?;
        crate::write_json(&path, reviews, true)?;
        Ok(crate::storage::sync_parent(&path)?)
    }

    /// Records an author decision on a council finding once it checks
    /// against the exact plan, the validated run and the current source.
    /// Decisions append; the latest for a finding is the one in force.
    pub fn record_council_decision(
        &self,
        plan: &Plan,
        run: &Run,
        decision: AuthorDecision,
    ) -> Result<Vec<AuthorDecision>> {
        run.validate(plan, self)?.check_decision(self, &decision)?;
        let mut decisions = self.council_decisions(plan)?;
        decisions.push(decision);
        crate::storage::mkdir(&self.path(".narrative/council")?)?;
        crate::storage::mkdir(&self.path(DECISIONS)?)?;
        let path = self.checked_file_path(&format!("{DECISIONS}/{}.json", plan.fingerprint()?))?;
        crate::write_json(&path, &decisions, true)?;
        crate::storage::sync_parent(&path)?;
        Ok(decisions)
    }

    /// Every author decision on the findings of a plan's run, oldest first.
    pub fn council_decisions(&self, plan: &Plan) -> Result<Vec<AuthorDecision>> {
        let path = self.checked_file_path(&format!("{DECISIONS}/{}.json", plan.fingerprint()?))?;
        if crate::storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        let bytes = crate::storage::read(&path, crate::MAX_METADATA_BYTES)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// The findings of earlier councils on `source` that the author kept or
    /// dismissed and whose cited passages are unchanged in it, in
    /// manuscript order. A passage where the same role has another finding
    /// the author accepted or deferred is left out: it is open again. A
    /// council whose records no longer check adds nothing.
    pub fn settled_council_findings(
        &self,
        source: &RevisionBinding,
    ) -> Result<Vec<SettledFinding>> {
        let directory = self.path(DECISIONS)?;
        if crate::storage::metadata(&directory)?.is_none() {
            return Ok(Vec::new());
        }
        let mut settled = Vec::new();
        let mut open = Vec::new();
        for entry in crate::storage::at(&directory, std::fs::read_dir(&directory))? {
            let name = crate::storage::at(&directory, entry)?.file_name();
            let Some(sha256) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| name.parse::<ContentHash>().ok())
            else {
                continue;
            };
            let Ok(saved) = self.council_plan(&sha256) else {
                continue;
            };
            if saved.plan.scope.source.document_id != source.document_id {
                continue;
            }
            let Ok(Some(run)) = self.council_run(&saved.plan) else {
                continue;
            };
            let Ok(reconciled) = run
                .validate(&saved.plan, self)
                .and_then(|checked| checked.reconcile(self))
            else {
                continue;
            };
            if reconciled.latest != *source {
                continue;
            }
            let Ok(decisions) = self.council_decisions(&saved.plan) else {
                continue;
            };
            let in_force: BTreeMap<_, _> = decisions
                .into_iter()
                .map(|decision| ((decision.stage_id, decision.finding_id), decision))
                .collect();
            for (stage, result) in saved.plan.stages.iter().zip(&run.stages) {
                let (Purpose::Specialist { role, .. }, Outcome::Completed { findings, .. }) =
                    (&stage.purpose, &result.outcome)
                else {
                    continue;
                };
                for finding in findings {
                    let Some(decision) = in_force.get(&(stage.id, finding.id)) else {
                        continue;
                    };
                    let Some(anchor) = finding.evidence.first().map(|item| &item.anchor) else {
                        continue;
                    };
                    let source = match reconciled.findings.get(&finding.id) {
                        Some(Carried::Current) => anchor.source.clone(),
                        Some(Carried::Moved { sources }) => sources[0].clone(),
                        _ => continue,
                    };
                    match decision.disposition {
                        Disposition::Intentional | Disposition::Dismiss => {
                            settled.push(SettledFinding {
                                role: role.id.clone(),
                                plan_sha256: sha256.clone(),
                                finding_id: finding.id,
                                disposition: decision.disposition,
                                reason: decision.reason.clone(),
                                summary: finding.summary.clone(),
                                quote: anchor.quote.clone(),
                                source,
                            });
                        }
                        Disposition::Accept | Disposition::Defer => {
                            open.push((role.id.clone(), source.byte_range));
                        }
                    }
                }
            }
        }
        settled.retain(|item| {
            !open
                .iter()
                .any(|(role, range)| *role == item.role && *range == item.source.byte_range)
        });
        let place = |item: &SettledFinding| {
            let range = item.source.byte_range;
            (range.start, range.end)
        };
        settled.sort_by(|a, b| {
            place(a)
                .cmp(&place(b))
                .then_with(|| a.role.cmp(&b.role))
                .then_with(|| a.summary.cmp(&b.summary))
                .then_with(|| a.finding_id.cmp(&b.finding_id))
        });
        // The same words settled twice are told once.
        settled.dedup_by(|a, b| {
            a.role == b.role && a.source.byte_range == b.source.byte_range && a.summary == b.summary
        });
        Ok(settled)
    }

    pub fn council_reviews(&self, plan: &Plan) -> Result<std::collections::BTreeMap<Uuid, Uuid>> {
        let path = self.checked_file_path(&format!("{REVIEWS}/{}.json", plan.fingerprint()?))?;
        if crate::storage::metadata(&path)?.is_none() {
            return Ok(Default::default());
        }
        let bytes = crate::storage::read(&path, crate::MAX_METADATA_BYTES)?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn council_run(&self, plan: &Plan) -> Result<Option<Run>> {
        let sha256 = plan.fingerprint()?;
        let path = self.checked_file_path(&format!("{RUNS}/{sha256}.json"))?;
        if crate::storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = crate::storage::read(&path, crate::MAX_METADATA_BYTES)?;
        let run: Run = serde_json::from_slice(&bytes)?;
        run.check_plan(plan)?;
        Ok(Some(run))
    }
}

impl Run {
    /// A run of `plan` that has not started any stage.
    pub fn pending(plan: &Plan) -> Result<Self> {
        Ok(Self {
            schema_version: FormatVersion,
            plan_sha256: plan.fingerprint()?,
            stages: plan
                .stages
                .iter()
                .map(|stage| StageRun {
                    stage_id: stage.id,
                    attempts: 0,
                    outcome: Outcome::Pending,
                })
                .collect(),
        })
    }
}

fn fingerprint(record: &impl Serialize) -> Result<ContentHash> {
    Ok(ContentHash::of(&serde_json::to_vec(record)?))
}

fn contains(outer: ByteRange, inner: ByteRange) -> bool {
    outer.start <= inner.start && inner.start < inner.end && inner.end <= outer.end
}
