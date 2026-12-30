//! Checks that the dates and delays recorded on reviewed events can all hold at once.
//!
//! Every event has a start and an end on one integer story-time line. Manuscript order plays no
//! part: a flashback is an event like any other. A contradiction is reported with the statements
//! that cause it, and one that needs an estimate or an outdated link is only a possible one.

mod network;
mod order;

use crate::{
    Result,
    canon::{Authority, CanonRecord, Endpoint, Entry, EventState, Gap, StoryTime},
    evidence::Evidence,
};
use narrative_core::SourceRef;
use network::{Bounds, Certified, Constraint, Failure, Network, WitnessEdge, Work};
use order::{Case, Change, Distances, distances, last_changes};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

/// Edge scans allowed for one check. A larger network is reported as incomplete.
const WORK_LIMIT: usize = 20_000_000;
const MAX_CONFLICTS: usize = 20;
/// The zero of story time, to which dates are relative.
const ORIGIN: usize = 0;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Certainty {
    /// Rests only on established events, exact dates and current links.
    Confirmed,
    /// Needs an estimate, an uncertain event or a link to an earlier version of an event.
    Possible,
}

/// One thing the author approved about the events.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Statement {
    Time {
        event_id: Uuid,
        time: StoryTime,
    },
    Order {
        before: Uuid,
        after: Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<Gap>,
        evidence: SourceRef,
    },
}

/// Statements that cannot all be true. Leaving out any one of them settles this contradiction.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Conflict {
    pub certainty: Certainty,
    pub statements: Vec<Statement>,
}

impl Conflict {
    pub(crate) fn events(&self) -> BTreeSet<Uuid> {
        self.statements
            .iter()
            .flat_map(|statement| match statement {
                Statement::Time { event_id, .. } => [*event_id, *event_id],
                Statement::Order { before, after, .. } => [*before, *after],
            })
            .collect()
    }

    fn links(&self) -> BTreeSet<(Uuid, Uuid)> {
        self.statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::Order { before, after, .. } => Some((*before, *after)),
                Statement::Time { .. } => None,
            })
            .collect()
    }
}

/// When an event without an exact date can start, given everything else.
#[derive(Debug, Serialize)]
pub struct Window {
    pub event_id: Uuid,
    pub earliest: Option<i64>,
    pub latest: Option<i64>,
    /// The bounds rest on an estimate, an uncertain event or an outdated link.
    pub estimated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// The first event ends before the second starts, whatever the open dates turn out to be.
    Before,
    After,
    /// Neither can end before the other starts.
    Overlapping,
    /// The records allow more than one order.
    Undetermined,
    /// Nothing recorded connects the two events.
    Unknown,
    /// The records about these events contradict each other.
    Conflicting,
}

/// How two events are placed. The gap runs from the end of the first to the start of the second.
#[derive(Debug, Serialize)]
pub struct Placement {
    pub first: Uuid,
    pub second: Uuid,
    pub order: Order,
    pub at_least: Option<i64>,
    pub at_most: Option<i64>,
    pub estimated: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// A plan does not say what happened.
    Planned,
    /// The passage the event or link was read from has changed.
    PassageChanged,
    /// The link names an earlier version of the other event. It can only suggest a contradiction.
    EarlierVersion,
}

#[derive(Debug, Serialize)]
pub struct Unchecked {
    pub event_id: Uuid,
    /// The later event, when the reason concerns the link between the two.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_event_id: Option<Uuid>,
    pub reason: Reason,
}

struct Event {
    id: Uuid,
    time: StoryTime,
    uncertain: bool,
}

pub(crate) struct Link {
    pub before: Uuid,
    /// The later event, whichever of the two declares the link.
    pub target: Uuid,
    pub current_revision: bool,
    pub current_evidence: bool,
    pub gap: Option<Gap>,
    pub evidence: SourceRef,
}

