//! What a property's reviewed records say about one moment. Changes and observations are weighed
//! in every order the chronology allows. Nothing is chosen because it was written last.

use super::{EventLabel, Outcome, Resolution};
use crate::{
    canon::EventState,
    chronology::{Certainty, Moment, Records, Span, Standing, Unplaced},
    knowledge::{
        AssertionRef, AssertionRevision, EpistemicStatus, Modality, Persistence, Polarity,
        Precision, Property, StoryScope, Value,
    },
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use uuid::Uuid;

pub(super) struct KnownEvent {
    pub title: String,
    pub state: EventState,
}

/// One record that takes part in the answer.
pub(super) struct Entry<'a> {
    pub record: &'a AssertionRevision,
    pub pin: AssertionRef,
    pub property: &'a Property,
    /// False for a change whose passage has been edited. It may no longer hold.
    pub supported: bool,
    /// Whether the value can be named in this view.
    pub named: bool,
}

impl Entry<'_> {
    /// The value a change leaves behind. None when the earlier one stops without a successor.
    fn change(&self) -> Option<&Value> {
        (self.named
            && self.record.polarity == Polarity::Positive
            && !matches!(self.record.value, Value::Unknown | Value::NotYetObserved))
        .then_some(&self.record.value)
    }

    fn is_certain(&self) -> bool {
        self.supported
            && matches!(
                self.record.modality,
                Modality::AsStated | Modality::Estimate
            )
    }

    fn is_approximate(&self) -> bool {
        self.record.modality == Modality::Estimate
            || matches!(
                self.record.value,
                Value::Quantity {
                    precision: Precision::Approximate,
                    ..
                }
            )
    }

    fn is_observation(&self) -> bool {
        self.supported && self.is_certain() && self.change().is_some()
    }
}

/// The question's point in story time, against the events in scope.
pub(super) struct Timeline {
    pub events: BTreeMap<Uuid, KnownEvent>,
    anchor: Option<Uuid>,
    /// The full chronology, then the same without estimates when that can differ.
    moments: Vec<Moment>,
    pub unplaced: Option<Unplaced>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Fit {
    At,
    Earlier,
    Later,
    Unknown,
}

impl Timeline {
    pub fn new(
        events: BTreeMap<Uuid, KnownEvent>,
        records: &Records,
        anchor: Option<Uuid>,
    ) -> Self {
        let mut moments = Vec::new();
        let mut unplaced = None;
        let tiers: &[_] = if records.has_estimates() {
            &[Certainty::Possible, Certainty::Confirmed]
        } else {
            &[Certainty::Possible]
        };
        for certainty in tiers {
            match records.moment(anchor, *certainty) {
                Ok(moment) => moments.push(moment),
                Err(reason) => unplaced = Some(reason),
            }
        }
        // An estimate can contradict exact dates. Those then answer alone.
        if !moments.is_empty() {
            unplaced = None;
        }
        Self {
            events,
            anchor,
            moments,
            unplaced,
        }
    }

    pub fn fit(&self, scope: StoryScope) -> Fit {
        fit(self.moments.first(), self.anchor, scope)
    }

