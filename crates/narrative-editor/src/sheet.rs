//! What the Story Bible says about one page, and about the people of a scene as it opens.
//!
//! A sheet reads the changes along the author's timeline, so an order that only the telling
//! suggests counts here. The character state query stays strict about it. Nothing is stored.

use crate::{
    Result,
    analysis::{self, ArticleView},
    naming::PageNames,
    storyline::{ChangeView, Effect, StorylineView, spaced},
};
use narrative_core::SourceRef;
use narrative_project::{
    Entity, FrozenChapter, Project, Scene,
    articles::Over,
    canon::{Authority, CanonError, CanonRevision, EventState},
    knowledge::Value,
    storyline::StorylineEvent,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct PageSheet {
    /// What stays true of the page whatever happens.
    pub traits: Vec<Trait>,
    /// How things stand after the last event of the story.
    pub standing: Vec<Standing>,
    /// Who or what was at the page, in story order, when it is a place.
    pub stays: Vec<Stay>,
    /// Everything that happens to the page: in story order first, then what has no place there.
    pub events: Vec<SheetEvent>,
    pub names: BTreeMap<Uuid, String>,
    pub passages: BTreeMap<Uuid, Passage>,
    /// The text of the page, once a model or the author has written it.
    pub article: Option<ArticleView>,
}

#[derive(Debug, Serialize)]
pub struct SceneSheet {
    /// The people the scene is about come first.
    pub people: Vec<PersonSheet>,
    pub names: BTreeMap<Uuid, String>,
    pub passages: BTreeMap<Uuid, Passage>,
}

#[derive(Debug, Serialize)]
pub struct PersonSheet {
    pub id: Uuid,
    pub traits: Vec<Trait>,
    /// How things stand when the scene opens.
    pub standing: Vec<Standing>,
    /// The last event with this person before the scene.
    pub last: Option<Uuid>,
    /// What happens to them in the scene.
    pub here: Vec<SheetEvent>,
}

/// What someone or something is. Its passage has the words of the book that say so.
#[derive(Debug, Serialize)]
pub struct Trait {
    pub id: Uuid,
    pub subject_id: Uuid,
    pub predicate: &'static str,
    pub value: Value,
    /// Only the author says it.
    pub written: bool,
    /// The passages that say it after the first one.
    pub also: Vec<Passage>,
}

/// One thing that holds, with the event that brought it about.
#[derive(Debug, Serialize)]
pub struct Standing {
    #[serde(flatten)]
    pub change: ChangeView,
    pub since: Uuid,
}

/// One stay at a place, from the event that led there to the next place on record.
#[derive(Debug, Serialize)]
pub struct Stay {
    pub who: Uuid,
    pub since: Uuid,
    /// The part of the place where the event led, in the words of the scene.
    pub at: Option<String>,
    pub next: Option<Next>,
}

/// Where someone went next. The value is unknown when the text only says that they left.
#[derive(Debug, Serialize)]
pub struct Next {
    pub value: Value,
    pub since: Uuid,
}

#[derive(Debug, Serialize)]
pub struct SheetEvent {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub participants: Vec<Uuid>,
    pub state: EventState,
    /// Whether the event has its place in the story.
    pub placed: bool,
    /// Told in passing, so it happens at another time than its scene.
    pub recalled: bool,
    /// Only the changes that concern the page.
    pub changes: Vec<ChangeView>,
}

/// An event or a trait a sheet names, with its passage while it still reads the same.
#[derive(Debug, Serialize)]
pub struct Passage {
    pub title: String,
    pub source: Option<SourceRef>,
}

/// What a page has become at a point of the story.
pub(crate) struct Until {
    pub story: Arc<StorylineView>,
    pub standing: Vec<Standing>,
    pub events: Vec<SheetEvent>,
    /// What concerns the page after the point, in the order of the story.
    pub later: Vec<SheetEvent>,
}

/// Where a reading of the story stops.
#[derive(Clone, Copy)]
pub(crate) enum Point<'a> {
    End,
    /// Right before a scene.
    Opening(&'a FrozenChapter, &'a Scene),
    /// Once the book of a saga that ends with this chapter is told.
    Close(Uuid),
}

/// What the story says about one page up to a point.
pub(crate) fn until(project: &Project, id: Uuid, at: Point<'_>) -> Result<Until> {
    let story = crate::storyline::read(project)?;
    let ranks = project.story_ranks(&project.manifest()?);
    let over = analysis::over(project, id)?;
    Ok(until_in(&story, &ranks, &over, id, at, None))
}