/// The events and links of one check.
#[derive(Default)]
pub(crate) struct Records {
    events: Vec<Event>,
    links: Vec<Link>,
    pub unchecked: Vec<Unchecked>,
}

/// What a certified network says about its events.
pub(crate) struct Outcome {
    pub conflicts: Vec<Conflict>,
    /// False when the work limit or the number of conflicts stopped the check.
    pub complete: bool,
}

/// Contradictions a change would settle or create.
#[derive(Debug, Deserialize, Serialize)]
pub struct Shift {
    pub settled: Vec<Conflict>,
    pub introduced: Vec<Conflict>,
    pub complete: bool,
}

impl Shift {
    pub(crate) fn new(before: Outcome, after: Outcome) -> Self {
        let missing = |from: &[Conflict], other: &[Conflict]| -> Vec<Conflict> {
            from.iter()
                .filter(|conflict| {
                    !other.iter().any(|item| {
                        item.certainty == conflict.certainty && item.links() == conflict.links()
                    })
                })
                .cloned()
                .collect()
        };
        Self {
            settled: missing(&before.conflicts, &after.conflicts),
            introduced: missing(&after.conflicts, &before.conflicts),
            complete: before.complete && after.complete,
        }
    }
}

impl Records {
    /// Reads approved events, with the story times a change would give them.
    pub fn read<'a>(
        records: impl IntoIterator<Item = &'a CanonRecord>,
        time: impl Fn(Uuid) -> Option<StoryTime>,
        evidence: &mut Evidence<'_>,
    ) -> Result<Self> {
        let events: Vec<_> = records
            .into_iter()
            .filter(|record| matches!(record.definition.entry, Entry::Event { .. }))
            .collect();
        let targets: HashMap<_, _> = events.iter().map(|record| (record.id, *record)).collect();
        let mut result = Self::default();
        for record in &events {
            let definition = &record.definition;
            let Entry::Event { state, .. } = definition.entry else {
                continue;
            };
            let mut supported = false;
            for source in &definition.evidence {
                supported |= evidence.carried(source)?.is_some();
            }
            let mut links = Vec::new();
            for edge in &definition.dependencies {
                let Endpoint::Record {
                    record_id,
                    revision,
                } = &edge.target
                else {
                    continue;
                };
                let (Some((before, target)), Some(active)) = (
                    edge.relation.in_order(record.id, *record_id),
                    targets.get(record_id),
                ) else {
                    continue;
                };
                let carried = evidence.carried(&edge.evidence)?;
                links.push(Link {
                    before,
                    target,
                    current_revision: active.answers(edge.relation, revision),
                    current_evidence: carried.is_some(),
                    gap: edge.gap,
                    evidence: carried.unwrap_or_else(|| edge.evidence.clone()),
                });
            }
            result.push(
                record.id,
                state,
                definition.authority,
                time(record.id).unwrap_or(definition.story_time),
                supported,
                links,
            );
        }
        Ok(result)
    }

    pub fn push(
        &mut self,
        id: Uuid,
        state: EventState,
        authority: Authority,
        time: StoryTime,
        supported: bool,
        links: impl IntoIterator<Item = Link>,
    ) {
        let mut skip = |event_id, linked_event_id, reason| {
            self.unchecked.push(Unchecked {
                event_id,
                linked_event_id,
                reason,
            });
        };
        if state == EventState::Planned {
            return skip(id, None, Reason::Planned);
        }
        if !supported {
            return skip(id, None, Reason::PassageChanged);
        }
        for link in links {
            if !link.current_evidence {
                skip(link.before, Some(link.target), Reason::PassageChanged);
                continue;
            }
            if !link.current_revision {
                skip(link.before, Some(link.target), Reason::EarlierVersion);
            }
            self.links.push(link);
        }
        self.events.push(Event {
            id,
            time,
            uncertain: state == EventState::Uncertain || authority == Authority::Draft,
        });
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Finds the contradictions, confirmed ones first.
    pub fn conflicts(&self) -> Outcome {
        let mut work = Work::new(WORK_LIMIT);
        let mut dropped = HashSet::new();
        let mut outcome = Outcome {
            conflicts: Vec::new(),
            complete: true,
        };
        for certainty in [Certainty::Confirmed, Certainty::Possible] {
            self.search(certainty, &mut dropped, &mut work, &mut outcome);
            if !outcome.complete {
                break;
            }
        }
        outcome
    }

    pub fn confirmed_conflicts(&self) -> Outcome {
        let mut outcome = Outcome {
            conflicts: Vec::new(),
            complete: true,
        };
        self.search(
            Certainty::Confirmed,
            &mut HashSet::new(),
            &mut Work::new(WORK_LIMIT),
            &mut outcome,
        );
        outcome
    }

    /// Each contradiction found sets its own links aside, so that others can show.
    fn search(
        &self,
        certainty: Certainty,
        dropped: &mut HashSet<usize>,
        work: &mut Work,
        outcome: &mut Outcome,
    ) {
        loop {
            let model = Model::new(self, certainty, dropped);
            match model.first_conflict(work) {
                Ok(None) => return,
                Ok(Some(cycle)) => {
                    let links: Vec<_> = cycle
                        .iter()
                        .filter_map(|edge| match model.basis[edge.constraint] {
                            Basis::Link(index) => Some(index),
                            Basis::Time(_) | Basis::Span => None,
                        })
                        .collect();
                    if outcome.conflicts.len() == MAX_CONFLICTS || links.is_empty() {
                        outcome.complete = false;
                        return;
                    }
                    dropped.extend(links);
                    outcome.conflicts.push(Conflict {
                        certainty,
                        statements: model.statements(&cycle),
                    });
                }
                Err(_) => {
                    outcome.complete = false;
                    return;
                }
            }
        }
    }

    /// Where events without an exact date can start. Empty unless every record holds together.
    pub fn windows(&self) -> Vec<Window> {
        let spread = |certainty| -> Option<BTreeMap<Uuid, Bounds>> {
            let model = Model::new(self, certainty, &HashSet::new());
            let mut work = Work::new(WORK_LIMIT);
            let network = Network::new(model.nodes(), &model.constraints).ok()?;
            let bounds = network
                .certify(ORIGIN, &mut work)
                .and_then(|component| component.spread(ORIGIN, &mut work))
                .ok()?;
            Some(
                bounds
                    .into_iter()
                    .filter(|(node, _)| node % 2 == 1)
                    .map(|(node, bounds)| (model.events[node / 2].id, bounds))
                    .collect(),
            )
        };
        let Some(all) = spread(Certainty::Possible) else {
            return Vec::new();
        };
        let confirmed = spread(Certainty::Confirmed).unwrap_or_default();
        self.events
            .iter()
            .filter(|event| {
                matches!(
                    event.time,
                    StoryTime::Unknown | StoryTime::Approximate { .. }
                )
            })
            .filter_map(|event| {
                let bounds = all.get(&event.id)?;
                let (earliest, latest) = (tick(bounds.lower), tick(bounds.upper));
                let known = event.time.bounds();
                // The author's own estimate is not news.
                if (earliest, latest) == (known.map(|time| time.0), known.map(|time| time.1)) {
                    return None;
                }
                Some(Window {
                    event_id: event.id,
                    earliest,
                    latest,
                    estimated: confirmed.get(&event.id) != Some(bounds),
                })
            })
            .collect()
    }

    /// How two events are placed. None when either is not part of the check.
    pub fn place(&self, first: Uuid, second: Uuid) -> Option<Placement> {
        let known = |certainty| {
            let model = Model::new(self, certainty, &HashSet::new());
            let network = Network::new(model.nodes(), &model.constraints).ok()?;
            let (a, b) = (model.start(first)?, model.start(second)?);
            let mut work = Work::new(WORK_LIMIT);
            Some(network.certify(a, &mut work).and_then(|component| {
                let gap = between(&component, a + 1, b, &mut work)?;
                let back = between(&component, b + 1, a, &mut work)?;
                Ok((gap, back))
            }))
        };
        let answer = known(Certainty::Possible)?;
        let mut placement = Placement {
            first,
            second,
            order: Order::Unknown,
            at_least: None,
            at_most: None,
            estimated: false,
        };
        match &answer {
            Ok((gap, back)) => {
                let certain = |bounds: &Bounds| bounds.lower.is_some_and(|gap| gap >= 1);
                let excluded = |bounds: &Bounds| bounds.upper.is_some_and(|gap| gap < 1);
                placement.order = if certain(gap) {
                    Order::Before
                } else if certain(back) {
                    Order::After
                } else if excluded(gap) && excluded(back) {
                    Order::Overlapping
                } else {
                    Order::Undetermined
                };
                placement.at_least = tick(gap.lower);
                placement.at_most = tick(gap.upper);
                placement.estimated =
                    !matches!(known(Certainty::Confirmed), Some(Ok(sure)) if sure == (*gap, *back));
            }
            Err(Failure::Inconsistent(_)) => placement.order = Order::Conflicting,
            Err(_) => {}
        }
        Some(placement)
    }
}

