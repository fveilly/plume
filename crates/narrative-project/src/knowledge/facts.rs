//! The facts the author approved, with the passages that establish or use them. Pending records
//! stay apart and never count as approved.

use super::{
    AssertionRef, AssertionRevision, Attribution, Branch, Discovery, Disposition,
    KnowledgeBindings, LiteraryRelation, Modality, Polarity, Property, Provenance, Records,
    ReviewStatus, ReviewTarget, SourceAnchor, StoreError, StoryScope, Support, SupportBasis,
    SupportRelation, SupportState, Value,
};
use crate::{
    Block, Manifest, Project, Result, Revision, RevisionBinding,
    canon::{Authority, Visibility},
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    num::NonZeroU32,
};
use uuid::Uuid;

/// How a passage relates to a fact: it is recorded evidence, or it uses the fact.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "relation", rename_all = "snake_case")]
pub enum FactRole {
    Evidence(SupportRelation),
    LiteraryUsage(LiteraryRelation),
}

/// What a fact states, apart from its evidence.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FactStatement {
    pub value: Value,
    pub story_scope: StoryScope,
    pub modality: Modality,
    pub polarity: Polarity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qualification: Option<String>,
}

impl From<&AssertionRevision> for FactStatement {
    fn from(record: &AssertionRevision) -> Self {
        Self {
            value: record.value.clone(),
            story_scope: record.story_scope,
            modality: record.modality,
            polarity: record.polarity,
            qualification: record.qualification.clone(),
        }
    }
}

/// A passage of the latest text that still rests on what an approved fact said before.
#[derive(Clone, Debug, Serialize)]
pub struct OutdatedUse {
    /// The support or literary usage that records the passage.
    pub id: Uuid,
    pub property_id: Uuid,
    pub subject_id: Uuid,
    pub predicate: String,
    pub role: FactRole,
    pub relied_on: Value,
    pub current: Value,
    pub source: SourceRef,
    pub quote: String,
}

/// A reviewed passage that establishes or uses a fact, placed in one revision of its chapter.
#[derive(Clone, Debug, Serialize)]
pub struct RecordedPassage {
    /// The support or literary usage that records the passage.
    pub id: Uuid,
    pub assertion_id: Uuid,
    pub property_id: Uuid,
    pub role: FactRole,
    /// What the fact stated when the passage was linked, if it states something else now.
    pub earlier: Option<Value>,
    pub current: Value,
    pub source: SourceRef,
    pub quote: String,
}

/// A fact the reviewed text rests on, as it was when a council read the text.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FactPin {
    pub assertion: AssertionRef,
    /// The reviewed chapter's blocks that establish or use the fact.
    pub blocks: BTreeSet<Uuid>,
    /// The blocks that establish the fact, in any chapter.
    pub evidence: Vec<PinnedText>,
}

/// A paragraph by its content, so that one restored as it was still counts.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedText {
    pub document_id: Uuid,
    pub sha256: ContentHash,
}

pub(crate) struct FactPassage<'a> {
    pub id: Uuid,
    /// The exact revision the passage names. None when it names only the property.
    pub pinned: Option<&'a AssertionRevision>,
    pub anchor: &'a SourceAnchor,
    pub role: FactRole,
    pub reviewed: bool,
    pub discovery: Option<&'a Discovery>,
}

/// One consistent reading of the knowledge document, its reviews and the manuscript.
pub struct ApprovedFacts {
    pub(crate) records_sha256: Option<ContentHash>,
    pub(crate) reviews_sha256: ContentHash,
    records: Option<Records>,
    /// What is followed about a page that joined another one, as followed about that one.
    moved: HashMap<Uuid, Property>,
    manifest: Manifest,
    revisions: HashMap<Uuid, Disposition>,
    usages: HashMap<Uuid, Disposition>,
    /// The latest approved main-branch revision of each assertion, by position in the records.
    active: BTreeMap<Uuid, usize>,
}

impl Project {
    pub fn approved_facts(&self) -> Result<ApprovedFacts> {
        self.facts_at(self.manifest()?)
    }