/// The same from what was already read, as if the book did not have the scene `without`. `over`
/// is what the text of the page says no longer holds.
pub(crate) fn until_in(
    story: &Arc<StorylineView>,
    ranks: &HashMap<Uuid, usize>,
    over: &[Over],
    id: Uuid,
    at: Point<'_>,
    without: Option<Uuid>,
) -> Until {
    let opening = match at {
        Point::End => None,
        Point::Opening(chapter, scene) => Some(opening(ranks, story, chapter, scene)),
        Point::Close(last) => Some(told_before(ranks, story, (last, usize::MAX))),
    };
    let (before, after) = story.events.split_at(opening.unwrap_or(story.events.len()));
    let counts = |event: &&StorylineEvent| without.is_none() || event.scene_id != without;
    let mut standing = standing(story, before.iter().filter(counts), id);
    let place = match at {
        Point::End => None,
        Point::Opening(chapter, scene) => {
            Some((chapter.chapter().document_id, scene.byte_range.start))
        }
        Point::Close(last) => Some((last, usize::MAX)),
    };
    drop_over(ranks, over, place, &mut standing);
    let concerning = |events: &[StorylineEvent]| {
        let events = events.iter().filter(counts);
        events.filter_map(|event| about(story, event, id)).collect()
    };
    let (events, later) = (concerning(before), concerning(after));
    Until {
        standing,
        events,
        later,
        story: story.clone(),
    }
}

pub(crate) fn page(project: &Project, id: Uuid) -> Result<PageSheet> {
    let story = crate::storyline::read(project)?;
    let ranks = project.story_ranks(&project.manifest()?);
    let over = analysis::over(project, id)?;
    let article = analysis::article(project, id)?;
    Ok(page_of(&story, &ranks, &over, id, article))
}

/// The same from a story that was already read, or from the part of it a reader has come to.
pub(crate) fn page_of(
    story: &Arc<StorylineView>,
    ranks: &HashMap<Uuid, usize>,
    over: &[Over],
    id: Uuid,
    article: Option<ArticleView>,
) -> PageSheet {
    let Until {
        story,
        standing,
        events,
        later: _,
    } = until_in(story, ranks, over, id, Point::End, None);
    let mut mentions = Mentions::default();
    mentions.add(id, &standing, &events);
    let traits = traits(&story, id);
    mentions.traits.extend(traits.iter().map(|row| row.id));
    let stays = stays(&story, id);
    for next in stays.iter().filter_map(|stay| stay.next.as_ref()) {
        mentions.events.push(next.since);
        if let Value::Entity { entity } = &next.value {
            mentions.pages.push(entity.entity_id);
        }
    }
    let parts = article.iter().flat_map(|article| &article.parts);
    mentions.pages.extend(parts.filter_map(|part| part.about));
    let (names, passages) = mentions.resolve(&story);
    PageSheet {
        traits,
        standing,
        stays,
        events,
        names,
        passages,
        article,
    }
}

/// Where the story last puts someone, with the passage that says so.
pub(crate) fn last_place(
    story: &Arc<StorylineView>,
    ranks: &HashMap<Uuid, usize>,
    over: &[Over],
    id: Uuid,
) -> Option<(Value, Option<SourceRef>)> {
    let mut held = standing(story, &story.events, id);
    drop_over(ranks, over, None, &mut held);
    let is_place = |row: &&Standing| {
        row.change.subject_id == id
            && row.change.predicate == "place"
            && row.change.believed_by.is_none()
    };
    let row = held.iter().find(is_place)?;
    let event = story.events.iter().find(|event| event.id == row.since)?;
    Some((row.change.value.clone(), event.evidence.first().cloned()))
}

/// Leaves out what stopped holding without an event that says so, as the text of the page tells.
/// `place` is where the reading of the book stops.
fn drop_over(
    ranks: &HashMap<Uuid, usize>,
    over: &[Over],
    place: Option<(Uuid, usize)>,
    standing: &mut Vec<Standing>,
) {
    let at = |(document, start): (Uuid, usize)| (ranks.get(&document).copied(), start);
    standing.retain(|row| {
        !over.iter().any(|over| {
            let by = (over.by.document_id, over.by.byte_range.start);
            over.change == row.change.id && place.is_none_or(|place| at(by) < at(place))
        })
    });
}

