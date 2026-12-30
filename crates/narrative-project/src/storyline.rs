//! The events of the book on one line, and the changes an author makes to their order.
//!
//! The line is a reading of the recorded order, never a record of its own. Two neighbours
//! whose order nothing states are told apart from two that are ordered. Moving an event
//! rewrites links only, so every event keeps its text, its passage and its history.

use crate::{
    Project, Result,
    canon::{
        Authority, CanonError, CanonRecord, CanonRevision, Definition, Dependency, Endpoint,
        EntityRef, Entry, EventState, Gap, Relation, StoryTime,
    },
    chronology::{Certainty, Conflict, Records, Shift},
    evidence::Evidence,
};
use narrative_core::{ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Storyline {
    /// Events with a place first, in story order. The others follow in the order of telling.
    pub events: Vec<StorylineEvent>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StorylineEvent {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub title: String,
    pub state: EventState,
    pub authority: Authority,
    pub time: StoryTime,
    pub participants: Vec<Uuid>,
    pub scene_id: Option<Uuid>,
    /// Current passages only. Empty once the author rewrote them.
    pub evidence: Vec<SourceRef>,
    /// Whether anything says when the event happens.
    pub placed: bool,
    /// False when nothing orders the event and the one shown before it.
    pub follows_previous: bool,
    /// False while only the analysis of the book stands behind the event.
    pub confirmed: bool,
}

/// Where an event goes: between two neighbours of the line, or at one of its ends.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    pub after: Option<Uuid>,
    pub before: Option<Uuid>,
}

/// What moving an event would do. Nothing is written until the author applies it.
#[derive(Debug, Serialize)]
pub struct MovePreview {
    /// Binds the exact versions and links the author saw.
    pub approval: ContentHash,
    pub changed: bool,
    /// Recorded orders that no longer hold.
    pub removed: Vec<RemovedOrder>,
    /// Contradictions the move would create with recorded dates and delays.
    pub conflicts: Vec<Conflict>,
    /// Whether one of them is certain, which refuses the move.
    pub blocked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct RemovedOrder {
    pub before: Uuid,
    pub after: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<Gap>,
}

/// One recorded order that counts, with the record that states it.
struct Order {
    before: Uuid,
    after: Uuid,
    declaring: Uuid,
    index: usize,
    gap: Option<Gap>,
}

struct Line {
    active: Vec<CanonRecord>,
    /// The current passages of each event.
    evidence: BTreeMap<Uuid, Vec<SourceRef>>,
    scenes: BTreeMap<Uuid, Uuid>,
    /// Chapter and position of each event, with the books of a saga in the order of the story.
    told: BTreeMap<Uuid, (usize, usize, Uuid)>,
    orders: Vec<Order>,
    /// Orders that exact dates imply.
    dated: Vec<(Uuid, Uuid)>,
    placed: Vec<Uuid>,
}

/// A record, the version it had, and what it says with its new links.
type Relinked = (Uuid, CanonRevision, Definition);

struct Plan {
    /// Records with new links. The moved event comes last.
    changes: Vec<Relinked>,
    removed: Vec<RemovedOrder>,
}

fn is_event(record: &CanonRecord) -> Option<EventState> {
    match record.definition.entry {
        Entry::Event { state, .. } => Some(state),
        Entry::Claim { .. } => None,
    }
}

impl Line {
    fn read(project: &Project) -> Result<Self> {
        Self::of(project, project.active_canon()?)
    }

    fn of(project: &Project, active: Vec<CanonRecord>) -> Result<Self> {
        let manifest = project.manifest()?;
        let mut check = Evidence::at_manifest(project, manifest.clone());
        let ranks = project.story_ranks(&manifest);
        let mut books: BTreeMap<Uuid, Option<Uuid>> = BTreeMap::new();
        let mut line = Self {
            active: Vec::new(),
            evidence: BTreeMap::new(),
            scenes: BTreeMap::new(),
            told: BTreeMap::new(),
            orders: Vec::new(),
            dated: Vec::new(),
            placed: Vec::new(),
        };
        for record in active.iter().filter(|record| is_event(record).is_some()) {
            let mut sources = Vec::new();
            for source in &record.definition.evidence {
                sources.extend(check.carried(source)?);
            }
            let first = sources.first().or(record.definition.evidence.first());
            let position = first.and_then(|source| {
                let index = manifest
                    .chapters
                    .iter()
                    .position(|chapter| chapter.document_id == source.document_id)?;
                let scene = manifest.chapters[index]
                    .revision(source.revision_id)?
                    .scenes
                    .iter()
                    .find(|scene| scene.blocks.iter().any(|block| block.id == source.block_id))?;
                let book = project.book_named(&manifest.chapters[index].file_name);
                books.insert(record.id, book.map(|book| book.id));
                Some((
                    ranks[&source.document_id],
                    source.byte_range.start,
                    scene.id,
                ))
            });
            let (chapter, start) = position.map_or((usize::MAX, 0), |(chapter, start, scene)| {
                line.scenes.insert(record.id, scene);
                (chapter, start)
            });
            line.told.insert(record.id, (chapter, start, record.id));
            line.evidence.insert(record.id, sources);
        }
        // Plans and events without their passage hold no order.
        let counted: HashMap<Uuid, &CanonRecord> = active
            .iter()
            .filter(|record| is_event(record).is_some_and(|state| state != EventState::Planned))
            .filter(|record| !line.evidence[&record.id].is_empty())
            .map(|record| (record.id, record))
            .collect();
        for record in counted.values() {
            for (index, edge) in record.definition.dependencies.iter().enumerate() {
                let Endpoint::Record {
                    record_id,
                    revision,
                } = &edge.target
                else {
                    continue;
                };
                if let Some((before, after)) = edge.relation.in_order(record.id, *record_id)
                    && counted
                        .get(record_id)
                        .is_some_and(|target| target.answers(edge.relation, revision))
                    && check.carried(&edge.evidence)?.is_some()
                {
                    line.orders.push(Order {
                        before,
                        after,
                        declaring: record.id,
                        index,
                        gap: edge.gap,
                    });
                }
            }
        }
        line.orders
            .sort_by_key(|order| (order.before, order.after, order.declaring, order.index));
        let mut dated: Vec<_> = counted
            .values()
            .filter_map(|record| Some((record.definition.story_time.bounds()?, record.id)))
            .collect();
        dated.sort_unstable();
        for (index, ((start, _), later)) in dated.iter().enumerate() {
            let earlier = dated[..index].iter().filter(|((_, end), _)| end < start);
            line.dated.extend(earlier.map(|(_, id)| (*id, *later)));
        }
        let mut connected: BTreeSet<Uuid> = dated.iter().map(|(_, id)| *id).collect();
        connected.extend(
            line.orders
                .iter()
                .flat_map(|order| [order.before, order.after]),
        );
        // The first event a book tells starts its line, so that the others have a neighbour.
        let mut started: BTreeSet<_> = connected.iter().map(|id| books.get(id)).collect();
        let mut told: Vec<_> = counted.keys().copied().collect();
        told.sort_unstable_by_key(|id| line.told[id]);
        for id in told {
            if started.insert(books.get(&id)) {
                connected.insert(id);
            }
        }
        line.placed = line.arrange(&connected);
        line.active = active;
        Ok(line)
    }

    fn edges(&self) -> impl Iterator<Item = (Uuid, Uuid)> {
        self.orders
            .iter()
            .map(|order| (order.before, order.after))
            .chain(self.dated.iter().copied())
    }

    /// Story order where it is known, and the order of telling everywhere else. Events of a
    /// contradiction are all shown, starting with the first one told.
    fn arrange(&self, events: &BTreeSet<Uuid>) -> Vec<Uuid> {
        let edges: BTreeSet<_> = self.edges().collect();
        let mut told: Vec<_> = events.iter().map(|id| self.told[id]).collect();
        told.sort_unstable();
        let rank: HashMap<Uuid, usize> = told
            .iter()
            .enumerate()
            .map(|(rank, (.., id))| (*id, rank))
            .collect();
        let edges = edges
            .iter()
            .map(|(before, after)| (rank[before], rank[after]));
        arrange(told.len(), edges)
            .into_iter()
            .map(|rank| told[rank].2)
            .collect()
    }

    fn record(&self, id: Uuid) -> Result<&CanonRecord> {
        self.active
            .iter()
            .find(|record| record.id == id)
            .ok_or_else(|| CanonError::Unknown(id).into())
    }

    /// The position a place names on the line without the event. The neighbours must still be
    /// neighbours.
    fn position(&self, moved: Option<Uuid>, place: Place) -> Result<usize> {
        let line: Vec<_> = self
            .placed
            .iter()
            .copied()
            .filter(|id| Some(*id) != moved)
            .collect();
        let index = match place.after {
            Some(id) => line.iter().position(|item| *item == id).map(|at| at + 1),
            None => Some(0),
        };
        index
            .filter(|index| line.get(*index).copied() == place.before)
            .ok_or_else(|| CanonError::StaleReference.into())
    }

    fn link(&self, relation: Relation, target: Uuid, evidence: SourceRef) -> Result<Dependency> {
        Ok(Dependency {
            relation,
            target: Endpoint::Record {
                record_id: target,
                revision: self.record(target)?.revision.clone(),
            },
            evidence,
            gap: None,
        })
    }

    fn passage(&self, id: Uuid) -> Result<SourceRef> {
        self.evidence
            .get(&id)
            .and_then(|sources| sources.first().cloned())
            .ok_or_else(|| CanonError::StaleReference.into())
    }

    /// The links that put an event at a place, or that take it off the line.
    fn plan(&self, moved: Uuid, place: Option<Place>) -> Result<Plan> {
        let state = is_event(self.record(moved)?).ok_or(CanonError::InvalidDependency)?;
        let rank: HashMap<Uuid, usize> = self
            .placed
            .iter()
            .filter(|id| **id != moved)
            .enumerate()
            .map(|(rank, id)| (*id, rank))
            .collect();
        let position = match place {
            Some(_) if state == EventState::Planned => {
                return Err(CanonError::InvalidDependency.into());
            }
            Some(place) => {
                self.passage(moved)?;
                Some(self.position(Some(moved), place)?)
            }
            None => None,
        };
        let (removed, kept): (Vec<_>, Vec<_>) = self.orders.iter().partition(|order| {
            let other = match moved {
                id if id == order.before => order.after,
                id if id == order.after => order.before,
                _ => return false,
            };
            position.is_none_or(|position| {
                let is_earlier = rank.get(&other).is_some_and(|rank| *rank < position);
                is_earlier != (order.after == moved)
            })
        });
        let kept = kept.iter().map(|order| (order.before, order.after));
        let mut edges = followers(kept.chain(self.dated.iter().copied()));
        let mut added = Vec::new();
        let mut add = |before: Uuid, after: Uuid, declaring: Uuid| {
            if before != after && !reaches(&edges, before, after) {
                edges.entry(before).or_default().push(after);
                added.push((before, after, declaring));
            }
        };
        if let Some(Place { after, before }) = place {
            if let Some(after) = after {
                add(after, moved, moved);
            }
            if let Some(before) = before {
                add(moved, before, moved);
            }
        }
        // What the event held together stays in order without it.
        for earlier in self.orders.iter().filter(|order| order.after == moved) {
            for later in self.orders.iter().filter(|order| order.before == moved) {
                add(earlier.before, later.after, later.after);
            }
        }
        let mut changes = self.relinked(&removed, added)?;
        changes.sort_by_key(|(id, ..)| *id == moved);
        Ok(Plan {
            changes,
            removed: removed
                .into_iter()
                .map(|order| RemovedOrder {
                    before: order.before,
                    after: order.after,
                    gap: order.gap,
                })
                .collect(),
        })
    }

    /// The new links of the events that stay when others go. What those held together stays in
    /// order without them.
    fn without(&self, gone: &HashSet<Uuid>) -> Result<Vec<Relinked>> {
        let stays =
            |(before, after): &(Uuid, Uuid)| !gone.contains(before) && !gone.contains(after);
        let mut edges = followers(self.edges().filter(stays));
        let recorded = followers(self.orders.iter().map(|order| (order.before, order.after)));
        let mut bridges = Vec::new();
        for before in recorded.keys().filter(|id| !gone.contains(id)) {
            let mut seen = HashSet::new();
            let mut open = vec![*before];
            while let Some(id) = open.pop() {
                for next in recorded.get(&id).into_iter().flatten() {
                    if gone.contains(next) {
                        if seen.insert(*next) {
                            open.push(*next);
                        }
                    } else if gone.contains(&id) && seen.insert(*next) {
                        bridges.push((*before, *next));
                    }
                }
            }
        }
        // The nearest neighbours first: their links make the longer ones needless.
        let rank: HashMap<Uuid, usize> = self.placed.iter().copied().zip(0..).collect();
        bridges.sort_unstable_by_key(|(before, after)| (rank[after], Reverse(rank[before])));
        let mut added = Vec::new();
        for (before, after) in bridges {
            if before != after && !reaches(&edges, before, after) {
                edges.entry(before).or_default().push(after);
                added.push((before, after, after));
            }
        }
        let removed: Vec<_> = self
            .orders
            .iter()
            .filter(|order| !gone.contains(&order.declaring))
            .filter(|order| !stays(&(order.before, order.after)))
            .collect();
        self.relinked(&removed, added)
    }

    /// Records with their links changed: without some orders, and with others that name the
    /// record that states them.
    fn relinked(
        &self,
        removed: &[&Order],
        added: Vec<(Uuid, Uuid, Uuid)>,
    ) -> Result<Vec<Relinked>> {
        let mut dropped: BTreeMap<Uuid, BTreeSet<usize>> = BTreeMap::new();
        for order in removed {
            dropped
                .entry(order.declaring)
                .or_default()
                .insert(order.index);
        }
        let mut gained: BTreeMap<Uuid, Vec<Dependency>> = BTreeMap::new();
        for (before, after, declaring) in added {
            let (relation, target) = if declaring == after {
                (Relation::Follows, before)
            } else {
                (Relation::Precedes, after)
            };
            let link = self.link(relation, target, self.passage(declaring)?)?;
            gained.entry(declaring).or_default().push(link);
        }
        let changed: BTreeSet<Uuid> = dropped.keys().chain(gained.keys()).copied().collect();
        let mut changes = Vec::new();
        for id in changed {
            let record = self.record(id)?;
            let mut definition = record.definition.clone();
            let dropped = dropped.remove(&id).unwrap_or_default();
            let gained = gained.remove(&id).unwrap_or_default();
            let mut index = 0;
            definition.dependencies.retain(|edge| {
                let keep = !dropped.contains(&index)
                    // A link that no longer counts gives way to the one that states it again.
                    && !gained.iter().any(|link| {
                        link.relation == edge.relation && link.target.same_target(&edge.target)
                    });
                index += 1;
                keep
            });
            definition.dependencies.extend(gained);
            changes.push((id, record.revision.clone(), definition));
        }
        Ok(changes)
    }

    fn preview(&self, project: &Project, moved: Uuid, plan: &Plan) -> Result<MovePreview> {
        let mut evidence = Evidence::new(project)?;
        let mut check = |records: &[CanonRecord]| {
            Ok::<_, crate::Error>(Records::read(records, |_| None, &mut evidence)?.conflicts())
        };
        let mut after = self.active.clone();
        for (id, _, definition) in &plan.changes {
            if let Some(record) = after.iter_mut().find(|record| record.id == *id) {
                record.definition = definition.clone();
            }
        }
        let outcome = check(&after)?;
        // An approval is refused while its event stands in any certain contradiction.
        let changed: BTreeSet<_> = plan.changes.iter().map(|(id, ..)| *id).collect();
        let standing: Vec<_> = outcome
            .conflicts
            .iter()
            .filter(|conflict| {
                conflict.certainty == Certainty::Confirmed
                    && !conflict.events().is_disjoint(&changed)
            })
            .cloned()
            .collect();
        let blocked = !standing.is_empty();
        let mut conflicts = Shift::new(check(&self.active)?, outcome).introduced;
        for conflict in standing {
            if !conflicts.contains(&conflict) {
                conflicts.push(conflict);
            }
        }
        Ok(MovePreview {
            approval: ContentHash::of(&serde_json::to_vec(&(moved, &plan.changes))?),
            changed: !plan.changes.is_empty(),
            removed: plan.removed.clone(),
            blocked,
            conflicts,
        })
    }
}

/// Orders events known by their rank in the telling. Where the story departs from the telling,
/// the smaller group leaves its place: a memory joins the events it belongs with, and a
/// chapter told ahead of time waits for what comes before it.
fn arrange(count: usize, edges: impl Iterator<Item = (usize, usize)>) -> Vec<usize> {
    let mut earlier = vec![Vec::new(); count];
    let mut later = vec![Vec::new(); count];
    for (before, after) in edges {
        earlier[after].push(before);
        later[before].push(after);
    }
    let mut left = vec![true; count];
    let mut line = Vec::with_capacity(count);
    let mut start = 0;
    while let Some(first) = (start..count).find(|event| left[*event]) {
        start = first;
        let is_ready = |event: usize| earlier[event].iter().all(|other| !left[*other]);
        let next = (first..count)
            .filter(|event| left[*event])
            .find_map(|event| {
                if is_ready(event) {
                    return Some(event);
                }
                let before = reached(&earlier, event, &left);
                let last = before.iter().max()?;
                let held = reached(&later, event, &left);
                let held = 1 + held.iter().filter(|other| *other < last).count();
                (before.len() < held)
                    .then(|| before.into_iter().filter(|other| is_ready(*other)).min())
                    .flatten()
            });
        let next = next.unwrap_or(first);
        left[next] = false;
        line.push(next);
    }
    line
}

/// The remaining events that links lead to from one event, without it.
fn reached(links: &[Vec<usize>], from: usize, left: &[bool]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut open_to = left.to_vec();
    open_to[from] = false;
    let mut open = vec![from];
    while let Some(event) = open.pop() {
        for next in &links[event] {
            if std::mem::take(&mut open_to[*next]) {
                found.push(*next);
                open.push(*next);
            }
        }
    }
    found
}

/// What comes right after each event.
fn followers(edges: impl Iterator<Item = (Uuid, Uuid)>) -> HashMap<Uuid, Vec<Uuid>> {
    let mut later: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    for (before, after) in edges {
        later.entry(before).or_default().push(after);
    }
    later
}

fn reaches(later: &HashMap<Uuid, Vec<Uuid>>, from: Uuid, to: Uuid) -> bool {
    let mut seen = HashSet::from([from]);
    let mut open = vec![from];
    while let Some(id) = open.pop() {
        for next in later.get(&id).into_iter().flatten() {
            if *next == to {
                return true;
            }
            if seen.insert(*next) {
                open.push(*next);
            }
        }
    }
    false
}

impl Project {
    /// Every approved event, for its author. No reader scope uses this.
    pub fn storyline(&self) -> Result<Storyline> {
        let line = Line::read(self)?;
        let review = self.analysis_review()?;
        let retired = self.retired_pages()?;
        let edges: HashSet<_> = line.edges().collect();
        let placed: HashSet<_> = line.placed.iter().copied().collect();
        let mut others: Vec<_> = line
            .told
            .values()
            .filter(|(.., id)| !placed.contains(id))
            .copied()
            .collect();
        others.sort_unstable();
        let mut previous = None;
        let mut events = Vec::with_capacity(line.told.len());
        for id in line
            .placed
            .iter()
            .copied()
            .chain(others.into_iter().map(|(.., id)| id))
        {
            let record = line.record(id)?;
            let Entry::Event {
                title,
                state,
                participants,
                ..
            } = &record.definition.entry
            else {
                continue;
            };
            events.push(StorylineEvent {
                id,
                revision: record.revision.clone(),
                title: title.clone(),
                state: *state,
                authority: record.definition.authority,
                time: record.definition.story_time,
                participants: {
                    let mut seen = HashSet::new();
                    let pages = participants
                        .iter()
                        .filter_map(|item| retired.now(item.entity_id));
                    pages.filter(|id| seen.insert(*id)).collect()
                },
                scene_id: line.scenes.get(&id).copied(),
                evidence: line.evidence[&id].clone(),
                placed: placed.contains(&id),
                // Neighbours are ordered only by a direct link: nothing fits between them.
                follows_previous: previous.is_some_and(|other| edges.contains(&(other, id))),
                confirmed: review.is_confirmed(id, record.worded_by.as_deref()),
            });
            previous = Some(id);
        }
        self.require_no_repair_transaction()?;
        Ok(Storyline { events })
    }

    /// Shows what putting an event at a place would change. No place takes it off the line.
    pub fn preview_event_move(&self, id: Uuid, place: Option<Place>) -> Result<MovePreview> {
        let line = Line::read(self)?;
        let plan = line.plan(id, place)?;
        line.preview(self, id, &plan)
    }

    /// Applies the move the author saw. Each step leaves an order that holds, and repeating an
    /// interrupted move completes it.
    pub fn move_event(
        &self,
        id: Uuid,
        place: Option<Place>,
        approval: &ContentHash,
        actor: &str,
    ) -> Result<()> {
        let line = Line::read(self)?;
        let plan = line.plan(id, place)?;
        let preview = line.preview(self, id, &plan)?;
        if preview.approval != *approval {
            return Err(CanonError::StaleReview.into());
        }
        if preview.blocked {
            return Err(CanonError::Conflict.into());
        }
        for (id, base, definition) in &plan.changes {
            self.relink_canon(*id, base, definition, actor)?;
        }
        Ok(())
    }

    /// Records a new approved event at a place, or without one.
    pub fn record_event(
        &self,
        mut definition: Definition,
        place: Option<Place>,
        actor: &str,
    ) -> Result<CanonRecord> {
        let Entry::Event { state, .. } = definition.entry else {
            return Err(CanonError::InvalidDependency.into());
        };
        if let Some(place) = place.filter(|_| state != EventState::Planned) {
            let line = Line::read(self)?;
            line.position(None, place)?;
            let source = definition
                .evidence
                .first()
                .cloned()
                .ok_or(CanonError::MissingField("source evidence"))?;
            for (relation, target) in [
                (Relation::Follows, place.after),
                (Relation::Precedes, place.before),
            ] {
                if let Some(target) = target {
                    let link = line.link(relation, target, source.clone())?;
                    definition.dependencies.push(link);
                }
            }
        }
        self.canon_writer()?.record(&definition, actor)
    }

    /// Corrects the title or the people of an event, for its author. Its passage, its order and
    /// its history stay. A page that was removed stays among the people without being shown.
    pub fn correct_event(
        &self,
        id: Uuid,
        revision: &CanonRevision,
        new_title: &str,
        people: &[Uuid],
        actor: &str,
    ) -> Result<()> {
        let record = self.canon_record(id, None)?;
        let retired = self.retired_pages()?;
        let mut definition = record.definition.clone();
        let Entry::Event {
            title,
            participants,
            ..
        } = &mut definition.entry
        else {
            return Err(CanonError::InvalidDependency.into());
        };
        title.clear();
        title.push_str(new_title.trim());
        let mut kept = HashSet::new();
        participants.retain(|item| match retired.now(item.entity_id) {
            Some(now) => people.contains(&now) && kept.insert(now),
            None => true,
        });
        for id in people {
            if kept.insert(*id) {
                participants.push(EntityRef {
                    entity_id: *id,
                    revision: self.catalog_entity(*id, None)?.revision,
                });
            }
        }
        // Repeating an interrupted correction finds it done.
        if definition == record.definition {
            return Ok(());
        }
        if record.revision != *revision {
            return Err(CanonError::StaleReview.into());
        }
        self.reword_canon(id, revision, &definition, actor)?;
        Ok(())
    }

    /// Takes an event back. The events it stood between keep their order.
    pub fn withdraw_event(&self, id: Uuid, revision: &CanonRevision, actor: &str) -> Result<()> {
        self.withdraw_events(&[(id, revision.clone())], actor)
    }

    /// Takes several events back at once, from one reading of the records.
    pub fn withdraw_events(&self, events: &[(Uuid, CanonRevision)], actor: &str) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let mut writer = self.canon_writer()?;
        let line = Line::of(self, writer.active().to_vec())?;
        for (id, revision) in events {
            if line.record(*id)?.revision != *revision {
                return Err(CanonError::StaleReview.into());
            }
        }
        let gone: HashSet<_> = events.iter().map(|(id, _)| *id).collect();
        // An interruption leaves an order that holds, with some of the events still there.
        for (id, base, definition) in &line.without(&gone)? {
            writer.relink(*id, base, definition, actor)?;
        }
        for (id, revision) in events {
            writer.withdraw(*id, revision, actor)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::arrange;

    #[test]
    fn the_smaller_group_leaves_its_place_in_the_telling() {
        let line = |count, edges: &[(usize, usize)]| arrange(count, edges.iter().copied());
        assert_eq!(line(4, &[]), [0, 1, 2, 3]);
        // 4 is a memory of what happened between 0 and 1. The loose event 3 keeps its place.
        assert_eq!(line(5, &[(0, 1), (1, 2), (0, 4), (4, 1)]), [0, 4, 1, 2, 3]);
        // 0 opens the book, but happens after the chapters 1 to 3. The loose event 2 stays.
        assert_eq!(line(5, &[(1, 3), (3, 0), (0, 4)]), [1, 2, 3, 0, 4]);
        // Events of a contradiction are all shown.
        assert_eq!(line(3, &[(1, 2), (2, 1)]), [0, 1, 2]);
    }
}