/// One moment of the story: the end of an event, or a time nothing is known about.
pub(crate) struct Moment {
    nodes: usize,
    constraints: Vec<Constraint>,
    starts: HashMap<Uuid, usize>,
    uncertain: HashSet<Uuid>,
    certainty: Certainty,
    node: usize,
    around: Distances,
    work: Work,
}

/// A stretch of story time, as points at fixed distances from nodes of the network.
#[derive(Clone, Copy)]
pub(crate) struct Span {
    start: (usize, i128),
    end: (usize, i128),
}

/// What the records say about a claim. None when they leave it open.
type Known = Option<bool>;

/// The chronology cannot place the moment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Unplaced {
    Conflicting,
    Incomplete,
}

impl From<Failure> for Unplaced {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Inconsistent(_) => Self::Conflicting,
            _ => Self::Incomplete,
        }
    }
}

/// A way the story can stand at a moment, given the changes asked about.
pub(crate) struct Standing(Case);

impl Standing {
    /// No recorded chronology relates the change to anything.
    pub fn unplaced(change: Option<usize>) -> Self {
        Self(Case {
            change,
            from_change: Distances::new(),
        })
    }

    pub fn change(&self) -> Option<usize> {
        self.0.change
    }

    /// Whether the span starts after the last change.
    pub fn follows(&self, span: Span) -> Known {
        if self.0.change.is_none() {
            return Some(true);
        }
        let from = &self.0.from_change;
        if reach(from, span.start).0.is_some_and(|gap| gap >= 1) {
            Some(true)
        } else if reach(from, span.end).1.is_some_and(|gap| gap < 0) {
            Some(false)
        } else {
            None
        }
    }
}

