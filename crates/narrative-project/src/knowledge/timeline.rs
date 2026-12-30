use crate::{
    Project, ReferenceState, Result,
    canon::{
        Audience, Authority, CanonError, CanonQuery, CanonRevision, Endpoint, Entry, EventState,
        Gap, SceneRef, StoryTime,
    },
    chronology::{Conflict, Link, Placement, Records, Unchecked, Window},
    evidence::Evidence,
};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const MAX_ROWS: usize = 100;

/// Reader access is assembled by the host. A tool request cannot widen it.
#[derive(Clone, Copy)]
pub enum NarrativeScope<'a> {
    Author,
    Reader {
        assertion_receipts: &'a [Uuid],
        event_revisions: &'a [CanonRevision],
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimelineQuery {
    pub at: Option<SceneRef>,
    pub character_id: Option<Uuid>,
    pub limit: usize,
}

#[derive(Debug, Serialize)]
pub struct StoryEvents {
    pub events: Vec<StoryEvent>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct StoryEvent {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub title: String,
    pub state: EventState,
    pub authority: Authority,
    pub time: StoryTime,
    pub evidence: Vec<SourceRef>,
    pub before: Vec<EventLink>,
}

#[derive(Debug, Serialize)]
pub struct EventLink {
    pub event_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<Gap>,
    pub evidence: SourceRef,
}

/// Whether the dates and delays recorded on reviewed events can all hold.
#[derive(Debug, Serialize)]
pub struct Chronology {
    /// How many events took part in the check.
    pub checked_events: usize,
    pub conflicts: Vec<Conflict>,
    /// Where events without an exact date can start. Empty while a contradiction remains.
    pub windows: Vec<Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<Placement>,
    /// Events and links left out of the check or trusted less.
    pub unchecked: Vec<Unchecked>,
    /// The events named above, with the current passages they were read from.
    pub events: Vec<NamedEvent>,
    /// False when a limit stopped the check before all contradictions were ruled out.
    pub complete: bool,
}

impl Chronology {
    /// Drops the least important detail to fit a smaller reply. False when only the answer is left.
    pub fn shorten(&mut self) -> bool {
        let shorter = self.windows.pop().is_some()
            || self.unchecked.pop().is_some()
            || (self.conflicts.len() > 1 && self.conflicts.pop().is_some());
        let mentioned = self.mentioned();
        self.events.retain(|event| mentioned.contains(&event.id));
        shorter
    }

    fn mentioned(&self) -> BTreeSet<Uuid> {
        let mut ids: BTreeSet<_> = self.windows.iter().map(|window| window.event_id).collect();
        ids.extend(
            self.placement
                .iter()
                .flat_map(|item| [item.first, item.second]),
        );
        for item in &self.unchecked {
            ids.insert(item.event_id);
            ids.extend(item.linked_event_id);
        }
        ids.extend(self.conflicts.iter().flat_map(Conflict::events));
        ids
    }
}

#[derive(Debug, Serialize)]
pub struct NamedEvent {
    pub id: Uuid,
    pub title: String,
    pub evidence: Vec<SourceRef>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventPair {
    pub first: Uuid,
    pub second: Uuid,
}

impl Project {
    pub fn story_events(
        &self,
        query: TimelineQuery,
        scope: NarrativeScope<'_>,
    ) -> Result<StoryEvents> {
        if !(1..=MAX_ROWS).contains(&query.limit) {
            return Err(CanonError::InvalidLimit.into());
        }
        let mut found = self.reviewed_events(query.at, query.character_id, scope)?;
        found.sort_by_key(|(event, _)| {
            (event.time.bounds().is_none(), event.time.bounds(), event.id)
        });
        let truncated = found.len() > query.limit;
        found.truncate(query.limit);
        let shown: BTreeSet<_> = found.iter().map(|(event, _)| event.id).collect();
        let events = found
            .into_iter()
            .map(|(mut event, links)| {
                event.before = links
                    .into_iter()
                    .filter(|link| {
                        link.current_revision
                            && link.current_evidence
                            && shown.contains(&link.target)
                    })
                    .map(|link| EventLink {
                        event_id: link.target,
                        gap: link.gap,
                        evidence: link.evidence,
                    })
                    .collect();
                event
            })
            .collect();
        self.require_no_repair_transaction()?;
        Ok(StoryEvents { events, truncated })
    }

    /// Checks the recorded dates, order and delays of reviewed events against each other. The
    /// order of the chapters plays no part.
    pub fn check_chronology(
        &self,
        at: Option<SceneRef>,
        between: Option<EventPair>,
        scope: NarrativeScope<'_>,
    ) -> Result<Chronology> {
        let mut named = BTreeMap::new();
        let mut records = Records::default();
        for (event, links) in self.reviewed_events(at, None, scope)? {
            records.push(
                event.id,
                event.state,
                event.authority,
                event.time,
                !event.evidence.is_empty(),
                links,
            );
            named.insert(event.id, (event.title, event.evidence));
        }
        let placement = between
            .map(|pair| {
                for id in [pair.first, pair.second] {
                    if !named.contains_key(&id) {
                        return Err(CanonError::Unknown(id));
                    }
                }
                Ok(records.place(pair.first, pair.second))
            })
            .transpose()?
            .flatten();
        let outcome = records.conflicts();
        let windows = if outcome.complete && outcome.conflicts.is_empty() {
            records.windows()
        } else {
            Vec::new()
        };
        let mut chronology = Chronology {
            checked_events: records.len(),
            conflicts: outcome.conflicts,
            windows,
            placement,
            unchecked: records.unchecked,
            events: Vec::new(),
            complete: outcome.complete,
        };
        let mentioned = chronology.mentioned();
        chronology.events = named
            .into_iter()
            .filter(|(id, _)| mentioned.contains(id))
            .map(|(id, (title, evidence))| NamedEvent {
                id,
                title,
                evidence,
            })
            .collect();
        self.require_no_repair_transaction()?;
        Ok(chronology)
    }

    /// The events in scope, each with its precedence links to other events in scope.
    pub(super) fn reviewed_events(
        &self,
        at: Option<SceneRef>,
        character_id: Option<Uuid>,
        scope: NarrativeScope<'_>,
    ) -> Result<Vec<(StoryEvent, Vec<Link>)>> {
        let mut bindings = super::KnowledgeBindings::new(self)?;
        let cutoff = at
            .as_ref()
            .map(|at| {
                bindings
                    .scene_position(at)?
                    .ok_or_else(|| crate::Error::from(CanonError::StaleReference))
            })
            .transpose()?;
        let active = self.active_canon()?;
        let visible = match scope {
            NarrativeScope::Author => None,
            NarrativeScope::Reader {
                event_revisions, ..
            } => {
                let at = at.ok_or(CanonError::Unavailable)?;
                let result = self.query_canon_revisions(
                    CanonQuery {
                        at,
                        audience: Audience::Reader,
                        during: None,
                        limit: MAX_ROWS,
                    },
                    event_revisions,
                )?;
                Some(
                    result
                        .records
                        .into_iter()
                        .map(|record| (record.id, (record.revision, record.evidence)))
                        .collect::<BTreeMap<_, _>>(),
                )
            }
        };
        let mut evidence = Evidence::new(self)?;
        let character = match character_id {
            Some(id) => Some(self.retired_pages()?.all_of(id)),
            None => None,
        };
        let mut events = Vec::new();
        let mut declared = Vec::new();
        for record in &active {
            let Entry::Event {
                title,
                state,
                participants,
                ..
            } = &record.definition.entry
            else {
                continue;
            };
            if character.as_ref().is_some_and(|pages| {
                !participants
                    .iter()
                    .any(|entry| pages.contains(&entry.entity_id))
            }) {
                continue;
            }
            let sources = if let Some(visible) = &visible {
                let Some((revision, sources)) = visible.get(&record.id) else {
                    continue;
                };
                if *revision != record.revision {
                    continue;
                }
                sources.clone()
            } else {
                let mut sources = Vec::new();
                for source in &record.definition.evidence {
                    sources.extend(evidence.carried(source)?);
                }
                sources
            };
            if visible.is_some() && sources.is_empty() {
                continue;
            }
            declared.push((record.id, &record.definition.dependencies));
            events.push(StoryEvent {
                id: record.id,
                revision: record.revision.clone(),
                title: title.clone(),
                state: *state,
                authority: record.definition.authority,
                time: record.definition.story_time,
                evidence: sources,
                before: Vec::new(),
            });
        }
        let shown: BTreeSet<_> = events.iter().map(|event: &StoryEvent| event.id).collect();
        let targets: BTreeMap<_, _> = active
            .iter()
            .filter(|record| shown.contains(&record.id))
            .map(|record| (record.id, record))
            .collect();
        // Each link is listed with the earlier event, whichever of the two declares it.
        let mut links = BTreeMap::<Uuid, Vec<Link>>::new();
        for (declaring, edges) in declared {
            for edge in edges {
                let Endpoint::Record {
                    record_id,
                    revision,
                } = &edge.target
                else {
                    continue;
                };
                let (Some((before, target)), Some(active)) = (
                    edge.relation.in_order(declaring, *record_id),
                    targets.get(record_id),
                ) else {
                    continue;
                };
                let current = match &visible {
                    None => evidence.carried(&edge.evidence)?,
                    Some(_) => (evidence.state(&edge.evidence)? == ReferenceState::Current)
                        .then(|| edge.evidence.clone()),
                };
                let link = Link {
                    before,
                    target,
                    current_revision: active.answers(edge.relation, revision),
                    current_evidence: current.is_some(),
                    gap: edge.gap,
                    evidence: current.unwrap_or_else(|| edge.evidence.clone()),
                };
                // A reader learns nothing about links outside the grant or the pinned scene.
                if visible.is_some()
                    && (!link.current_revision
                        || !link.current_evidence
                        || bindings
                            .source_position(&link.evidence)?
                            .zip(cutoff)
                            .is_none_or(|(position, cutoff)| position > cutoff))
                {
                    continue;
                }
                links.entry(before).or_default().push(link);
            }
        }
        Ok(events
            .into_iter()
            .map(|event| {
                let links = links.remove(&event.id).unwrap_or_default();
                (event, links)
            })
            .collect())
    }
}