    /// Reads the facts while a grouped repair is being written or recovered.
    pub(crate) fn approved_facts_for_repair(&self) -> Result<ApprovedFacts> {
        self.facts_at(self.read_manifest()?)
    }

    fn facts_at(&self, manifest: Manifest) -> Result<ApprovedFacts> {
        let snapshot = self.load_knowledge()?;
        let reviews = self.knowledge_reviews()?;
        let mut facts = ApprovedFacts {
            records_sha256: snapshot.as_ref().map(|saved| saved.sha256.clone()),
            reviews_sha256: ContentHash::of(&serde_json::to_vec(&reviews)?),
            records: snapshot.map(|saved| saved.records),
            moved: HashMap::new(),
            manifest,
            revisions: HashMap::new(),
            usages: HashMap::new(),
            active: BTreeMap::new(),
        };
        let Some(records) = &facts.records else {
            return Ok(facts);
        };
        let retired = self.retired_pages()?;
        for property in &records.properties {
            let now = retired.now(property.subject_id);
            if let Some(subject_id) = now.filter(|id| *id != property.subject_id) {
                let property = Property {
                    subject_id,
                    ..property.clone()
                };
                facts.moved.insert(property.id, property);
            }
        }
        for receipt in reviews {
            // A receipt counts only for the exact record it names.
            match &receipt.binding.target {
                ReviewTarget::Assertion { assertion } => {
                    let id = assertion.revision.id;
                    if records.assertion_review_binding(id).ok().as_ref() == Some(&receipt.binding)
                    {
                        facts.revisions.insert(id, receipt.disposition);
                    }
                }
                ReviewTarget::LiteraryUsage { usage } => {
                    if records.usage_review_binding(usage.id).ok().as_ref()
                        == Some(&receipt.binding)
                    {
                        facts.usages.insert(usage.id, receipt.disposition);
                    }
                }
            }
        }
        for (index, record) in records.assertions.iter().enumerate() {
            if record.branch != Branch::Main
                || facts.revisions.get(&record.revision_id) != Some(&Disposition::Approved)
            {
                continue;
            }
            let latest = facts.active.entry(record.id).or_insert(index);
            if record.revision_number > records.assertions[*latest].revision_number {
                *latest = index;
            }
        }
        Ok(facts)
    }
}

impl Project {
    /// Proposes that an approved fact always said something else, as its next revision. The
    /// earlier revision keeps its value and evidence. The author's note supports the new one,
    /// which stays author-only and pending until its own review.
    pub fn propose_fact_correction(
        &self,
        expected: &ContentHash,
        base: &AssertionRef,
        value: Value,
        note: &str,
    ) -> Result<AssertionRef> {
        let facts = self.approved_facts()?;
        let active = facts
            .active(base.assertion_id)
            .ok_or(StoreError::StaleReview)?;
        if active.reference().map_err(StoreError::from)? != *base {
            return Err(StoreError::StaleReview.into());
        }
        if active.value == value {
            return Err(StoreError::UnchangedFact.into());
        }
        let latest = facts
            .assertions()
            .iter()
            .filter(|record| record.id == base.assertion_id)
            .max_by_key(|record| record.revision_number)
            .ok_or(StoreError::StaleReview)?;
        let successor = AssertionRevision {
            id: active.id,
            revision_id: Uuid::new_v4(),
            revision_number: latest
                .revision_number
                .checked_add(1)
                .ok_or(StoreError::StaleReview)?,
            previous: Some(latest.reference().map_err(StoreError::from)?),
            property_id: active.property_id,
            value,
            story_scope: active.story_scope,
            modality: active.modality,
            polarity: active.polarity,
            attribution: Attribution::Author,
            epistemic_status: active.epistemic_status.clone(),
            authority: Authority::Draft,
            review_status: ReviewStatus::Pending,
            visibility: Visibility::AuthorOnly,
            branch: Branch::Main,
            supports: vec![Support {
                id: Uuid::new_v4(),
                relation: SupportRelation::Establishes,
                state: SupportState::Active,
                basis: SupportBasis::Candidate,
                attribution: Attribution::Author,
                provenance: Provenance::Manual {
                    note: note.trim().to_owned(),
                },
            }],
            qualification: None,
        };
        let reference = successor.reference().map_err(StoreError::from)?;
        let mut records = facts.records.ok_or(StoreError::StaleHead)?;
        records.assertions.push(successor);
        self.save_knowledge_draft(Some(expected), &records)?;
        Ok(reference)
    }