fn reach(from: &Distances, (node, offset): (usize, i128)) -> (Option<i128>, Option<i128>) {
    from.get(&node).map_or((None, None), |bounds| {
        (
            bounds.lower.and_then(|gap| gap.checked_add(offset)),
            bounds.upper.and_then(|gap| gap.checked_add(offset)),
        )
    })
}

impl Records {
    /// The end of an event against every other recorded event. Links that name an earlier version
    /// of an event have to be left out beforehand.
    pub fn moment(
        &self,
        event: Option<Uuid>,
        certainty: Certainty,
    ) -> std::result::Result<Moment, Unplaced> {
        let model = Model::new(self, certainty, &HashSet::new());
        let (nodes, node) = match event.and_then(|id| model.start(id)) {
            Some(start) => (model.nodes(), start + 1),
            None => (model.nodes() + 1, model.nodes()),
        };
        let mut work = Work::new(WORK_LIMIT);
        let around = distances(nodes, &model.constraints, node, &mut work)?;
        Ok(Moment {
            nodes,
            uncertain: model
                .events
                .iter()
                .filter(|event| event.uncertain)
                .map(|event| event.id)
                .collect(),
            constraints: model.constraints,
            starts: model.starts,
            certainty,
            node,
            around,
            work,
        })
    }

