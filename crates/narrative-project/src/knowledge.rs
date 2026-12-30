//! Portable knowledge records. Validation checks structure and bindings, not truth or authority.

mod facts;
mod review;
mod state;
mod store;
mod timeline;
pub use facts::{
    ApprovedFacts, FactPin, FactRole, FactStatement, OutdatedUse, PinnedText, RecordedPassage,
    carry_span, overlaps, same_statement,
};
pub use review::{Disposition, ReviewBinding, ReviewReceipt, ReviewTarget};
pub use state::{
    Drafts, EventLabel, OrderCheck, Outcome, PropertyState, Resolution, SceneBoundary,
    StateAtScene, StateQuery, StateView,
};
pub use store::{KnowledgeSnapshot, StoreError};
pub use timeline::{Chronology, EventPair, NamedEvent, NarrativeScope, StoryEvents, TimelineQuery};

use crate::{
    Project, ReferenceState,
    artifact::{ArtifactRef, FormatVersion},
    canon::{Authority, EntityRef, ScenePositions, SceneRef, StoryTime, Visibility},
    evidence::Evidence,
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    num::NonZeroU32,
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum ContractError {
    #[error("duplicate {0} identity or key")]
    Duplicate(&'static str),
    #[error("invalid {0}")]
    Invalid(&'static str),
    #[error("property {0} is not in this knowledge document")]
    UnknownProperty(Uuid),
    #[error("assertion revision {0} does not match the pinned identity, property and digest")]
    InvalidAssertionPin(Uuid),
    #[error("assertion revision {0} has an invalid predecessor")]
    InvalidHistory(Uuid),
    #[error("could not encode an assertion revision: {0}")]
    Encoding(#[from] serde_json::Error),
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Records {
    pub schema_version: FormatVersion<1>,
    pub project_id: Uuid,
    pub properties: Vec<Property>,
    pub assertions: Vec<AssertionRevision>,
    pub usages: Vec<LiteraryUsage>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Property {
    pub id: Uuid,
    pub subject_id: Uuid,
    pub predicate: String,
    pub argument_key: Option<String>,
    pub value_type: ValueType,
    pub cardinality: Cardinality,
    #[serde(default)]
    pub persistence: Persistence,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    Text,
    Quantity,
    Entity,
    Boolean,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cardinality {
    Single,
    MultipleObservations,
    Members,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Persistence {
    #[default]
    ObservationOnly,
    Unknown,
    UntilTransition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Value {
    Text {
        text: String,
    },
    Quantity {
        /// A base-10 amount stored as text to preserve decimal precision across readers.
        amount: String,
        unit: String,
        precision: Precision,
    },
    Entity {
        entity: EntityRef,
    },
    Boolean {
        value: bool,
    },
    Unknown,
    NotApplicable,
    Unbounded,
    NotYetObserved,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Precision {
    Exact,
    Approximate,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StoryScope {
    #[default]
    Unknown,
    ObservedAt {
        event_id: Uuid,
    },
    /// The event brings the value about. It holds until another recorded change, and an unknown
    /// value means that the earlier one no longer holds.
    Since {
        event_id: Uuid,
    },
    During {
        time: StoryTime,
    },
    Timeless,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    AsStated,
    Estimate,
    Possible,
    Conditional,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    Positive,
    Negative,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Attribution {
    Narrator,
    Character { speaker: Option<EntityRef> },
    InWorldDocument { title: String },
    Author,
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EpistemicStatus {
    Observation,
    Assertion,
    Belief { holder: Option<EntityRef> },
    Report,
    Hypothesis,
    Inference,
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    #[default]
    Pending,
    Accepted,
    EditedAndAccepted,
    Rejected,
    Deferred,
    Stale,
    Superseded,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Branch {
    Main,
    Alternative { id: Uuid },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssertionRef {
    pub assertion_id: Uuid,
    pub revision: ArtifactRef,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AssertionRevision {
    pub id: Uuid,
    pub revision_id: Uuid,
    pub revision_number: NonZeroU32,
    pub previous: Option<AssertionRef>,
    pub property_id: Uuid,
    pub value: Value,
    #[serde(default)]
    pub story_scope: StoryScope,
    pub modality: Modality,
    pub polarity: Polarity,
    pub attribution: Attribution,
    pub epistemic_status: EpistemicStatus,
    pub authority: Authority,
    #[serde(default)]
    pub review_status: ReviewStatus,
    #[serde(default)]
    pub visibility: Visibility,
    pub branch: Branch,
    pub supports: Vec<Support>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification: Option<String>,
}

impl AssertionRevision {
    pub fn reference(&self) -> Result<AssertionRef, ContractError> {
        Ok(AssertionRef {
            assertion_id: self.id,
            revision: ArtifactRef {
                id: self.revision_id,
                sha256: ContentHash::of(&serde_json::to_vec(self)?),
            },
        })
    }

    /// Lack of active support does not change the stored author disposition.
    pub fn has_active_support(&self) -> bool {
        self.supports.iter().any(|link| {
            link.state == SupportState::Active && link.relation != SupportRelation::Contradicts
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAnchor {
    pub source: SourceRef,
    pub span_sha256: ContentHash,
    pub quote: String,
}

impl SourceAnchor {
    pub(crate) fn is_well_formed(&self) -> bool {
        let range = self.source.byte_range;
        !self.quote.is_empty()
            && range.end.checked_sub(range.start) == Some(self.quote.len())
            && self.span_sha256 == ContentHash::of(self.quote.as_bytes())
    }

    /// Checks the exact immutable manuscript span, independently of any semantic review.
    pub fn manuscript_state(&self, project: &Project) -> crate::Result<ReferenceState> {
        if !self.is_well_formed() {
            return Ok(ReferenceState::Unresolved);
        }
        Evidence::new(project)?.state_with_quote(&self.source, &self.quote)
    }
}

/// Resolves exact anchors and reader positions against one project manifest.
pub struct KnowledgeBindings<'a> {
    evidence: Evidence<'a>,
    scenes: ScenePositions<'a>,
}

impl<'a> KnowledgeBindings<'a> {
    pub fn new(project: &'a Project) -> crate::Result<Self> {
        let manifest = project.manifest()?;
        Ok(Self {
            evidence: Evidence::at_manifest(project, manifest.clone()),
            scenes: ScenePositions::at_manifest(project, manifest, []),
        })
    }

    pub fn source_state(&mut self, source: &SourceRef) -> crate::Result<ReferenceState> {
        self.evidence.state(source)
    }

    pub fn anchor_state(&mut self, anchor: &SourceAnchor) -> crate::Result<ReferenceState> {
        if !anchor.is_well_formed() {
            return Ok(ReferenceState::Unresolved);
        }
        self.evidence
            .state_with_quote(&anchor.source, &anchor.quote)
    }

    /// The anchored passage as it stands now, when its paragraph still reads the same.
    pub(crate) fn carried_anchor(
        &mut self,
        anchor: &SourceAnchor,
    ) -> crate::Result<Option<SourceRef>> {
        if self.anchor_state(anchor)? == ReferenceState::Unresolved {
            return Ok(None);
        }
        self.evidence.carried(&anchor.source)
    }

    pub(crate) fn carried(&mut self, source: &SourceRef) -> crate::Result<Option<SourceRef>> {
        self.evidence.carried(source)
    }

    pub fn scene_position(&mut self, scene: &SceneRef) -> crate::Result<Option<(usize, usize)>> {
        self.scenes.scene(scene)
    }

    pub fn source_position(&mut self, source: &SourceRef) -> crate::Result<Option<(usize, usize)>> {
        self.scenes.evidence_scene(source)
    }

    pub fn assertion_support_is_current(
        &mut self,
        assertion: &AssertionRevision,
    ) -> crate::Result<bool> {
        if !assertion.has_active_support() {
            return Ok(false);
        }
        for support in &assertion.supports {
            if support.state == SupportState::Active
                && let Provenance::Text { anchor } = &support.provenance
                && self.anchor_state(anchor)? != ReferenceState::Current
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Provenance {
    Text { anchor: SourceAnchor },
    Manual { note: String },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportRelation {
    Establishes,
    Supports,
    Contradicts,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportState {
    Active,
    Stale,
    Withdrawn,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SupportBasis {
    Candidate,
    Reviewed,
    Deterministic { proof_sha256: ContentHash },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Support {
    pub id: Uuid,
    pub relation: SupportRelation,
    pub state: SupportState,
    pub basis: SupportBasis,
    pub attribution: Attribution,
    pub provenance: Provenance,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiteraryRelation {
    Establishes,
    Supports,
    Contradicts,
    DependsOn,
    ChangesState,
    Reveals,
    Foreshadows,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Discovery {
    Manual,
    Deterministic { proof_sha256: ContentHash },
    SemanticCandidate,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LiteraryUsage {
    pub id: Uuid,
    pub property_id: Uuid,
    pub assertion: Option<AssertionRef>,
    pub target: SourceAnchor,
    pub relation: LiteraryRelation,
    pub discovery: Discovery,
    pub rationale: String,
    #[serde(default)]
    pub story_scope: StoryScope,
    #[serde(default)]
    pub review_status: ReviewStatus,
    #[serde(default)]
    pub visibility: Visibility,
    pub branch: Branch,
}

impl Records {
    /// Checks a self-contained document. Project admission and audience filtering are separate.
    pub fn validate(&self) -> Result<(), ContractError> {
        if self.project_id.is_nil() {
            return Err(ContractError::Invalid("project identity"));
        }
        let mut properties = HashMap::new();
        let mut slots = HashSet::new();
        for property in &self.properties {
            property.validate()?;
            let slot = (
                property.subject_id,
                property.predicate.as_str(),
                property.argument_key.as_deref(),
            );
            if properties.insert(property.id, property).is_some() || !slots.insert(slot) {
                return Err(ContractError::Duplicate("property"));
            }
        }

        let mut revisions = HashMap::new();
        let mut numbers = HashSet::new();
        let mut support_owners = HashMap::new();
        for assertion in &self.assertions {
            let property = properties
                .get(&assertion.property_id)
                .ok_or(ContractError::UnknownProperty(assertion.property_id))?;
            assertion.validate(property)?;
            let key = (assertion.id, assertion.revision_number);
            let pin = assertion.reference()?;
            if revisions
                .insert(assertion.revision_id, (assertion, pin))
                .is_some()
                || !numbers.insert(key)
            {
                return Err(ContractError::Duplicate("assertion revision"));
            }
            for support in &assertion.supports {
                if support_owners
                    .insert(support.id, assertion.id)
                    .is_some_and(|owner| owner != assertion.id)
                {
                    return Err(ContractError::Duplicate("support identity"));
                }
            }
        }
        for assertion in &self.assertions {
            let valid = match &assertion.previous {
                None => assertion.revision_number.get() == 1,
                Some(pin) => {
                    let previous = resolve_pin(&revisions, pin, assertion.property_id)?;
                    previous.id == assertion.id
                        && previous.branch == assertion.branch
                        && previous.revision_number.get().checked_add(1)
                            == Some(assertion.revision_number.get())
                }
            };
            if !valid {
                return Err(ContractError::InvalidHistory(assertion.revision_id));
            }
        }

        let mut usage_ids = HashSet::new();
        for usage in &self.usages {
            if usage.id.is_nil()
                || usage.rationale.trim().is_empty()
                || !usage.target.is_well_formed()
            {
                return Err(ContractError::Invalid("literary usage"));
            }
            if !usage_ids.insert(usage.id) {
                return Err(ContractError::Duplicate("literary usage"));
            }
            if !properties.contains_key(&usage.property_id) {
                return Err(ContractError::UnknownProperty(usage.property_id));
            }
            if let Some(pin) = &usage.assertion {
                let revision = resolve_pin(&revisions, pin, usage.property_id)?;
                if revision.branch != Branch::Main && revision.branch != usage.branch {
                    return Err(ContractError::Invalid("literary usage branch"));
                }
            }
            validate_scope(usage.story_scope, usage.branch)?;
        }
        Ok(())
    }
}

impl Property {
    fn validate(&self) -> Result<(), ContractError> {
        if self.id.is_nil() || self.subject_id.is_nil() || !valid_key(&self.predicate) {
            return Err(ContractError::Invalid("property identity or predicate"));
        }
        if self
            .argument_key
            .as_deref()
            .is_some_and(|key| !valid_key(key))
            || (self.cardinality == Cardinality::Members && self.argument_key.is_none())
        {
            return Err(ContractError::Invalid("property argument key"));
        }
        Ok(())
    }
}

impl AssertionRevision {
    fn validate(&self, property: &Property) -> Result<(), ContractError> {
        if self.id.is_nil() || self.revision_id.is_nil() {
            return Err(ContractError::Invalid("assertion identity"));
        }
        let valid_value = match &self.value {
            Value::Text { text } => {
                property.value_type == ValueType::Text && !text.trim().is_empty()
            }
            Value::Quantity { amount, unit, .. } => {
                property.value_type == ValueType::Quantity
                    && valid_decimal(amount)
                    && valid_key(unit)
            }
            Value::Entity { entity } => {
                property.value_type == ValueType::Entity && !entity.entity_id.is_nil()
            }
            Value::Boolean { .. } => property.value_type == ValueType::Boolean,
            Value::Unbounded => property.value_type == ValueType::Quantity,
            Value::Unknown | Value::NotApplicable | Value::NotYetObserved => true,
        };
        if !valid_value {
            return Err(ContractError::Invalid("assertion value for its property"));
        }
        if self
            .qualification
            .as_deref()
            .is_some_and(|text| text.trim().is_empty())
        {
            return Err(ContractError::Invalid("assertion qualification"));
        }
        validate_scope(self.story_scope, self.branch)?;
        let mut support_ids = HashSet::new();
        for support in &self.supports {
            let valid = match &support.provenance {
                Provenance::Text { anchor } => anchor.is_well_formed(),
                Provenance::Manual { note } => !note.trim().is_empty(),
            };
            if support.id.is_nil() || !valid {
                return Err(ContractError::Invalid("support identity or provenance"));
            }
            if !support_ids.insert(support.id) {
                return Err(ContractError::Duplicate("assertion support"));
            }
        }
        Ok(())
    }
}

fn resolve_pin<'a>(
    revisions: &HashMap<Uuid, (&'a AssertionRevision, AssertionRef)>,
    pin: &AssertionRef,
    property_id: Uuid,
) -> Result<&'a AssertionRevision, ContractError> {
    let id = pin.revision.id;
    let (revision, _) = revisions
        .get(&id)
        .filter(|(revision, expected)| revision.property_id == property_id && expected == pin)
        .ok_or(ContractError::InvalidAssertionPin(id))?;
    Ok(revision)
}

fn validate_scope(scope: StoryScope, branch: Branch) -> Result<(), ContractError> {
    let valid_time = match scope {
        StoryScope::ObservedAt { event_id } | StoryScope::Since { event_id } => !event_id.is_nil(),
        StoryScope::During { time } => time.bounds().is_some_and(|(start, end)| start <= end),
        StoryScope::Unknown | StoryScope::Timeless => true,
    };
    if !valid_time || matches!(branch, Branch::Alternative { id } if id.is_nil()) {
        return Err(ContractError::Invalid("story scope or branch"));
    }
    Ok(())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.trim() == key && !key.chars().any(char::is_control)
}

fn valid_decimal(value: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    let value = value.strip_prefix('-').unwrap_or(value);
    match value.split_once('.') {
        Some((integer, fraction)) => digits(integer) && digits(fraction),
        None => digits(value),
    }
}