    /// Replaces the value of an approved fact by the one the author gives, from the same event on
    /// and with the same passages, which have to read as they did. What a value like a piece of
    /// knowledge is about changes with it: `argument_key` says what the new one is about.
    pub fn restate_fact(
        &self,
        revision_id: Uuid,
        argument_key: Option<String>,
        value: Value,
        actor: &str,
    ) -> Result<()> {
        let facts = self.approved_facts()?;
        let active = facts
            .all_active()
            .find(|record| record.revision_id == revision_id)
            .ok_or(StoreError::StaleReview)?;
        let property = facts
            .property(active.property_id)
            .ok_or(StoreError::StaleReview)?
            .clone();
        if active.value == value && property.argument_key == argument_key {
            return Ok(());
        }
        let supports = self.carried_supports(active)?;
        let expected = facts.records_sha256.clone();
        let mut successor = AssertionRevision {
            revision_id: Uuid::new_v4(),
            value,
            modality: Modality::AsStated,
            polarity: Polarity::Positive,
            attribution: Attribution::Author,
            supports,
            qualification: None,
            ..active.clone()
        };
        if !successor.has_active_support() {
            return Err(StoreError::UnverifiedSupport.into());
        }
        let is_moved = property.argument_key != argument_key;
        let latest = facts
            .assertions()
            .iter()
            .filter(|record| record.id == active.id)
            .max_by_key(|record| record.revision_number)
            .ok_or(StoreError::StaleReview)?;
        let previous = latest.reference().map_err(StoreError::from)?;
        let next = latest.revision_number.checked_add(1);
        let known = facts.all_active().find(|record| {
            is_moved
                && record.story_scope == successor.story_scope
                && record.epistemic_status == successor.epistemic_status
                && record.value == successor.value
                && facts.property(record.property_id).is_some_and(|other| {
                    other.subject_id == property.subject_id
                        && other.predicate == property.predicate
                        && other.argument_key == argument_key
                })
        });
        // The event may say the new value already. Then only the wrong one goes.
        if known.is_none() {
            let mut records = facts.records.ok_or(StoreError::StaleHead)?;
            if is_moved {
                let property = Property {
                    argument_key,
                    ..property
                };
                let same = records.properties.iter().find(|other| {
                    other.subject_id == property.subject_id
                        && other.predicate == property.predicate
                        && other.argument_key == property.argument_key
                });
                if same.is_some_and(|other| other.value_type != property.value_type) {
                    return Err(StoreError::StaleReview.into());
                }
                successor.property_id = match same {
                    Some(same) => same.id,
                    None => {
                        let id = Uuid::new_v4();
                        records.properties.push(Property { id, ..property });
                        id
                    }
                };
                successor.id = Uuid::new_v4();
                successor.revision_number = NonZeroU32::MIN;
                successor.previous = None;
            } else {
                successor.revision_number = next.ok_or(StoreError::StaleReview)?;
                successor.previous = Some(previous);
            }
            let approved = successor.revision_id;
            records.assertions.push(successor);
            self.save_knowledge_draft(expected.as_ref(), &records)?;
            let binding = records.assertion_review_binding(approved)?;
            self.review_knowledge(&binding, Disposition::Approved, actor)?;
        }
        if is_moved {
            self.withdraw_fact(revision_id, actor)?;
        }
        Ok(())
    }

    /// The supports of a fact for a new version of it, at the passages as they stand now.
    fn carried_supports(&self, record: &AssertionRevision) -> Result<Vec<Support>> {
        let mut bindings = KnowledgeBindings::new(self)?;
        let mut supports = Vec::new();
        for support in &record.supports {
            let mut support = support.clone();
            support.id = Uuid::new_v4();
            if let Provenance::Text { anchor } = &mut support.provenance {
                match bindings.carried_anchor(anchor)? {
                    Some(source) => anchor.source = source,
                    None => continue,
                }
            }
            supports.push(support);
        }
        Ok(supports)
    }