pub(crate) fn scene(project: &Project, document_id: Uuid, scene_id: Uuid) -> Result<SceneSheet> {
    let chapter = project.chapter_by_id(document_id)?;
    let scene = chapter
        .revision()
        .scenes
        .iter()
        .find(|scene| scene.id == scene_id)
        .ok_or_else(|| narrative_project::Error::from(CanonError::StaleReference))?;
    let text = spaced(scene.byte_range.slice(chapter.source()).unwrap_or_default());
    let story = crate::storyline::read(project)?;
    let ranks = project.story_ranks(&project.manifest()?);
    let opening = opening(&ranks, &story, &chapter, scene);

    let here: Vec<_> = story
        .events
        .iter()
        .filter(|event| event.scene_id == Some(scene_id))
        .collect();
    let mut people = Vec::new();
    let entities = project.catalog_entities(None)?;
    let names = PageNames::of(&entities);
    let is_person = |entity: &&Entity| entity.metadata.kind == "character";
    for entity in entities.iter().filter(is_person) {
        let events = here
            .iter()
            .filter(|event| event.participants.contains(&entity.id))
            .count();
        let written: usize = names.page(entity.id).counts(&text).iter().sum();
        if events + written > 0 {
            people.push((events, written, entity.id));
        }
    }
    people.sort_by_key(|(events, written, _)| std::cmp::Reverse((*events, *written)));

    let mut mentions = Mentions::default();
    let place = (document_id, scene.byte_range.start);
    let sheets = people
        .into_iter()
        .map(|(.., id)| {
            let before = &story.events[..opening];
            let mut standing = standing(&story, before, id);
            let over = analysis::over(project, id)?;
            drop_over(&ranks, &over, Some(place), &mut standing);
            let person = PersonSheet {
                id,
                traits: traits(&story, id),
                standing,
                last: before
                    .iter()
                    .rev()
                    .find(|event| happened(event) && event.participants.contains(&id))
                    .map(|event| event.id),
                here: here
                    .iter()
                    .filter_map(|event| about(&story, event, id))
                    .collect(),
            };
            mentions.add(id, &person.standing, &person.here);
            let traits = person.traits.iter().map(|row| row.id);
            mentions.traits.extend(traits);
            mentions.events.extend(person.last);
            Ok(person)
        })
        .collect::<Result<_>>()?;
    // A person the scene only names takes part in no event yet.
    let pages: HashSet<_> = mentions.pages.iter().copied().collect();
    let (mut names, passages) = mentions.resolve(&story);
    let named = entities.into_iter().filter(|it| pages.contains(&it.id));
    names.extend(named.map(|entity| (entity.id, entity.metadata.name)));
    Ok(SceneSheet {
        people: sheets,
        names,
        passages,
    })
}

fn traits(story: &StorylineView, id: Uuid) -> Vec<Trait> {
    story
        .traits
        .iter()
        .filter(|row| row.subject_id == id)
        .map(|row| Trait {
            id: row.id,
            subject_id: id,
            predicate: row.kind.predicate(),
            value: Value::Text {
                text: row.text.clone(),
            },
            written: row.quote.is_none(),
            also: row
                .also
                .iter()
                .map(|(source, quote)| Passage {
                    title: quote.clone(),
                    source: Some(source.clone()),
                })
                .collect(),
        })
        .collect()
}

/// How many events of the line are over when the scene opens. A scene with events of its own
/// starts right before the first of them, wherever the book tells it. Any other scene follows
/// what the book has told so far.
fn opening(
    ranks: &HashMap<Uuid, usize>,
    story: &StorylineView,
    chapter: &FrozenChapter,
    scene: &Scene,
) -> usize {
    if let Some(first) = story
        .events
        .iter()
        .position(|event| is_told_here(story, event) && event.scene_id == Some(scene.id))
    {
        return first;
    }
    told_before(
        ranks,
        story,
        (chapter.chapter().document_id, scene.byte_range.start),
    )
}

fn is_told_here(story: &StorylineView, event: &StorylineEvent) -> bool {
    event.placed && !is_recalled(story, event)
}

/// How many events of the line are over once the text is read up to a place, with the books of a
/// saga in the order of the story.
fn told_before(ranks: &HashMap<Uuid, usize>, story: &StorylineView, place: (Uuid, usize)) -> usize {
    let rank = |document| ranks.get(&document).copied();
    let place = (rank(place.0), place.1);
    story
        .events
        .iter()
        .enumerate()
        .filter(|(_, event)| is_told_here(story, event))
        .filter_map(|(index, event)| {
            let source = event.evidence.first()?;
            let told = (rank(source.document_id), source.byte_range.start);
            (told < place).then_some((told, index + 1))
        })
        .max()
        .map_or(0, |(_, count)| count)
}

fn is_recalled(story: &StorylineView, event: &StorylineEvent) -> bool {
    story
        .moments
        .get(&event.id)
        .is_some_and(|moment| moment.recalled)
}

/// Whether the event counts as done: on the line, and neither planned nor doubtful.
fn happened(event: &StorylineEvent) -> bool {
    event.placed && event.state == EventState::Occurred && event.authority != Authority::Draft
}