    /// Weighs the records about one property, or about one belief a character holds.
    pub fn resolve(&mut self, entries: &[&Entry<'_>], show_next: bool) -> Outcome {
        let persistent = entries
            .first()
            .is_some_and(|entry| entry.property.persistence == Persistence::UntilTransition);
        let changes: Vec<_> = entries
            .iter()
            .filter_map(|entry| match entry.record.story_scope {
                // A plan changes nothing yet.
                StoryScope::Since { event_id }
                    if self
                        .events
                        .get(&event_id)
                        .is_none_or(|event| event.state != EventState::Planned) =>
                {
                    Some((event_id, *entry))
                }
                _ => None,
            })
            .collect();
        let observations: Vec<_> = entries
            .iter()
            .copied()
            .filter(|entry| {
                entry.is_observation()
                    && !matches!(
                        entry.record.story_scope,
                        StoryScope::Unknown | StoryScope::Since { .. }
                    )
            })
            .collect();
        let question = Question {
            changes: &changes,
            observations: &observations,
            persistent,
            anchor: self.anchor,
        };
        let mut answers = Vec::new();
        for moment in &mut self.moments {
            match question.standings(moment) {
                Ok(standings) => answers.push(question.answer(Some(moment), &standings)),
                Err(reason) => self.unplaced = Some(reason),
            }
        }
        let estimated = match &answers[..] {
            [all, confirmed] => {
                (all.resolution, &all.value, &all.possible)
                    != (confirmed.resolution, &confirmed.value, &confirmed.possible)
            }
            _ => false,
        };
        let mut answer = if answers.is_empty() {
            // Only what happens at the moment itself needs no order.
            let mut unordered: Vec<_> = (0..changes.len())
                .filter(|&index| {
                    Some(changes[index].0) == self.anchor && changes[index].1.is_certain()
                })
                .map(Some)
                .collect();
            if unordered.is_empty() {
                unordered = std::iter::once(None)
                    .chain((0..changes.len()).map(Some))
                    .collect();
            }
            let unordered: Vec<_> = unordered.into_iter().map(Standing::unplaced).collect();
            question.answer(None, &unordered)
        } else {
            answers.swap_remove(0)
        };
        let label = |id: Uuid| {
            self.events.get(&id).map(|event| EventLabel {
                id,
                title: event.title.clone(),
            })
        };
        let until = if show_next {
            let ids: BTreeSet<_> = changes
                .iter()
                .filter(|(_, entry)| entry.is_certain())
                .map(|(id, _)| *id)
                .collect();
            self.moments
                .first_mut()
                .and_then(|moment| moment.next(&ids))
        } else {
            None
        };
        Outcome {
            resolution: answer.resolution,
            value: answer.value.take(),
            possible: answer.possible,
            carried: answer.carried,
            estimated,
            since: answer.since.and_then(label),
            until: until.and_then(label),
            basis: answer.basis,
        }
    }
}

fn fit(moment: Option<&Moment>, anchor: Option<Uuid>, scope: StoryScope) -> Fit {
    let event = match scope {
        StoryScope::Timeless => return Fit::At,
        StoryScope::Unknown => return Fit::Unknown,
        StoryScope::ObservedAt { event_id } | StoryScope::Since { event_id } => Some(event_id),
        StoryScope::During { .. } => None,
    };
    if event.is_some() && event == anchor {
        return Fit::At;
    }
    let Some((moment, span)) = moment.and_then(|moment| Some((moment, span(moment, scope)?)))
    else {
        return Fit::Unknown;
    };
    if moment.ended_before(span) {
        Fit::Earlier
    } else if moment.precedes(span) {
        Fit::Later
    } else if event.is_none() && scope_is_exact(scope) && moment.is_within(span) {
        Fit::At
    } else {
        Fit::Unknown
    }
}

fn scope_is_exact(scope: StoryScope) -> bool {
    matches!(scope, StoryScope::During { time } if time.definite().is_some())
}

fn span(moment: &Moment, scope: StoryScope) -> Option<Span> {
    match scope {
        StoryScope::ObservedAt { event_id } | StoryScope::Since { event_id } => {
            moment.event(event_id)
        }
        StoryScope::During { time } => moment.time(time),
        StoryScope::Unknown | StoryScope::Timeless => None,
    }
}

struct Question<'a> {
    changes: &'a [(Uuid, &'a Entry<'a>)],
    observations: &'a [&'a Entry<'a>],
    persistent: bool,
    anchor: Option<Uuid>,
}

struct Answer {
    resolution: Resolution,
    value: Option<Value>,
    possible: Vec<Option<Value>>,
    carried: bool,
    since: Option<Uuid>,
    basis: Vec<AssertionRef>,
}

impl Question<'_> {
    fn standings(&self, moment: &mut Moment) -> Result<Vec<Standing>, Unplaced> {
        let changes: Vec<_> = self
            .changes
            .iter()
            .map(|(event, entry)| (*event, entry.is_certain()))
            .collect();
        moment.standings(&changes)
    }

