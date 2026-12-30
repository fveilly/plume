//! The author's timeline: every event with its people and what it changes, and the event an
//! author records from a selected passage.

use crate::{Editor, Error, Result, analysis::Locations, naming::PageNames};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    BlockKind, Project, RetiredPages,
    analysis::{FoundDate, TraitKind},
    articles::carried,
    canon::{Authority, Definition, EntityRef, Entry, EventState, StoryTime, Visibility},
    knowledge::{
        ApprovedFacts, EpistemicStatus, Modality, Polarity, Provenance, SourceAnchor, StoryScope,
        Value,
    },
    normalize_catalog_name,
    storyline::{Place, StorylineEvent},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry as Slot},
    sync::Arc,
};
use uuid::Uuid;

/// Enough for a sentence. A longer title would hide the others.
const TITLE_CHARS: usize = 160;

#[derive(Debug, Serialize)]
pub struct StorylineView {
    pub events: Vec<StorylineEvent>,
    /// Names of the pages the events and their changes mention.
    pub names: BTreeMap<Uuid, String>,
    /// What each event brings about.
    pub changes: BTreeMap<Uuid, Vec<ChangeView>>,
    /// What the analysis of the book says about when an event happens.
    pub moments: BTreeMap<Uuid, Moment>,
    /// What stays true of the pages, in the order a reader looks for it, then of the book.
    #[serde(skip)]
    pub traits: Vec<TraitView>,
}