    /// Whether anything rests on more than exact dates and established events.
    pub fn has_estimates(&self) -> bool {
        self.events
            .iter()
            .any(|event| event.uncertain || matches!(event.time, StoryTime::Approximate { .. }))
    }
}

impl Moment {
    pub fn event(&self, id: Uuid) -> Option<Span> {
        let start = *self.starts.get(&id)?;
        Some(Span {
            start: (start, 0),
            end: (start + 1, 0),
        })
    }

    /// An estimate has no place in a confirmed chronology.
    pub fn time(&self, time: StoryTime) -> Option<Span> {
        if self.certainty == Certainty::Confirmed && matches!(time, StoryTime::Approximate { .. }) {
            return None;
        }
        let (start, end) = time.bounds()?;
        Some(Span {
            start: (ORIGIN, start.into()),
            end: (ORIGIN, end.into()),
        })
    }

    /// Whether the span is over at this moment.
    pub fn is_after(&self, span: Span) -> Known {
        if reach(&self.around, span.end).1.is_some_and(|gap| gap <= 0) {
            Some(true)
        } else if self.precedes(span) {
            Some(false)
        } else {
            None
        }
    }

    pub fn ended_before(&self, span: Span) -> bool {
        reach(&self.around, span.end).1.is_some_and(|gap| gap < 0)
    }

    pub fn precedes(&self, span: Span) -> bool {
        reach(&self.around, span.start)
            .0
            .is_some_and(|gap| gap >= 1)
    }

    /// Whether the span certainly includes this moment.
    pub fn is_within(&self, span: Span) -> bool {
        reach(&self.around, span.start)
            .1
            .is_some_and(|gap| gap <= 0)
            && reach(&self.around, span.end).0.is_some_and(|gap| gap >= 0)
    }

    /// Every way the changes can stand at this moment. Each change takes hold when its event ends,
    /// and comes with whether it is certain in itself.
    pub fn standings(
        &mut self,
        changes: &[(Uuid, bool)],
    ) -> std::result::Result<Vec<Standing>, Unplaced> {
        let changes: Vec<_> = changes
            .iter()
            .map(|&(event, certain)| {
                let node = self.starts.get(&event).map(|start| start + 1);
                Change {
                    node,
                    certain: certain && node.is_some() && !self.uncertain.contains(&event),
                }
            })
            .collect();
        let cases = last_changes(
            self.nodes,
            &self.constraints,
            self.node,
            &changes,
            &mut self.work,
        )?;
        // The moment itself is consistent, so the changes are not.
        if cases.is_empty() {
            return Err(Unplaced::Conflicting);
        }
        Ok(cases.into_iter().map(Standing).collect())
    }

    /// The event among these that comes next, when their order is known.
    pub fn next(&mut self, events: &BTreeSet<Uuid>) -> Option<Uuid> {
        let later: Vec<_> = events
            .iter()
            .filter(|id| !self.uncertain.contains(id))
            .filter(|id| self.event(**id).is_some_and(|span| self.precedes(span)))
            .copied()
            .collect();
        if let [only] = later[..] {
            return Some(only);
        }
        later.iter().copied().find(|id| {
            let from = distances(
                self.nodes,
                &self.constraints,
                self.starts[id] + 1,
                &mut self.work,
            );
            from.is_ok_and(|from| {
                later.iter().all(|other| {
                    other == id
                        || reach(&from, (self.starts[other] + 1, 0))
                            .0
                            .is_some_and(|gap| gap >= 1)
                })
            })
        })
    }
}