    fn answer(&self, moment: Option<&Moment>, standings: &[Standing]) -> Answer {
        let mut readings: Vec<_> = standings
            .iter()
            .map(|standing| self.read(moment, standing))
            .collect();
        // An order that contradicts the records did not happen if another one agrees with them.
        if readings.iter().any(|reading| !reading.is_contradicted()) {
            readings.retain(|reading| !reading.is_contradicted());
        }
        let conflicting = readings
            .iter()
            .all(|reading| reading.is_contradicted() && !reading.loose);
        let mut possible: Vec<Option<&Value>> = Vec::new();
        for reading in &readings {
            let unknown = reading.values.is_empty().then_some(None);
            let values = reading.values.iter().chain(&reading.maybe);
            for value in values.copied().map(Some).chain(unknown) {
                if !possible.contains(&value) {
                    possible.push(value);
                }
            }
        }
        // An unknown value is easier to read after the known ones.
        possible.sort_by_key(Option::is_none);
        let since: BTreeSet<_> = readings.iter().map(|reading| reading.since).collect();
        let at_point = readings.iter().any(|reading| reading.at_point);
        let mut seen = HashSet::new();
        let basis: Vec<_> = readings
            .into_iter()
            .flat_map(|reading| reading.basis)
            .filter(|entry| seen.insert(entry.record.revision_id))
            .collect();
        let resolution = match &possible[..] {
            // A single value that may not hold yet is a possibility, not a choice.
            [] | [None] | [Some(_), None] => Resolution::Unknown,
            [Some(value)] => {
                let approximate = basis
                    .iter()
                    .any(|entry| entry.change() == Some(*value) && entry.is_approximate());
                if approximate {
                    Resolution::Approximate
                } else {
                    Resolution::Resolved
                }
            }
            _ if conflicting => Resolution::Conflicting,
            _ => Resolution::Ambiguous,
        };
        let settled = matches!(resolution, Resolution::Resolved | Resolution::Approximate);
        Answer {
            resolution,
            value: possible
                .first()
                .copied()
                .flatten()
                .filter(|_| settled)
                .cloned(),
            carried: settled && !at_point,
            since: match (since.len(), since.first()) {
                (1, Some(event)) => *event,
                _ => None,
            },
            possible: if possible.len() > 1 {
                possible.into_iter().map(|value| value.cloned()).collect()
            } else {
                Vec::new()
            },
            basis: basis.iter().map(|entry| entry.pin.clone()).collect(),
        }
    }

    /// What the records say if this change is the last one so far.
    fn read(&self, moment: Option<&Moment>, standing: &Standing) -> Reading<'_> {
        let last = standing.change().map(|index| self.changes[index]);
        let mut reading = Reading {
            since: last.map(|(event, _)| event),
            at_point: last.is_some_and(|(event, _)| Some(event) == self.anchor),
            ..Reading::default()
        };
        for (index, (event, entry)) in self.changes.iter().enumerate() {
            // Several changes at one event all hold.
            if Some(index) == standing.change()
                || (entry.is_certain() && last.is_some_and(|(last, _)| last == *event))
            {
                reading.add(entry);
            }
        }
        let holds = self.persistent || last.is_some_and(|(_, entry)| entry.change().is_some());
        for observation in self.observations {
            let scope = observation.record.story_scope;
            // What is seen at an event was so before the event changed it.
            if matches!((scope, last), (StoryScope::ObservedAt { event_id }, Some((event, _)))
                if event_id == event)
            {
                continue;
            }
            let place = moment.and_then(|moment| Some((moment, span(moment, scope)?)));
            let follows = place.and_then(|(_, span)| standing.follows(span));
            if fit(moment, self.anchor, scope) == Fit::At {
                reading.loose |= last.is_some()
                    && follows != Some(true)
                    && matches!(scope, StoryScope::ObservedAt { .. });
                reading.at_point = true;
                reading.add(observation);
            } else if holds {
                let over = place.and_then(|(moment, span)| moment.is_after(span));
                match (last.map_or(Some(true), |_| follows), over) {
                    (Some(false), _) | (_, Some(false)) => {}
                    (Some(true), Some(true)) => reading.add(observation),
                    _ => {
                        reading.maybe.extend(observation.change());
                        reading.basis.push(observation);
                    }
                }
            }
        }
        reading
    }
}

/// One way to read the records about a moment.
#[derive(Default)]
struct Reading<'a> {
    values: Vec<&'a Value>,
    /// Values seen at a time that may lie between the last change and the moment.
    maybe: Vec<&'a Value>,
    basis: Vec<&'a Entry<'a>>,
    since: Option<Uuid>,
    at_point: bool,
    /// The values may belong to two sides of the same tick.
    loose: bool,
}

impl<'a> Reading<'a> {
    fn add(&mut self, entry: &'a Entry<'a>) {
        if let Some(value) = entry.change()
            && !self.values.contains(&value)
        {
            self.values.push(value);
        }
        self.basis.push(entry);
    }

    fn is_contradicted(&self) -> bool {
        self.values.len() > 1
    }
}

/// Whether the record states what is so, or what a character believes, rather than a report.
pub(super) fn is_statement(record: &AssertionRevision) -> bool {
    matches!(
        record.epistemic_status,
        EpistemicStatus::Observation | EpistemicStatus::Assertion
    )
}
