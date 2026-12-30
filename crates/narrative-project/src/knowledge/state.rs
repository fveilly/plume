mod resolve;

use super::{
    AssertionRef, AssertionRevision, Branch, Disposition, EpistemicStatus, KnowledgeBindings,
    Modality, Polarity, Property, Provenance, ReviewReceipt, ReviewStatus, StoryScope,
    SupportRelation, SupportState, Value,
    timeline::{MAX_ROWS, NarrativeScope},
};
use crate::{
    Project, ReferenceState, Result,
    canon::{CanonError, EventState, SceneRef, StoryTime, Visibility},
    chronology::{Records as Chronology, Unplaced},
};
use narrative_core::SourceRef;
use resolve::{Entry, Fit, KnownEvent, Timeline, is_statement};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SceneBoundary {
    Start,
    End,
    Event { event_id: Uuid },
}

/// Which records count. Only the author can look past the approved ones.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StateView {
    #[default]
    Approved,
    /// As if the pending revisions were approved: all of them, or only the ones named.
    Proposed {
        #[serde(default)]
        revisions: Option<BTreeSet<Uuid>>,
    },
    /// An unpublished alternative. Its records replace approved ones about the same moment.
    Alternative { id: Uuid },
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StateQuery {
    pub at: SceneRef,
    pub character_id: Uuid,
    pub boundary: SceneBoundary,
    #[serde(default)]
    pub history: bool,
    /// Also count passages placed after this scene in the manuscript.
    #[serde(default)]
    pub later_passages: bool,
    #[serde(default)]
    pub view: StateView,
    pub limit: usize,
}

#[derive(Debug, Serialize)]
pub struct StateAtScene {
    pub at: SceneRef,
    pub character_id: Uuid,
    pub boundary: SceneBoundary,
    pub time: StoryTime,
    pub order: OrderCheck,
    pub properties: Vec<PropertyState>,
    /// What the character believes, whether or not it is so.
    pub beliefs: Vec<PropertyState>,
    pub observations: Vec<Observation>,
    /// Approved records rest on passages placed after this scene, and were left out.
    pub later_omitted: bool,
    /// The names of the entities mentioned, for the author.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<Uuid, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drafts: Option<Drafts>,
    pub truncated: bool,
}

/// Whether the recorded chronology could place the changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OrderCheck {
    Checked,
    /// Recorded dates or delays contradict each other, so the order of changes stays open.
    Conflicting,
    /// The work limit stopped the check, so the order of changes stays open.
    Incomplete,
}