/// What someone or something is, whatever happens.
#[derive(Clone, Debug)]
pub struct TraitView {
    /// The approved revision that says it.
    pub id: Uuid,
    pub subject_id: Uuid,
    pub kind: TraitKind,
    pub text: String,
    /// The words of the book that say it. None when only the author does.
    pub quote: Option<String>,
    /// Where they are, while the text still reads the same.
    pub source: Option<SourceRef>,
    /// The other passages that say it.
    pub also: Vec<(SourceRef, String)>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Moment {
    /// Its scene only looks back on it.
    pub recalled: bool,
    pub date: Option<FoundDate>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChangeView {
    /// The approved revision that says it.
    pub id: Uuid,
    pub subject_id: Uuid,
    pub predicate: String,
    pub argument_key: Option<String>,
    pub value: Value,
    pub believed_by: Option<Uuid>,
    /// The page of a place in words, when only one page has that name.
    #[serde(skip)]
    pub place: Option<Uuid>,
    /// The pages of the places it is a part of.
    #[serde(skip)]
    pub around: Vec<Uuid>,
    #[serde(skip)]
    pub effect: Effect,
}

impl ChangeView {
    /// Whether this change says something about the page as a value: who holds, or where.
    pub(crate) fn leads_to(&self, id: Uuid) -> bool {
        self.place == Some(id)
            || self.around.contains(&id)
            || matches!(&self.value, Value::Entity { entity } if entity.entity_id == id)
    }
}

/// What a change does to the value before it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Sets,
    /// The earlier value stops, and nothing says what follows.
    Ends,
    /// It may not have happened.
    Unsure,
}

/// What Plume suggests for an event about the selected passage.
#[derive(Debug, Serialize)]
pub struct EventDraft {
    pub anchor: SourceAnchor,
    /// Pages the passage names.
    pub participants: Vec<Uuid>,
    /// The events of the line, in story order.
    pub line: Vec<LineEvent>,
    /// The event of the line told last before the passage, if any.
    pub after: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct LineEvent {
    pub id: Uuid,
    pub title: String,
    pub scene_id: Option<Uuid>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewEvent {
    pub title: String,
    pub state: EventState,
    pub participants: Vec<Uuid>,
    pub place: Option<Place>,
}

impl Editor {
    pub fn storyline(&self) -> Result<Arc<StorylineView>> {
        read(&self.project().reopen()?)
    }
}

fn traits(
    project: &Project,
    facts: &ApprovedFacts,
    retired: &RetiredPages,
) -> Result<Vec<TraitView>> {
    let mut traits: Vec<_> = facts
        .all_active()
        .filter(|fact| fact.story_scope == StoryScope::Timeless)
        .filter_map(|fact| {
            let property = facts.property(fact.property_id)?;
            let Value::Text { text } = &fact.value else {
                return None;
            };
            let mut passages = facts.every_passage(fact);
            let passage = passages.next();
            let quoted = || {
                fact.supports
                    .iter()
                    .find_map(|support| match &support.provenance {
                        Provenance::Text { anchor } => Some(anchor.quote.as_str()),
                        _ => None,
                    })
            };
            Some(TraitView {
                id: fact.revision_id,
                subject_id: retired.now(property.subject_id)?,
                kind: TraitKind::from_predicate(&property.predicate)?,
                text: text.clone(),
                quote: passage
                    .as_ref()
                    .map(|(_, quote)| *quote)
                    .or_else(quoted)
                    .map(str::to_owned),
                source: passage.map(|(source, _)| source),
                also: passages
                    .map(|(source, quote)| (source, quote.to_owned()))
                    .collect(),
            })
        })
        .collect();
    let ranks = project.story_ranks(&project.manifest()?);
    traits.sort_by_key(|row| {
        let told = row.source.as_ref().map(|source| {
            let rank = ranks.get(&source.document_id).copied();
            (rank.unwrap_or(usize::MAX), source.byte_range.start)
        });
        (row.kind, told, row.id)
    });
    Ok(traits)
}

/// The timeline with what each event changes, put together once for each state of the story.
pub(crate) fn read(project: &Project) -> Result<Arc<StorylineView>> {
    project.remembered(|| compose(project))
}

fn compose(project: &Project) -> Result<StorylineView> {
    let events = project.storyline()?.events;
    let shown: BTreeSet<_> = events.iter().map(|event| event.id).collect();
    let facts = project.approved_facts()?;
    let entities = project.catalog_entities(None)?;
    let retired = project.retired_pages()?;
    let revisions: BTreeMap<_, _> = entities
        .iter()
        .map(|entity| (entity.id, &entity.revision))
        .collect();
    // A page that joined another one leads there. One that was removed is only a name.
    let value_now = |value: &Value| match value {
        Value::Entity { entity } => match retired.now(entity.entity_id) {
            Some(now) if now != entity.entity_id => revisions.get(&now).map_or_else(
                || value.clone(),
                |revision| Value::Entity {
                    entity: EntityRef {
                        entity_id: now,
                        revision: (*revision).clone(),
                    },
                },
            ),
            Some(_) => value.clone(),
            None => retired
                .get(entity.entity_id)
                .map_or(Value::Unknown, |page| Value::Text {
                    text: page.name.clone(),
                }),
        },
        _ => value.clone(),
    };
    let locations = Locations::open(project, &entities)?;
    let traits = traits(project, &facts, &retired)?;
    let mut changes: BTreeMap<Uuid, Vec<ChangeView>> = BTreeMap::new();
    for fact in facts.all_active() {
        let StoryScope::Since { event_id } = fact.story_scope else {
            continue;
        };
        let Some(property) = facts
            .property(fact.property_id)
            .filter(|_| shown.contains(&event_id))
        else {
            continue;
        };
        if retired.now(property.subject_id).is_none() {
            continue;
        }
        let believed_by = match &fact.epistemic_status {
            EpistemicStatus::Belief {
                holder: Some(holder),
            } => match retired.now(holder.entity_id) {
                Some(now) => Some(now),
                None => continue,
            },
            _ => None,
        };
        let is_other = |id: &Uuid| *id != property.subject_id;
        let (place, mut around) = match &fact.value {
            Value::Text { text } if property.predicate == "place" => {
                (locations.page(text), locations.around(text))
            }
            _ => (None, Vec::new()),
        };
        around.retain(is_other);
        changes.entry(event_id).or_default().push(ChangeView {
            id: fact.revision_id,
            subject_id: property.subject_id,
            predicate: property.predicate.clone(),
            argument_key: property.argument_key.clone(),
            value: value_now(&fact.value),
            place: place.filter(is_other),
            around,
            effect: match (fact.modality, fact.polarity, &fact.value) {
                (Modality::AsStated | Modality::Estimate, Polarity::Positive, value)
                    if !matches!(value, Value::Unknown | Value::NotYetObserved) =>
                {
                    Effect::Sets
                }
                (Modality::AsStated | Modality::Estimate, ..) => Effect::Ends,
                _ => Effect::Unsure,
            },
            believed_by,
        });
    }
    let mut named: BTreeSet<Uuid> = traits.iter().map(|row| row.subject_id).collect();
    let people = events
        .iter()
        .flat_map(|event| event.participants.iter().copied());
    named.extend(people);
    for change in changes.values().flatten() {
        named.insert(change.subject_id);
        named.extend(change.believed_by);
        named.extend(change.place);
        named.extend(&change.around);
        if let Value::Entity { entity } = &change.value {
            named.insert(entity.entity_id);
        }
    }
    let names = entities
        .into_iter()
        .filter(|entity| named.contains(&entity.id))
        .map(|entity| (entity.id, entity.metadata.name))
        .collect();
    let moments = crate::analysis::moments(project, &events)?
        .into_iter()
        .map(|(id, (recalled, date))| (id, Moment { recalled, date }))
        .collect();
    Ok(StorylineView {
        moments,
        traits,
        events,
        names,
        changes,
    })
}

/// The passages one request may ask the words of.
const MAX_PASSAGE_TEXTS: usize = 50;

/// A paragraph, cut around the passage it holds.
#[derive(Debug, Serialize)]
pub struct PassageText {
    pub before: String,
    pub words: String,
    pub after: String,
}

/// The paragraph of each passage, or none when it was rewritten since.
pub(crate) fn passage_texts(
    project: &Project,
    sources: &[SourceRef],
) -> Result<Vec<Option<PassageText>>> {
    if sources.len() > MAX_PASSAGE_TEXTS {
        return Err(Error::KnowledgeSelection);
    }
    let manifest = project.manifest()?;
    let mut chapters = HashMap::new();
    let mut texts = Vec::new();
    for source in sources {
        let Some(now) = carried(&manifest, source) else {
            texts.push(None);
            continue;
        };
        let chapter = match chapters.entry(now.document_id) {
            Slot::Occupied(known) => known.into_mut(),
            Slot::Vacant(new) => new.insert(project.chapter_by_id(now.document_id)?),
        };
        let mut blocks = chapter
            .revision()
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks);
        let words = now.byte_range;
        let text = blocks
            .find(|block| {
                block.byte_range.start <= words.start && words.end <= block.byte_range.end
            })
            .and_then(|block| {
                let slice = |start, end| {
                    let text = ByteRange { start, end }.slice(chapter.source())?;
                    Some(text.to_owned())
                };
                Some(PassageText {
                    before: slice(block.byte_range.start, words.start)?,
                    words: slice(words.start, words.end)?,
                    after: slice(words.end, block.byte_range.end)?,
                })
            });
        texts.push(text);
    }
    Ok(texts)
}

/// The paragraphs of a scene an event can rest on, with the line of events.
#[derive(Debug, Serialize)]
pub struct ScenePassages {
    pub passages: Vec<ScenePassage>,
    /// The events of the line, in story order.
    pub line: Vec<LineEvent>,
}

#[derive(Debug, Serialize)]
pub struct ScenePassage {
    pub anchor: SourceAnchor,
    /// The event of the line told last before the paragraph, if any.
    pub after: Option<Uuid>,
}

pub(crate) fn passages(
    project: &Project,
    document_id: Uuid,
    scene_id: Uuid,
) -> Result<ScenePassages> {
    let chapter = project.chapter_by_id(document_id)?;
    let revision = chapter.revision();
    let scene = revision
        .scenes
        .iter()
        .find(|scene| scene.id == scene_id)
        .ok_or(Error::KnowledgeSelection)?;
    let told = ToldLine::read(project)?;
    let passages = scene
        .blocks
        .iter()
        .filter(|block| !matches!(block.kind, BlockKind::Heading | BlockKind::ThematicBreak))
        .filter_map(|block| {
            let quote = block.byte_range.slice(chapter.source())?;
            let source = revision.source_ref(document_id, block);
            (!quote.trim().is_empty()).then(|| ScenePassage {
                after: told.before(&source),
                anchor: SourceAnchor {
                    source,
                    span_sha256: ContentHash::of(quote.as_bytes()),
                    quote: quote.to_owned(),
                },
            })
        })
        .collect();
    Ok(ScenePassages {
        passages,
        line: told.line,
    })
}

/// Where the book tells something: the volume, the chapter in the project and the position in it.
type Told = (Option<Uuid>, usize, usize);

/// The line of events with where the book tells each of them.
struct ToldLine {
    line: Vec<LineEvent>,
    told: Vec<(Told, Uuid)>,
    places: BTreeMap<Uuid, (Option<Uuid>, usize)>,
}

impl ToldLine {
    fn read(project: &Project) -> Result<Self> {
        let manifest = project.manifest()?;
        let places = manifest
            .chapters
            .iter()
            .enumerate()
            .map(|(index, chapter)| {
                let book = project.book_named(&chapter.file_name).map(|book| book.id);
                (chapter.document_id, (book, index))
            })
            .collect();
        let mut line = Self {
            line: Vec::new(),
            told: Vec::new(),
            places,
        };
        for event in project.storyline()?.events {
            if !event.placed {
                continue;
            }
            if let Some(told) = event
                .evidence
                .first()
                .and_then(|source| line.position(source))
            {
                line.told.push((told, event.id));
            }
            line.line.push(LineEvent {
                id: event.id,
                title: event.title,
                scene_id: event.scene_id,
            });
        }
        Ok(line)
    }