/// Bounds outside the range of story time say nothing useful.
fn tick(bound: Option<i128>) -> Option<i64> {
    bound.and_then(|bound| i64::try_from(bound).ok())
}

fn between(
    component: &Certified,
    from: usize,
    to: usize,
    work: &mut Work,
) -> std::result::Result<Bounds, Failure> {
    component.bounds(from, to, work)
}

/// What a constraint comes from. The span of an event states nothing.
#[derive(Clone, Copy)]
enum Basis {
    Time(usize),
    Link(usize),
    Span,
}

struct Model<'a> {
    records: &'a Records,
    events: Vec<&'a Event>,
    starts: HashMap<Uuid, usize>,
    constraints: Vec<Constraint>,
    basis: Vec<Basis>,
}

impl<'a> Model<'a> {
    fn new(records: &'a Records, certainty: Certainty, dropped: &HashSet<usize>) -> Self {
        let possible = certainty == Certainty::Possible;
        let events: Vec<_> = records
            .events
            .iter()
            .filter(|event| possible || !event.uncertain)
            .collect();
        // The origin comes first, then the start and end of each event.
        let starts: HashMap<_, _> = events
            .iter()
            .enumerate()
            .map(|(index, event)| (event.id, 1 + index * 2))
            .collect();
        let mut model = Self {
            records,
            events,
            starts,
            constraints: Vec::new(),
            basis: Vec::new(),
        };
        for index in 0..model.events.len() {
            let start = 1 + index * 2;
            let time = model.events[index].time;
            model.add(Basis::Span, start, start + 1, Some(0), None);
            match time {
                StoryTime::Unknown => {}
                StoryTime::Exact { tick } => {
                    model.add(Basis::Time(index), ORIGIN, start, Some(tick), Some(tick));
                    model.add(
                        Basis::Time(index),
                        ORIGIN,
                        start + 1,
                        Some(tick),
                        Some(tick),
                    );
                }
                StoryTime::Interval { start: from, end } => {
                    model.add(Basis::Time(index), ORIGIN, start, Some(from), Some(from));
                    model.add(Basis::Time(index), ORIGIN, start + 1, Some(end), Some(end));
                }
                StoryTime::Approximate { earliest, latest } if possible => {
                    model.add(Basis::Time(index), ORIGIN, start, Some(earliest), None);
                    model.add(Basis::Time(index), ORIGIN, start + 1, None, Some(latest));
                }
                StoryTime::Approximate { .. } => {}
            }
        }
        for (index, link) in records.links.iter().enumerate() {
            if dropped.contains(&index) || !(possible || link.current_revision) {
                continue;
            }
            let (Some(before), Some(after)) = (model.start(link.before), model.start(link.target))
            else {
                continue;
            };
            let gap = link.gap.unwrap_or_default();
            model.add(
                Basis::Link(index),
                before + 1,
                after,
                Some(gap.at_least.unwrap_or(1)),
                gap.at_most,
            );
        }
        model
    }

    fn add(
        &mut self,
        basis: Basis,
        from: usize,
        to: usize,
        lower: Option<i64>,
        upper: Option<i64>,
    ) {
        self.constraints.push(Constraint {
            from,
            to,
            lower,
            upper,
        });
        self.basis.push(basis);
    }

    fn nodes(&self) -> usize {
        1 + self.events.len() * 2
    }

    fn start(&self, id: Uuid) -> Option<usize> {
        self.starts.get(&id).copied()
    }

