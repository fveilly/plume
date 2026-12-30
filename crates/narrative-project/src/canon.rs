mod audit;
mod store;
mod visibility;

pub use audit::{AuditFinding, AuditReceipt, RestrictedAudit};
pub(crate) use audit::{findings as continuity_findings, new_chronology_findings};
pub use store::CanonRepairBinding;
pub(crate) use store::{CanonMemory, CanonRepairEdit, RepairCanonHistory};
pub use store::{CanonRecord, CanonStatus, CanonSummary, CanonWriter};
pub(crate) use visibility::ScenePositions;
pub use visibility::{Audience, CanonQuery, QueryResult, TimeWindow, VisibleRecord};

use crate::{CatalogRevision, DecisionRevision};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub type CanonRevision = DecisionRevision;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionReviewPin {
    pub candidate_sha256: narrative_core::ContentHash,
    pub review_sha256: narrative_core::ContentHash,
}

#[derive(Debug, thiserror::Error)]
pub enum CanonError {
    #[error("canon record or revision {0} does not exist")]
    Unknown(Uuid),
    #[error("canon record {0} has a corrupt definition or history")]
    Corrupt(Uuid),
    #[error("the canon base or reviewed candidate changed; inspect it again")]
    StaleReview,
    #[error("this canon entry already has an open candidate")]
    Pending,
    #[error("{0} is required")]
    MissingField(&'static str),
    #[error("canon evidence must be a verifiable UTF-8 span in the exact source revision")]
    InvalidEvidence,
    #[error(
        "a canon evidence, entity, dependency, or disclosure reference is stale or no longer active"
    )]
    StaleReference,
    #[error("duplicate or inapplicable canon relation")]
    InvalidDependency,
    #[error("story-time intervals must be ordered")]
    InvalidTime,
    #[error("a delay belongs to an order link and needs ordered bounds of at least one tick")]
    InvalidGap,
    #[error("a character-knowledge query requires an explicit story-time window")]
    CharacterTimeRequired,
    #[error("canon query limit must be between 1 and 100")]
    InvalidLimit,
    #[error("the scoped canon cannot be verified; inspect the source and canon records locally")]
    Unavailable,
    #[error(
        "this candidate conflicts with approved canon; request a restricted continuity audit for details"
    )]
    Conflict,
    #[error("this extraction-backed successor requires staged refactoring")]
    RefactoringRequired,
    #[error("the audit checksum does not match the stored record")]
    CorruptAudit,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub schema_version: u32,
    pub entry: Entry,
    pub authority: Authority,
    #[serde(default)]
    pub story_time: StoryTime,
    #[serde(default)]
    pub visibility: Visibility,
    pub evidence: Vec<SourceRef>,
    #[serde(default)]
    pub dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Entry {
    Claim {
        subject: EntityRef,
        predicate: String,
        value: String,
        assertion: Assertion,
        #[serde(default)]
        single_value: bool,
    },
    Event {
        title: String,
        state: EventState,
        #[serde(default)]
        participants: Vec<EntityRef>,
        location: Option<EntityRef>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    Fact,
    Statement { speaker: EntityRef },
    Belief { holder: EntityRef },
    Rumour,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventState {
    Occurred,
    Planned,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Draft,
    Manuscript,
    WorldBible,
    Decision,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StoryTime {
    #[default]
    Unknown,
    Exact {
        tick: i64,
    },
    Interval {
        start: i64,
        end: i64,
    },
    Approximate {
        earliest: i64,
        latest: i64,
    },
}

impl StoryTime {
    pub(crate) fn definite(self) -> Option<(i64, i64)> {
        match self {
            Self::Exact { tick } => Some((tick, tick)),
            Self::Interval { start, end } => Some((start, end)),
            Self::Unknown | Self::Approximate { .. } => None,
        }
    }

    pub(crate) fn bounds(self) -> Option<(i64, i64)> {
        match self {
            Self::Approximate { earliest, latest } => Some((earliest, latest)),
            _ => self.definite(),
        }
    }

    /// False only when known bounds rule out overlap.
    pub fn may_overlap(self, other: Self) -> bool {
        self.bounds()
            .zip(other.bounds())
            .is_none_or(|((start, end), (other_start, other_end))| {
                start <= other_end && other_start <= end
            })
    }

    pub(crate) fn violates_precedence(self, successor: Self) -> bool {
        self.definite()
            .zip(successor.definite())
            .is_some_and(|((_, end), (start, _))| end >= start)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Visibility {
    #[default]
    AuthorOnly,
    Unknown,
    Disclosed {
        reader_from: Option<SceneRef>,
        narrator_from: Option<SceneRef>,
        #[serde(default)]
        characters: Vec<Disclosure>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Disclosure {
    pub character: EntityRef,
    pub from: SceneRef,
    pub learned_at: Option<i64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EntityRef {
    pub entity_id: Uuid,
    pub revision: CatalogRevision,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneRef {
    pub source: crate::RevisionBinding,
    pub scene_id: Uuid,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dependency {
    pub relation: Relation,
    pub target: Endpoint,
    pub evidence: SourceRef,
    /// The delay an order link states, as in "three days later".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Gap>,
}

/// Story time from the end of the earlier event to the start of the later one. An open side is
/// not stated by the text.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    #[serde(default)]
    pub at_least: Option<i64>,
    #[serde(default)]
    pub at_most: Option<i64>,
}

impl Gap {
    /// A link already means at least one tick, so a gap has to say more than nothing.
    fn valid(self) -> bool {
        (self.at_least.is_some() || self.at_most.is_some())
            && self.at_least.unwrap_or(1) >= 1
            && self
                .at_most
                .is_none_or(|most| most >= self.at_least.unwrap_or(1))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    DependsOn,
    Precedes,
    /// The same order told from the later event, so that a new event can name an earlier one
    /// without a new version of it.
    Follows,
    Causes,
    Foreshadows,
    Contradicts,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Endpoint {
    Entity {
        entity_id: Uuid,
        revision: CatalogRevision,
    },
    Decision {
        decision_id: Uuid,
        revision: DecisionRevision,
    },
    Record {
        record_id: Uuid,
        revision: CanonRevision,
    },
}

impl Relation {
    pub(crate) fn is_order(self) -> bool {
        matches!(self, Self::Precedes | Self::Follows)
    }

    /// The declaring event and the one it names, the earlier one first.
    pub(crate) fn in_order<T>(self, declaring: T, named: T) -> Option<(T, T)> {
        match self {
            Self::Precedes => Some((declaring, named)),
            Self::Follows => Some((named, declaring)),
            _ => None,
        }
    }
}

impl Endpoint {
    pub(crate) fn same_target(&self, other: &Self) -> bool {
        self.key() == other.key()
    }

    fn key(&self) -> (&'static str, Uuid) {
        match self {
            Self::Entity { entity_id, .. } => ("entity", *entity_id),
            Self::Decision { decision_id, .. } => ("decision", *decision_id),
            Self::Record { record_id, .. } => ("record", *record_id),
        }
    }
}

impl Definition {
    /// Whether two versions say the same thing and differ at most in their links.
    pub(crate) fn same_but_links(&self, other: &Self) -> bool {
        self.entry == other.entry
            && self.authority == other.authority
            && self.story_time == other.story_time
            && self.visibility == other.visibility
            && self.evidence == other.evidence
    }

    /// Whether two versions tell the same event and differ at most in its title and its people.
    pub(crate) fn same_but_words(&self, other: &Self) -> bool {
        let state = |definition: &Self| match &definition.entry {
            Entry::Event {
                state, location, ..
            } => Some((*state, location.clone())),
            Entry::Claim { .. } => None,
        };
        state(self).is_some()
            && state(self) == state(other)
            && self.authority == other.authority
            && self.story_time == other.story_time
            && self.visibility == other.visibility
            && self.evidence == other.evidence
            && self.dependencies == other.dependencies
    }

    pub(crate) fn participants(&self) -> &[EntityRef] {
        match &self.entry {
            Entry::Event { participants, .. } => participants,
            Entry::Claim { .. } => &[],
        }
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = &SourceRef> {
        self.evidence
            .iter()
            .chain(self.dependencies.iter().map(|edge| &edge.evidence))
    }

    pub(crate) fn disclosure_scenes(&self) -> impl Iterator<Item = &SceneRef> {
        let disclosed = match &self.visibility {
            Visibility::Disclosed {
                reader_from,
                narrator_from,
                characters,
            } => Some(
                reader_from
                    .iter()
                    .chain(narrator_from)
                    .chain(characters.iter().map(|item| &item.from)),
            ),
            _ => None,
        };
        disclosed.into_iter().flatten()
    }

    pub(crate) fn established(&self) -> bool {
        self.authority != Authority::Draft
            && !matches!(
                self.entry,
                Entry::Event {
                    state: EventState::Planned | EventState::Uncertain,
                    ..
                }
            )
    }
}