    fn position(&self, source: &SourceRef) -> Option<Told> {
        let (book, chapter) = *self.places.get(&source.document_id)?;
        Some((book, chapter, source.byte_range.start))
    }

    /// The event told last before a passage.
    fn before(&self, source: &SourceRef) -> Option<Uuid> {
        let here = self.position(source)?;
        // Nothing says that a book of a saga goes on from another one.
        let earlier = self
            .told
            .iter()
            .filter(|(told, _)| told.0 == here.0 && *told < here);
        earlier.max().map(|(_, id)| *id)
    }
}

/// Reads the selected passage and the line around it. Writes nothing.
pub(crate) fn draft(project: &Project, anchor: SourceAnchor) -> Result<EventDraft> {
    let words = spaced(&anchor.quote);
    let entities = project.catalog_entities(None)?;
    let names = PageNames::of(&entities);
    let participants = entities
        .iter()
        .filter(|entity| entity.metadata.kind == "character")
        .filter(|entity| names.page(entity.id).is_in(&words))
        .map(|entity| entity.id)
        .collect();
    let told = ToldLine::read(project)?;
    Ok(EventDraft {
        after: told.before(&anchor.source),
        anchor,
        participants,
        line: told.line,
    })
}

/// The title of an event on one line, if it fits the timeline.
pub(crate) fn event_title(text: &str) -> Result<String> {
    let title = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() || title.chars().count() > TITLE_CHARS {
        return Err(Error::InvalidTask(
            "Give the event a title of up to 160 characters.",
        ));
    }
    Ok(title)
}

pub(crate) fn create(project: &Project, source: SourceRef, event: NewEvent) -> Result<Uuid> {
    let title = event_title(&event.title)?;
    let entities = project.catalog_entities(None)?;
    let participants = event
        .participants
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|id| {
            let entity = entities
                .iter()
                .find(|entity| entity.id == id)
                .ok_or(Error::InvalidTask("A chosen page no longer exists."))?;
            Ok(EntityRef {
                entity_id: id,
                revision: entity.revision.clone(),
            })
        })
        .collect::<Result<_>>()?;
    let definition = Definition {
        schema_version: SCHEMA_VERSION,
        entry: Entry::Event {
            title,
            state: event.state,
            participants,
            location: None,
        },
        authority: Authority::Manuscript,
        story_time: StoryTime::Unknown,
        visibility: Visibility::AuthorOnly,
        evidence: vec![source],
        dependencies: Vec::new(),
    };
    Ok(project.record_event(definition, event.place, "author")?.id)
}

/// Whole words only, so that "Ann" is not found in "Annecy".
pub(crate) fn spaced(text: &str) -> String {
    let words: Vec<_> = text
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(normalize_catalog_name)
        .collect();
    format!(" {} ", words.join(" "))
}