    /// Checks each connected group of events on its own.
    fn first_conflict(
        &self,
        work: &mut Work,
    ) -> std::result::Result<Option<Vec<WitnessEdge>>, Failure> {
        let network = Network::new(self.nodes(), &self.constraints)?;
        let mut checked = vec![false; self.nodes()];
        for node in 0..self.nodes() {
            if checked[node] {
                continue;
            }
            match network.certify(node, work) {
                Ok(component) => {
                    for &node in component.nodes() {
                        checked[node] = true;
                    }
                }
                Err(Failure::Inconsistent(cycle)) => return Ok(Some(cycle)),
                Err(failure) => return Err(failure),
            }
        }
        Ok(None)
    }

    /// The approved statements along a cycle, starting from a date when there is one.
    fn statements(&self, cycle: &[WitnessEdge]) -> Vec<Statement> {
        let mut statements: Vec<Statement> = Vec::new();
        for edge in cycle {
            let statement = match self.basis[edge.constraint] {
                Basis::Span => continue,
                Basis::Time(index) => Statement::Time {
                    event_id: self.events[index].id,
                    time: self.events[index].time,
                },
                Basis::Link(index) => {
                    let link = &self.records.links[index];
                    Statement::Order {
                        before: link.before,
                        after: link.target,
                        gap: link.gap,
                        evidence: link.evidence.clone(),
                    }
                }
            };
            if !statements.contains(&statement) {
                statements.push(statement);
            }
        }
        // Two dates follow each other in the cycle, on either side of the origin.
        let dates = |statement: &Statement| matches!(statement, Statement::Time { .. });
        if let Some(first) = (0..statements.len()).find(|&index| {
            dates(&statements[index]) && !dates(&statements[(index + 1) % statements.len()])
        }) {
            statements.rotate_left(first);
        }
        statements
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use narrative_core::{ByteRange, ContentHash};

    fn event(records: &mut Records, id: Uuid, tick: Option<i64>, before: Option<Uuid>) {
        let link = before.map(|target| Link {
            before: id,
            target,
            current_revision: true,
            current_evidence: true,
            gap: None,
            evidence: SourceRef {
                document_id: id,
                revision_id: id,
                revision_sha256: ContentHash::of(b""),
                block_id: id,
                byte_range: ByteRange { start: 0, end: 1 },
            },
        });
        let time = tick.map_or(StoryTime::Unknown, |tick| StoryTime::Exact { tick });
        records.push(
            id,
            EventState::Occurred,
            Authority::Manuscript,
            time,
            true,
            link,
        );
    }

    #[test]
    fn stopping_at_the_conflict_limit_is_reported() {
        for (pairs, complete) in [(MAX_CONFLICTS, true), (MAX_CONFLICTS + 1, false)] {
            let mut records = Records::default();
            for _ in 0..pairs {
                let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
                event(&mut records, first, Some(5), Some(second));
                event(&mut records, second, Some(5), None);
            }
            let outcome = records.conflicts();
            assert_eq!(outcome.conflicts.len(), MAX_CONFLICTS);
            assert_eq!(outcome.complete, complete);
        }
    }

    #[test]
    fn a_long_book_is_checked_within_the_work_limit() {
        let ids: Vec<_> = (0..5_000).map(|_| Uuid::new_v4()).collect();
        let build = |last| {
            let mut records = Records::default();
            for (index, id) in ids.iter().enumerate() {
                let tick = match index {
                    0 => Some(0),
                    4_999 => Some(last),
                    _ => None,
                };
                event(&mut records, *id, tick, ids.get(index + 1).copied());
            }
            records
        };
        let records = build(5_000);
        let outcome = records.conflicts();
        assert!(outcome.complete && outcome.conflicts.is_empty());
        let windows = records.windows();
        assert_eq!(windows.len(), 4_998);
        assert!(
            windows
                .iter()
                .all(|item| item.latest == item.earliest.map(|tick| tick + 1))
        );
        let outcome = build(4_998).conflicts();
        assert!(outcome.complete);
        assert_eq!(outcome.conflicts.len(), 1);
        assert_eq!(outcome.conflicts[0].statements.len(), 5_001);
    }
}