    /// Takes an approved fact back. Its earlier versions go with it, so that none of them
    /// holds again. The records and their reviews stay.
    pub fn withdraw_fact(&self, revision_id: Uuid, actor: &str) -> Result<()> {
        let facts = self.approved_facts()?;
        let id = facts
            .all_active()
            .find(|record| record.revision_id == revision_id)
            .ok_or(StoreError::StaleReview)?
            .id;
        let mut versions: Vec<_> = facts
            .assertions()
            .iter()
            .filter(|record| {
                record.id == id
                    && facts.revisions.get(&record.revision_id) == Some(&Disposition::Approved)
            })
            .collect();
        // The one in force goes last: an interruption leaves the fact as it was.
        versions.sort_by_key(|record| record.revision_number);
        let records = facts.records.as_ref().ok_or(StoreError::StaleHead)?;
        for record in versions {
            let binding = records.assertion_review_binding(record.revision_id)?;
            self.review_knowledge(&binding, Disposition::Withdrawn, actor)?;
        }
        Ok(())
    }

    /// Approves a fact again after it was taken back, as its next revision. Its passages have
    /// to read as they did.
    pub fn restore_fact(&self, revision_id: Uuid, actor: &str) -> Result<()> {
        let facts = self.approved_facts()?;
        let withdrawn = facts
            .revision(revision_id)
            .filter(|record| {
                facts.revisions.get(&revision_id) == Some(&Disposition::Withdrawn)
                    && facts.active(record.id).is_none()
            })
            .ok_or(StoreError::StaleReview)?;
        let latest = facts
            .assertions()
            .iter()
            .filter(|record| record.id == withdrawn.id && record.branch == withdrawn.branch)
            .max_by_key(|record| record.revision_number)
            .ok_or(StoreError::StaleReview)?;
        let supports = self.carried_supports(withdrawn)?;
        let successor = AssertionRevision {
            revision_id: Uuid::new_v4(),
            revision_number: latest
                .revision_number
                .checked_add(1)
                .ok_or(StoreError::StaleReview)?,
            previous: Some(latest.reference().map_err(StoreError::from)?),
            supports,
            ..withdrawn.clone()
        };
        if !successor.has_active_support() {
            return Err(StoreError::UnverifiedSupport.into());
        }
        let approved = successor.revision_id;
        let mut records = facts.records.ok_or(StoreError::StaleHead)?;
        records.assertions.push(successor);
        self.save_knowledge_draft(facts.records_sha256.as_ref(), &records)?;
        let binding = records.assertion_review_binding(approved)?;
        self.review_knowledge(&binding, Disposition::Approved, actor)?;
        Ok(())
    }
}

impl ApprovedFacts {
    fn assertions(&self) -> &[AssertionRevision] {
        self.records
            .as_ref()
            .map_or(&[], |records| &records.assertions)
    }

    /// What a fact is about. The subject is the page that stands for the recorded one now.
    pub fn property(&self, id: Uuid) -> Option<&Property> {
        let properties = &self.records.as_ref()?.properties;
        self.moved
            .get(&id)
            .or_else(|| properties.iter().find(|property| property.id == id))
    }

    pub fn active(&self, assertion_id: Uuid) -> Option<&AssertionRevision> {
        self.active
            .get(&assertion_id)
            .map(|&index| &self.assertions()[index])
    }

    pub fn all_active(&self) -> impl Iterator<Item = &AssertionRevision> {
        self.active.values().map(|&index| &self.assertions()[index])
    }