/// Unapproved records about the character that another view can include.
#[derive(Debug, Default, Serialize)]
pub struct Drafts {
    pub pending: BTreeSet<Uuid>,
    pub alternatives: BTreeSet<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct PropertyState {
    pub id: Uuid,
    /// Another entity when the character is the value, as with what they carry.
    pub subject_id: Uuid,
    pub predicate: String,
    pub argument_key: Option<String>,
    #[serde(flatten)]
    pub outcome: Outcome,
    /// What the approved records alone say, when the chosen view changes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Outcome>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Outcome {
    pub resolution: Resolution,
    pub value: Option<Value>,
    /// The values left open or in conflict. Null stands for an unknown value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub possible: Vec<Option<Value>>,
    /// The value comes from an earlier moment. No recorded change ended it.
    pub carried: bool,
    /// Without estimated dates and uncertain events, the answer would differ.
    pub estimated: bool,
    /// The event that brought the value about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<EventLabel>,
    /// The next recorded change.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<EventLabel>,
    pub basis: Vec<AssertionRef>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EventLabel {
    pub id: Uuid,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    /// Nothing settles the value. One possible value may still be named.
    Unknown,
    Resolved,
    Approximate,
    /// The order of events leaves more than one value possible.
    Ambiguous,
    /// Approved records give different values for this moment.
    Conflicting,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TemporalFit {
    AtPoint,
    Earlier,
    Later,
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Observation {
    pub property_id: Uuid,
    pub assertion: AssertionRef,
    pub value: Value,
    pub story_scope: StoryScope,
    pub temporal_fit: TemporalFit,
    pub modality: Modality,
    pub polarity: Polarity,
    pub epistemic_status: &'static str,
    pub review_status: ReviewStatus,
    pub historical: bool,
    pub evidence: Vec<ObservationEvidence>,
}

#[derive(Debug, Serialize)]
pub struct ObservationEvidence {
    pub source: SourceRef,
    pub freshness: ReferenceState,
}

impl Project {
    pub fn character_state_at(
        &self,
        query: StateQuery,
        scope: NarrativeScope<'_>,
    ) -> Result<StateAtScene> {
        if !(1..=MAX_ROWS).contains(&query.limit) || query.character_id.is_nil() {
            return Err(CanonError::InvalidLimit.into());
        }
        let reader = match scope {
            NarrativeScope::Author => None,
            NarrativeScope::Reader {
                assertion_receipts, ..
            } => Some(assertion_receipts),
        };
        if reader.is_some()
            && (query.history || query.later_passages || query.view != StateView::Approved)
        {
            return Err(CanonError::Unavailable.into());
        }
        let mut bindings = KnowledgeBindings::new(self)?;
        let cutoff = bindings
            .scene_position(&query.at)?
            .ok_or(CanonError::StaleReference)?;
        // A reader knows what the pages read so far told. For the author, a book of a saga set
        // later in the story comes later, whichever is read first.
        let story = if reader.is_none() && self.is_saga() {
            let manifest = self.manifest()?;
            let ranks = self.story_ranks(&manifest);
            let chapters = manifest.chapters.iter();
            chapters
                .map(|chapter| ranks[&chapter.document_id])
                .collect()
        } else {
            Vec::new()
        };
        let placed = |(chapter, scene): (usize, usize)| {
            (story.get(chapter).copied().unwrap_or(chapter), scene)
        };
        let point = placed(cutoff);
        let visible_here = |position| match query.boundary {
            _ if query.later_passages => true,
            SceneBoundary::Start => placed(position) < point,
            SceneBoundary::Event { .. } if reader.is_some() => position < cutoff,
            SceneBoundary::End | SceneBoundary::Event { .. } => placed(position) <= point,
        };
        let mut anchor = None;
        if let SceneBoundary::Event { event_id } = query.boundary {
            let record = self
                .active_canon()?
                .into_iter()
                .find(|record| record.id == event_id)
                .ok_or(CanonError::StaleReference)?;
            if !record.definition.established()
                || !matches!(
                    record.definition.entry,
                    crate::canon::Entry::Event {
                        state: EventState::Occurred,
                        ..
                    }
                )
                || !has_evidence_at(&mut bindings, &record.definition.evidence, cutoff)?
            {
                return Err(CanonError::StaleReference.into());
            }
            anchor = Some((event_id, record.definition.story_time));
        }
        let (events, chronology) = self.placed_events(&query.at, scope)?;
        if reader.is_some() && anchor.is_some_and(|(id, _)| !events.contains_key(&id)) {
            return Err(CanonError::Unavailable.into());
        }
        let mut timeline = Timeline::new(events, &chronology, anchor.map(|(id, _)| id));
        let mut result = StateAtScene {
            at: query.at.clone(),
            character_id: query.character_id,
            boundary: query.boundary,
            time: anchor.map_or(StoryTime::Unknown, |(_, time)| time),
            order: OrderCheck::Checked,
            properties: Vec::new(),
            beliefs: Vec::new(),
            observations: Vec::new(),
            later_omitted: false,
            names: BTreeMap::new(),
            drafts: reader.is_none().then(Drafts::default),
            truncated: false,
        };
        let Some(snapshot) = self.load_knowledge()? else {
            return Ok(result);
        };
        let records = snapshot.records;
        let retired = self.retired_pages()?;
        let character = retired.all_of(query.character_id);
        let properties: HashMap<_, _> = records
            .properties
            .iter()
            .map(|property| (property.id, property))
            .collect();
        let related: HashSet<_> = records
            .assertions
            .iter()
            .filter(|record| names_entity(&record.value, &character))
            .map(|record| record.property_id)
            .collect();
        let relevant: Vec<_> = records
            .assertions
            .iter()
            .map(|record| (record, properties[&record.property_id]))
            .filter(|(record, property)| {
                character.contains(&property.subject_id)
                    || related.contains(&property.id)
                    || holds(record, &character)
            })
            .collect();
        let mut reviews = HashMap::new();
        for receipt in self.knowledge_reviews()? {
            if let super::ReviewTarget::Assertion { assertion } = &receipt.binding.target {
                reviews.insert(assertion.revision.id, receipt);
            }
        }
        let selection = Selection::new(&relevant, &reviews, &query.view)?;
        if let Some(drafts) = &mut result.drafts {
            drafts.pending = selection.pending.clone();
            drafts.alternatives = selection.alternatives.clone();
        }

        let mut entries = Vec::new();
        for (record, property) in relevant {
            let id = record.revision_id;
            let approved = selection.approved.contains(&id);
            let selected = selection.selected.contains(&id);
            if record.branch != Branch::Main && !selected {
                continue;
            }
            let review_status = selection.status(record);
            let historical = record.branch == Branch::Main
                && !approved
                && (selection.is_superseded(record)
                    || matches!(
                        review_status,
                        ReviewStatus::Rejected | ReviewStatus::Superseded
                    ));
            if historical && !query.history {
                continue;
            }
            let mut current = true;
            if let Some(grant) = reader {
                let Visibility::Disclosed {
                    reader_from: Some(from),
                    ..
                } = &record.visibility
                else {
                    continue;
                };
                // A reader never falls back to an approval that a newer revision may replace.
                if !approved
                    || !selection.newest.contains(&id)
                    || !reviews
                        .get(&id)
                        .is_some_and(|receipt| grant.contains(&receipt.id))
                    || !bindings.scene_position(from)?.is_some_and(visible_here)
                {
                    continue;
                }
                current = bindings.assertion_support_is_current(record)?;
            }
            let is_change = matches!(record.story_scope, StoryScope::Since { .. });
            let mut proof = Vec::new();
            let mut supported = false;
            let mut visible = false;
            let mut later = false;
            let mut edited = false;
            for support in &record.supports {
                let positive = support.state == SupportState::Active
                    && support.relation != SupportRelation::Contradicts;
                match &support.provenance {
                    Provenance::Text { anchor } => {
                        let mut freshness = bindings.anchor_state(anchor)?;
                        let mut source = anchor.source.clone();
                        // An edit elsewhere in the chapter leaves the author's record as it was.
                        if reader.is_none()
                            && let Some(carried) = bindings.carried_anchor(anchor)?
                        {
                            freshness = ReferenceState::Current;
                            source = carried;
                        }
                        if freshness == ReferenceState::Current {
                            if !bindings.source_position(&source)?.is_some_and(visible_here) {
                                later |= positive;
                                continue;
                            }
                            visible = true;
                            supported |= positive;
                        } else {
                            edited |= positive;
                            if reader.is_some() || !(query.history || is_change) {
                                continue;
                            }
                            visible = true;
                        }
                        proof.push(ObservationEvidence { source, freshness });
                    }
                    Provenance::Manual { .. } if reader.is_none() => {
                        visible = true;
                        supported |= positive;
                    }
                    Provenance::Manual { .. } => {}
                }
            }
            supported &= current;
            if !supported && later {
                result.later_omitted |= reader.is_none() && (approved || selected);
                continue;
            }
            // A change whose passage was edited leaves the earlier value in doubt.
            let doubtful = is_change && !supported && edited;
            let entry = || -> Result<Entry<'_>> {
                Ok(Entry {
                    record,
                    pin: record.reference().map_err(super::StoreError::from)?,
                    property,
                    supported,
                    named: supported || reader.is_none(),
                })
            };
            if (approved || selected) && (supported || doubtful) {
                entries.push((approved, selected, entry()?));
            }
            if !visible || (reader.is_some() && !supported) {
                continue;
            }
            let story_scope = match record.story_scope {
                StoryScope::ObservedAt { event_id } | StoryScope::Since { event_id }
                    if reader.is_some() && !timeline.events.contains_key(&event_id) =>
                {
                    StoryScope::Unknown
                }
                scope => scope,
            };
            let temporal_fit = match timeline.fit(record.story_scope) {
                Fit::At => TemporalFit::AtPoint,
                Fit::Earlier => TemporalFit::Earlier,
                Fit::Later => TemporalFit::Later,
                Fit::Unknown => TemporalFit::Unknown,
            };
            if reader.is_some() && temporal_fit == TemporalFit::Later {
                continue;
            }
            result.observations.push(Observation {
                property_id: property.id,
                assertion: record.reference().map_err(super::StoreError::from)?,
                value: record.value.clone(),
                story_scope,
                temporal_fit,
                modality: record.modality,
                polarity: record.polarity,
                epistemic_status: epistemic_label(&record.epistemic_status),
                review_status,
                historical,
                evidence: proof,
            });
        }

        // A property of something else is shown only through a record that names the character.
        let mut shown: BTreeSet<_> = result
            .observations
            .iter()
            .filter(|row| {
                character.contains(&properties[&row.property_id].subject_id)
                    || names_entity(&row.value, &character)
            })
            .map(|row| row.property_id)
            .collect();
        let believed: BTreeSet<_> = entries
            .iter()
            .filter(|(.., entry)| holds(entry.record, &character))
            .map(|(.., entry)| entry.property.id)
            .collect();
        for (approved, selected, entry) in &entries {
            if (*approved || *selected)
                && is_statement(entry.record)
                && character.contains(&entry.property.subject_id)
                && reader.is_none()
            {
                shown.insert(entry.property.id);
            }
        }
        let previewing = query.view != StateView::Approved;
        for (ids, belief) in [(&shown, false), (&believed, true)] {
            for id in ids {
                let of_track = |entry: &Entry<'_>| {
                    entry.property.id == *id
                        && if belief {
                            holds(entry.record, &character)
                        } else {
                            is_statement(entry.record)
                        }
                };
                let selected: Vec<_> = entries
                    .iter()
                    .filter(|(_, selected, entry)| *selected && of_track(entry))
                    .map(|(.., entry)| entry)
                    .collect();
                let outcome = timeline.resolve(&selected, reader.is_none());
                let before = if previewing {
                    let approved: Vec<_> = entries
                        .iter()
                        .filter(|(approved, _, entry)| *approved && of_track(entry))
                        .map(|(.., entry)| entry)
                        .collect();
                    Some(timeline.resolve(&approved, true)).filter(|before| {
                        (before.resolution, &before.value, &before.possible)
                            != (outcome.resolution, &outcome.value, &outcome.possible)
                    })
                } else {
                    None
                };
                let property = properties[id];
                let state = PropertyState {
                    id: *id,
                    subject_id: retired
                        .now(property.subject_id)
                        .unwrap_or(property.subject_id),
                    predicate: property.predicate.clone(),
                    argument_key: property.argument_key.clone(),
                    outcome,
                    before,
                };
                if belief {
                    result.beliefs.push(state);
                } else {
                    result.properties.push(state);
                }
            }
        }
        result
            .observations
            .retain(|row| shown.contains(&row.property_id) || believed.contains(&row.property_id));
        result.order = match timeline.unplaced {
            None => OrderCheck::Checked,
            Some(Unplaced::Conflicting) => OrderCheck::Conflicting,
            Some(Unplaced::Incomplete) => OrderCheck::Incomplete,
        };
        for states in [&mut result.properties, &mut result.beliefs] {
            states.sort_by(|left, right| {
                let key = |state: &PropertyState| {
                    (
                        state.subject_id != query.character_id,
                        state.predicate.clone(),
                        state.argument_key.clone(),
                        state.id,
                    )
                };
                key(left).cmp(&key(right))
            });
            result.truncated |= states.len() > query.limit;
            states.truncate(query.limit);
        }
        result.observations.sort_by_key(|row| {
            (
                row.historical,
                row.property_id,
                row.assertion.assertion_id,
                row.assertion.revision.id,
            )
        });
        result.truncated |= result.observations.len() > query.limit;
        result.observations.truncate(query.limit);
        if reader.is_none() {
            result.names = self.mentioned_names(&result)?;
        }
        self.require_no_repair_transaction()?;
        Ok(result)
    }

    /// The events in scope with the links that still name their current versions.
    fn placed_events(
        &self,
        at: &SceneRef,
        scope: NarrativeScope<'_>,
    ) -> Result<(BTreeMap<Uuid, KnownEvent>, Chronology)> {
        let mut events = BTreeMap::new();
        let mut chronology = Chronology::default();
        for (event, links) in self.reviewed_events(Some(at.clone()), None, scope)? {
            chronology.push(
                event.id,
                event.state,
                event.authority,
                event.time,
                !event.evidence.is_empty(),
                links.into_iter().filter(|link| link.current_revision),
            );
            events.insert(
                event.id,
                KnownEvent {
                    title: event.title,
                    state: event.state,
                },
            );
        }
        Ok((events, chronology))
    }

    fn mentioned_names(&self, state: &StateAtScene) -> Result<BTreeMap<Uuid, String>> {
        let mut ids = BTreeSet::new();
        let mut mention = |value: &Value| {
            if let Value::Entity { entity } = value {
                ids.insert(entity.entity_id);
            }
        };
        for row in state.properties.iter().chain(&state.beliefs) {
            for outcome in std::iter::once(&row.outcome).chain(&row.before) {
                outcome.value.iter().for_each(&mut mention);
                outcome.possible.iter().flatten().for_each(&mut mention);
            }
        }
        for row in &state.observations {
            mention(&row.value);
        }
        ids.extend(
            state
                .properties
                .iter()
                .chain(&state.beliefs)
                .map(|row| row.subject_id)
                .filter(|id| *id != state.character_id),
        );
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let retired = self.retired_pages()?;
        let names: HashMap<_, _> = self
            .catalog_entities(None)?
            .into_iter()
            .map(|entity| (entity.id, entity.metadata.name))
            .collect();
        let name = |id: Uuid| {
            let now = retired.now(id).and_then(|now| names.get(&now));
            now.or_else(|| Some(&retired.get(id)?.name)).cloned()
        };
        Ok(ids
            .into_iter()
            .filter_map(|id| Some((id, name(id)?)))
            .collect())
    }
}

/// The records each view rests on, by revision ID.
struct Selection {
    dispositions: HashMap<Uuid, Disposition>,
    /// The latest approved revision of each main assertion.
    approved: HashSet<Uuid>,
    /// The revision number that supersedes the ones below it.
    current: HashMap<Uuid, std::num::NonZeroU32>,
    selected: HashSet<Uuid>,
    /// The latest main revision of each assertion, whatever its review.
    newest: HashSet<Uuid>,
    pending: BTreeSet<Uuid>,
    alternatives: BTreeSet<Uuid>,
}

impl Selection {
    fn new(
        relevant: &[(&AssertionRevision, &Property)],
        reviews: &HashMap<Uuid, ReviewReceipt>,
        view: &StateView,
    ) -> Result<Self> {
        let mut dispositions = HashMap::new();
        for (record, property) in relevant {
            let Some(receipt) = reviews.get(&record.revision_id) else {
                continue;
            };
            // A receipt counts only for the exact records it names.
            let assertion = record.reference().map_err(super::StoreError::from)?;
            if receipt.binding.property == property.reference()?
                && receipt.binding.target == (super::ReviewTarget::Assertion { assertion })
            {
                dispositions.insert(record.revision_id, receipt.disposition);
            }
        }
        let latest = |keep: &dyn Fn(&AssertionRevision) -> bool| {
            let mut latest = HashMap::<Uuid, &AssertionRevision>::new();
            for (record, _) in relevant {
                if keep(record) {
                    let entry = latest.entry(record.id).or_insert(*record);
                    if record.revision_number > entry.revision_number {
                        *entry = *record;
                    }
                }
            }
            latest
        };
        let is_main = |record: &AssertionRevision| record.branch == Branch::Main;
        let active = latest(&|record| {
            is_main(record) && dispositions.get(&record.revision_id) == Some(&Disposition::Approved)
        });
        let newest = latest(&is_main);
        let current = newest
            .iter()
            .map(|(id, record)| {
                let current = active.get(id).unwrap_or(record);
                (*id, current.revision_number)
            })
            .collect();
        let pending: BTreeMap<_, _> = newest
            .values()
            .filter(|record| !dispositions.contains_key(&record.revision_id))
            .map(|record| (record.revision_id, *record))
            .collect();
        let mut alternatives = BTreeSet::new();
        for (record, _) in relevant {
            if let Branch::Alternative { id } = record.branch {
                alternatives.insert(id);
            }
        }
        let mut chosen: HashMap<Uuid, &AssertionRevision> = active.clone();
        match view {
            StateView::Approved => {}
            StateView::Proposed { revisions } => {
                for id in revisions.iter().flatten() {
                    if !pending.contains_key(id) {
                        return Err(super::StoreError::StaleReview.into());
                    }
                }
                for (id, record) in &pending {
                    if revisions.as_ref().is_none_or(|named| named.contains(id)) {
                        chosen.insert(record.id, record);
                    }
                }
            }
            StateView::Alternative { id } => {
                if !alternatives.contains(id) {
                    return Err(CanonError::Unknown(*id).into());
                }
                let replacements = latest(&|record| {
                    record.branch == Branch::Alternative { id: *id }
                        && !matches!(
                            dispositions.get(&record.revision_id),
                            Some(Disposition::Rejected | Disposition::Withdrawn)
                        )
                });
                chosen.retain(|_, record| {
                    !replacements.values().any(|other| {
                        other.property_id == record.property_id
                            && other.story_scope == record.story_scope
                            && track(other) == track(record)
                    })
                });
                chosen.extend(replacements);
            }
        }
        Ok(Self {
            approved: active.values().map(|record| record.revision_id).collect(),
            selected: chosen.values().map(|record| record.revision_id).collect(),
            newest: newest.values().map(|record| record.revision_id).collect(),
            pending: pending.into_keys().collect(),
            current,
            alternatives,
            dispositions,
        })
    }

    fn status(&self, record: &AssertionRevision) -> ReviewStatus {
        match self.dispositions.get(&record.revision_id) {
            Some(Disposition::Approved) => ReviewStatus::Accepted,
            Some(Disposition::Rejected) => ReviewStatus::Rejected,
            Some(Disposition::Withdrawn) => ReviewStatus::Superseded,
            None => record.review_status,
        }
    }

    fn is_superseded(&self, record: &AssertionRevision) -> bool {
        self.current
            .get(&record.id)
            .is_some_and(|current| record.revision_number < *current)
    }
}

/// Beliefs answer a different question from statements about the same property.
fn track(record: &AssertionRevision) -> Option<Option<Uuid>> {
    match &record.epistemic_status {
        EpistemicStatus::Belief { holder } => Some(holder.as_ref().map(|holder| holder.entity_id)),
        _ => None,
    }
}

fn holds(record: &AssertionRevision, character: &HashSet<Uuid>) -> bool {
    track(record)
        .flatten()
        .is_some_and(|holder| character.contains(&holder))
}

fn names_entity(value: &Value, pages: &HashSet<Uuid>) -> bool {
    matches!(value, Value::Entity { entity } if pages.contains(&entity.entity_id))
}

fn has_evidence_at(
    bindings: &mut KnowledgeBindings<'_>,
    sources: &[SourceRef],
    cutoff: (usize, usize),
) -> Result<bool> {
    for source in sources {
        if let Some(source) = bindings.carried(source)?
            && bindings.source_position(&source)? == Some(cutoff)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn epistemic_label(status: &EpistemicStatus) -> &'static str {
    match status {
        EpistemicStatus::Observation => "observation",
        EpistemicStatus::Assertion => "assertion",
        EpistemicStatus::Belief { .. } => "belief",
        EpistemicStatus::Report => "report",
        EpistemicStatus::Hypothesis => "hypothesis",
        EpistemicStatus::Inference => "inference",
        EpistemicStatus::Unknown => "unknown",
    }
}