/// Everyone and everything that was at a place. What someone wrongly believes does not count.
fn stays(story: &StorylineView, id: Uuid) -> Vec<Stay> {
    let mut stays: Vec<Stay> = Vec::new();
    let mut open: BTreeMap<Uuid, usize> = BTreeMap::new();
    for event in story.events.iter().filter(|event| happened(event)) {
        let changes = story.changes.get(&event.id).into_iter().flatten();
        for change in changes.filter(|change| {
            change.predicate == "place"
                && change.believed_by.is_none()
                && change.effect != Effect::Unsure
        }) {
            let who = change.subject_id;
            if change.effect == Effect::Sets && change.leads_to(id) {
                open.entry(who).or_insert_with(|| {
                    stays.push(Stay {
                        who,
                        since: event.id,
                        at: match &change.value {
                            Value::Text { text } if change.place != Some(id) => Some(text.clone()),
                            _ => None,
                        },
                        next: None,
                    });
                    stays.len() - 1
                });
            } else if let Some(stay) = open.remove(&who) {
                stays[stay].next = Some(Next {
                    value: match change.effect {
                        Effect::Sets => change.value.clone(),
                        _ => Value::Unknown,
                    },
                    since: event.id,
                });
            }
        }
    }
    stays
}

/// What still holds for the page after these events of the line. The latest change comes first.
fn standing<'a>(
    story: &StorylineView,
    events: impl IntoIterator<Item = &'a StorylineEvent>,
    id: Uuid,
) -> Vec<Standing> {
    let mut held: BTreeMap<_, (usize, &ChangeView, Uuid)> = BTreeMap::new();
    let changes = events
        .into_iter()
        .filter(|event| happened(event))
        .flat_map(|event| {
            let changes = story.changes.get(&event.id).into_iter().flatten();
            changes.map(|change| (event.id, change))
        });
    for (rank, (event, change)) in changes.enumerate() {
        let key = (
            change.subject_id,
            &change.predicate,
            &change.argument_key,
            change.believed_by,
        );
        match change.effect {
            Effect::Sets => {
                held.insert(key, (rank, change, event));
            }
            Effect::Ends => {
                held.remove(&key);
            }
            Effect::Unsure => {}
        }
    }
    let mut held: Vec<_> = held
        .into_values()
        .filter(|(_, change, _)| match change.believed_by {
            Some(holder) => holder == id,
            None => change.subject_id == id || change.leads_to(id),
        })
        .collect();
    held.sort_by_key(|(rank, ..)| std::cmp::Reverse(*rank));
    held.into_iter()
        .map(|(_, change, since)| Standing {
            change: change.clone(),
            since,
        })
        .collect()
}

/// The event as the page sees it, or nothing when it does not concern the page.
fn about(story: &StorylineView, event: &StorylineEvent, id: Uuid) -> Option<SheetEvent> {
    let changes: Vec<_> = story
        .changes
        .get(&event.id)
        .into_iter()
        .flatten()
        .filter(|change| {
            change.subject_id == id || change.believed_by == Some(id) || change.leads_to(id)
        })
        .cloned()
        .collect();
    (event.participants.contains(&id) || !changes.is_empty()).then(|| SheetEvent {
        id: event.id,
        revision: event.revision.clone(),
        participants: event.participants.clone(),
        state: event.state,
        placed: event.placed,
        recalled: is_recalled(story, event),
        changes,
    })
}

/// The pages, events and traits a sheet names.
#[derive(Default)]
struct Mentions {
    pages: Vec<Uuid>,
    events: Vec<Uuid>,
    traits: Vec<Uuid>,
}

impl Mentions {
    fn add(&mut self, id: Uuid, standing: &[Standing], events: &[SheetEvent]) {
        self.pages.push(id);
        self.events.extend(standing.iter().map(|row| row.since));
        self.events.extend(events.iter().map(|event| event.id));
        self.pages
            .extend(events.iter().flat_map(|event| &event.participants));
        let held = standing.iter().map(|row| &row.change);
        for change in held.chain(events.iter().flat_map(|event| &event.changes)) {
            self.pages.push(change.subject_id);
            self.pages.extend(change.believed_by);
            if let Value::Entity { entity } = &change.value {
                self.pages.push(entity.entity_id);
            }
        }
    }

    fn resolve(self, story: &StorylineView) -> (BTreeMap<Uuid, String>, BTreeMap<Uuid, Passage>) {
        let told: HashSet<_> = self.events.into_iter().collect();
        let shown: HashSet<_> = self.traits.into_iter().collect();
        let names = self
            .pages
            .into_iter()
            .filter_map(|id| Some((id, story.names.get(&id)?.clone())))
            .collect();
        let traits = story
            .traits
            .iter()
            .filter(|row| shown.contains(&row.id))
            .filter_map(|row| {
                let passage = Passage {
                    title: row.quote.clone()?,
                    source: row.source.clone(),
                };
                Some((row.id, passage))
            });
        let passages = story
            .events
            .iter()
            .filter(|event| told.contains(&event.id))
            .map(|event| {
                let passage = Passage {
                    title: event.title.clone(),
                    source: event.evidence.first().cloned(),
                };
                (event.id, passage)
            })
            .chain(traits)
            .collect();
        (names, passages)
    }
}