    /// Where the latest text establishes a fact, with the words that do.
    pub fn passage<'a>(&self, record: &'a AssertionRevision) -> Option<(SourceRef, &'a str)> {
        self.every_passage(record).next()
    }

    /// Whether the book once said it in words that were rewritten since.
    pub fn lost_its_passage(&self, record: &AssertionRevision) -> bool {
        let mut passages = evidence(record)
            .filter(|passage| passage.role != FactRole::Evidence(SupportRelation::Contradicts));
        passages.next().is_some() && self.passage(record).is_none()
    }

    /// Every place where the latest text establishes a fact.
    pub fn every_passage<'a>(
        &self,
        record: &'a AssertionRevision,
    ) -> impl Iterator<Item = (SourceRef, &'a str)> {
        evidence(record)
            .filter(|passage| passage.role != FactRole::Evidence(SupportRelation::Contradicts))
            .filter_map(|passage| {
                let source = self.carry(&passage.anchor.source)?;
                Some((source, passage.anchor.quote.as_str()))
            })
    }

    pub(crate) fn revision(&self, id: Uuid) -> Option<&AssertionRevision> {
        self.assertions()
            .iter()
            .find(|record| record.revision_id == id)
    }

    /// The approved revision and its latest successor, where the author has not decided on it.
    pub fn proposal(&self, assertion_id: Uuid) -> Option<(&AssertionRevision, &AssertionRevision)> {
        let active = self.active(assertion_id)?;
        let latest = self
            .assertions()
            .iter()
            .filter(|record| record.id == assertion_id)
            .max_by_key(|record| record.revision_number)?;
        (latest.revision_number > active.revision_number
            && latest.branch == Branch::Main
            && latest.review_status == ReviewStatus::Pending
            && !self.revisions.contains_key(&latest.revision_id))
        .then_some((active, latest))
    }

    pub(crate) fn proposals(
        &self,
    ) -> impl Iterator<Item = (&AssertionRevision, &AssertionRevision)> {
        self.active.keys().filter_map(|&id| self.proposal(id))
    }

    /// The passages that establish or use an approved fact. Usages that name only its property
    /// count unless they are recorded for another moment of the story; `outside` counts those.
    pub(crate) fn passages<'a>(
        &'a self,
        active: &'a AssertionRevision,
        outside: &mut usize,
    ) -> Vec<FactPassage<'a>> {
        let mut passages: Vec<_> = evidence(active).collect();
        for usage in self
            .records
            .as_ref()
            .into_iter()
            .flat_map(|records| &records.usages)
        {
            let disposition = self.usages.get(&usage.id);
            if usage.property_id != active.property_id
                || usage.branch != Branch::Main
                || matches!(
                    disposition,
                    Some(Disposition::Rejected | Disposition::Withdrawn)
                )
                || usage
                    .assertion
                    .as_ref()
                    .is_some_and(|pin| pin.assertion_id != active.id)
            {
                continue;
            }
            if usage.assertion.is_none() && !may_coincide(usage.story_scope, active.story_scope) {
                *outside += 1;
                continue;
            }
            passages.push(FactPassage {
                id: usage.id,
                pinned: usage
                    .assertion
                    .as_ref()
                    .and_then(|pin| self.revision(pin.revision.id)),
                anchor: &usage.target,
                role: FactRole::LiteraryUsage(usage.relation),
                reviewed: disposition == Some(&Disposition::Approved),
                discovery: Some(&usage.discovery),
            });
        }
        passages
    }

    /// Where a pinned span stands in the latest text, if its whole block is unchanged.
    pub(crate) fn carry(&self, source: &SourceRef) -> Option<SourceRef> {
        self.carry_to(source, None)
    }

    /// Where a pinned span stands in one revision of its chapter, or in the latest.
    fn carry_to(&self, source: &SourceRef, revision: Option<Uuid>) -> Option<SourceRef> {
        let chapter = self
            .manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == source.document_id)?;
        let after = match revision {
            Some(id) => chapter.revision(id)?,
            None => chapter.latest()?,
        };
        carry_span(chapter.revision(source.revision_id)?, after, source)
    }

    /// The reviewed passages that establish or use an approved fact and stand unchanged in one
    /// revision of a chapter. Evidence that contradicts a fact is left out.
    pub fn recorded_in(&self, source: &RevisionBinding) -> Vec<RecordedPassage> {
        let mut recorded = Vec::new();
        for active in self.all_active() {
            let earlier = self
                .assertions()
                .iter()
                .filter(|record| {
                    record.id == active.id
                        && record.revision_id != active.revision_id
                        && self.revisions.get(&record.revision_id) == Some(&Disposition::Approved)
                })
                .flat_map(evidence);
            for passage in self
                .passages(active, &mut 0)
                .into_iter()
                .chain(earlier)
                .filter(|passage| {
                    passage.reviewed
                        && passage.role != FactRole::Evidence(SupportRelation::Contradicts)
                        && passage.anchor.source.document_id == source.document_id
                })
            {
                let Some(carried) = self.carry_to(&passage.anchor.source, Some(source.revision_id))
                else {
                    continue;
                };
                if carried.revision_sha256 != source.sha256 {
                    continue;
                }
                recorded.push(RecordedPassage {
                    id: passage.id,
                    assertion_id: active.id,
                    property_id: active.property_id,
                    role: passage.role,
                    earlier: passage
                        .pinned
                        .filter(|pinned| !same_statement(pinned, active))
                        .map(|pinned| pinned.value.clone()),
                    current: active.value.clone(),
                    source: carried,
                    quote: passage.anchor.quote.clone(),
                });
            }
        }
        recorded.sort_by_key(|item| (item.source.byte_range.start, item.id));
        recorded.dedup_by_key(|item| item.id);
        recorded
    }

    /// What an approved revision states and what the fact states now. None when either is not
    /// approved.
    pub fn compare(
        &self,
        pinned: &AssertionRef,
    ) -> Option<(&AssertionRevision, &AssertionRevision)> {
        let record = self.revision(pinned.revision.id).filter(|record| {
            record.reference().ok().as_ref() == Some(pinned)
                && self.revisions.get(&record.revision_id) == Some(&Disposition::Approved)
        })?;
        Some((record, self.active(pinned.assertion_id)?))
    }

    fn latest_blocks(&self, document_id: Uuid) -> impl Iterator<Item = &Block> {
        self.manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .and_then(|chapter| chapter.latest())
            .into_iter()
            .flat_map(|revision| &revision.scenes)
            .flat_map(|scene| &scene.blocks)
    }

    /// Passages the author reviewed that are unchanged while the fact they rest on now says
    /// something else. A passage the current revision cites, or that has a reviewed usage of the
    /// current revision, is settled.
    pub fn outdated(&self) -> Vec<OutdatedUse> {
        let mut outdated = Vec::new();
        for active in self.all_active() {
            let Some(property) = self.property(active.property_id) else {
                continue;
            };
            let passages = self.passages(active, &mut 0);
            let settled: Vec<_> = passages
                .iter()
                .filter(|passage| {
                    passage.reviewed
                        && passage
                            .pinned
                            .is_some_and(|pin| pin.revision_id == active.revision_id)
                })
                .filter_map(|passage| self.carry(&passage.anchor.source))
                .collect();
            let earlier = self
                .assertions()
                .iter()
                .filter(|record| {
                    record.id == active.id
                        && self.revisions.get(&record.revision_id) == Some(&Disposition::Approved)
                })
                .flat_map(evidence)
                .filter(|passage| passage.role != FactRole::Evidence(SupportRelation::Contradicts));
            let used = passages
                .into_iter()
                .filter(|passage| matches!(passage.role, FactRole::LiteraryUsage(_)));
            for passage in earlier.chain(used).filter(|passage| passage.reviewed) {
                let Some(pinned) = passage
                    .pinned
                    .filter(|pinned| !same_statement(pinned, active))
                else {
                    continue;
                };
                let Some(source) = self.carry(&passage.anchor.source) else {
                    continue;
                };
                if settled.iter().any(|known| overlaps(known, &source)) {
                    continue;
                }
                outdated.push(OutdatedUse {
                    id: passage.id,
                    property_id: active.property_id,
                    subject_id: property.subject_id,
                    predicate: property.predicate.clone(),
                    role: passage.role,
                    relied_on: pinned.value.clone(),
                    current: active.value.clone(),
                    source,
                    quote: passage.anchor.quote.clone(),
                });
            }
        }
        outdated.sort_by_key(|item| {
            (
                item.source.document_id,
                item.source.byte_range.start,
                item.id,
            )
        });
        outdated.dedup_by_key(|item| (item.id, item.source.byte_range.start));
        outdated
    }

    /// The approved facts a chapter's latest text establishes or uses.
    pub fn pins(&self, source: &RevisionBinding) -> Result<Vec<FactPin>> {
        let mut pins = Vec::new();
        for active in self.all_active() {
            let blocks: BTreeSet<_> = self
                .passages(active, &mut 0)
                .iter()
                .filter(|passage| passage.reviewed)
                .filter_map(|passage| self.carry(&passage.anchor.source))
                .filter(|carried| {
                    carried.document_id == source.document_id
                        && carried.revision_id == source.revision_id
                })
                .map(|carried| carried.block_id)
                .collect();
            if blocks.is_empty() {
                continue;
            }
            let mut seen = HashSet::new();
            let evidence = evidence(active)
                .filter_map(|passage| self.carry(&passage.anchor.source))
                .filter(|carried| seen.insert((carried.document_id, carried.block_id)))
                .filter_map(|carried| {
                    let block = self
                        .latest_blocks(carried.document_id)
                        .find(|block| block.id == carried.block_id)?;
                    Some(PinnedText {
                        document_id: carried.document_id,
                        sha256: block.sha256.clone(),
                    })
                })
                .collect();
            pins.push(FactPin {
                assertion: active.reference().map_err(StoreError::from)?,
                blocks,
                evidence,
            });
        }
        Ok(pins)
    }

    /// Whether a fact no longer says what it did, or a passage that established it was edited.
    pub fn changed_since(&self, pin: &FactPin) -> bool {
        let same = self
            .active(pin.assertion.assertion_id)
            .zip(self.revision(pin.assertion.revision.id))
            .is_some_and(|(active, before)| same_statement(active, before));
        !same
            || pin.evidence.iter().any(|known| {
                !self
                    .latest_blocks(known.document_id)
                    .any(|block| block.sha256 == known.sha256)
            })
    }
}

fn evidence(record: &AssertionRevision) -> impl Iterator<Item = FactPassage<'_>> {
    record.supports.iter().filter_map(move |support| {
        let Provenance::Text { anchor } = &support.provenance else {
            return None;
        };
        (support.state == SupportState::Active).then_some(FactPassage {
            id: support.id,
            pinned: Some(record),
            anchor,
            role: FactRole::Evidence(support.relation),
            reviewed: true,
            discovery: None,
        })
    })
}

/// Whether two revisions state the same thing. A change of evidence alone moves nothing.
pub fn same_statement(a: &AssertionRevision, b: &AssertionRevision) -> bool {
    FactStatement::from(a) == FactStatement::from(b)
}

/// Where a span stands in another revision of the same text, if its whole block is unchanged.
pub fn carry_span(before: &Revision, after: &Revision, source: &SourceRef) -> Option<SourceRef> {
    let old = Some(before)
        .filter(|before| before.id == source.revision_id && before.sha256 == source.revision_sha256)
        .and_then(|before| {
            before
                .scenes
                .iter()
                .flat_map(|scene| &scene.blocks)
                .find(|block| block.id == source.block_id)
        })?;
    let block = after
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.id == old.id && block.sha256 == old.sha256)?;
    let start = source.byte_range.start.checked_sub(old.byte_range.start)?;
    let end = source.byte_range.end.checked_sub(old.byte_range.start)?;
    let mut carried = after.source_ref(source.document_id, block);
    carried.byte_range = (block.byte_range.start + start..block.byte_range.start + end).into();
    (carried.byte_range.end <= block.byte_range.end).then_some(carried)
}

pub fn overlaps(a: &SourceRef, b: &SourceRef) -> bool {
    a.document_id == b.document_id
        && a.revision_id == b.revision_id
        && a.block_id == b.block_id
        && a.byte_range.start < b.byte_range.end
        && b.byte_range.start < a.byte_range.end
}

/// False only when the recorded scopes rule out the same moment.
fn may_coincide(a: StoryScope, b: StoryScope) -> bool {
    match (a, b) {
        (StoryScope::ObservedAt { event_id: a }, StoryScope::ObservedAt { event_id: b }) => a == b,
        (StoryScope::During { time: a }, StoryScope::During { time: b }) => a.may_overlap(b),
        _ => true,
    }
}
