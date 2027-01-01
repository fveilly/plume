//! The author's answers to suggestions. Accepting one creates the pages, the
//! event, its place in the story and its changes, each with the passage that
//! supports it. Every step can be repeated, so an interrupted acceptance is
//! completed by accepting again.

use super::{
    BookScene, Compared, EventFindings, FindingState, NameFindings, NamedPage, PageChoice,
    PageTwin, PlaceDoubt, Readings, SceneFindings, SceneStanding, StoryAnalysis, UnclearName,
    name_key, scenes,
};
use crate::{Editor, Error, Result, storyline::NewEvent};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    Entity, Project, RetiredPages,
    analysis::{
        ANALYSIS_ACTOR, AnalysisReview, ChangeKind, FoundChange, FoundDate, FoundEvent, NameKind,
        PlaceRelation, RecordedEvent, Refusal, SceneAnalysis, ScenePlace, TraitDigest,
    },
    canon::{
        Authority, CanonError, CanonRevision, Definition, Dependency, Endpoint, EntityRef, Entry,
        EventState, Relation, StoryTime, Visibility,
    },
    knowledge::{
        ApprovedFacts, AssertionRevision, Attribution, Branch, Cardinality, Disposition,
        EpistemicStatus, Modality, Persistence, Polarity, Property, Provenance, Records,
        ReviewStatus, SourceAnchor, StoryScope, Support, SupportBasis, SupportRelation,
        SupportState, Value, ValueType, overlaps,
    },
    storyline::{Place, StorylineEvent},
};
use serde::{Deserialize, Serialize};
use std::{
    cell::OnceCell,
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    num::NonZeroU32,
    sync::Arc,
};
use uuid::Uuid;

use super::{
    articles::{self, TextPage},
    likeness::{self, Likeness},
    locations::{self, Locations, Spots},
    names::{self, Alike, NAMES_VERSION, Question, Usage, pair},
    order::{Order, Told, places},
    portraits::PORTRAITS_VERSION,
    traits::AddedTrait,
};

pub(super) const AUTHOR: &str = "author";
pub(super) const GONE: Error =
    Error::InvalidTask("This line has changed since. Open the page again.");
pub(super) const REWRITTEN: Error =
    Error::InvalidTask("The passage of this line has changed. Answer it in To check first.");
const SIMULATED: Error = Error::InvalidTask(
    "These suggestions come from the simulation. Analyze the book with a model first.",
);
const OTHER_VALUE: Error =
    Error::InvalidTask("The Story Bible already follows this with another kind of value.");

/// One answer. `run_id` names the analysis on screen, so that a newer one is never
/// answered by position.
#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum AnalysisAnswer {
    Accept {
        scene_id: Uuid,
        run_id: Uuid,
        events: Vec<usize>,
        /// The page meant by each name that several pages share.
        #[serde(default)]
        pages: BTreeMap<String, Uuid>,
    },
    /// Records what nothing in these scenes leaves open, as found by the analysis. It takes as
    /// many of them as `done` tells, so that the author can save in between.
    AcceptReady {
        scenes: Vec<SceneRun>,
    },
    /// Brings the traits of the pages up to date with what the scenes tell. A long book takes
    /// several calls, so that the author can save in between.
    SettleTraits,
    /// Takes back every trait the analysis recorded. Those of the author stay.
    WithdrawTraits,
    /// The author stands behind events the analysis recorded.
    Confirm {
        events: Vec<Uuid>,
    },
    /// Takes back the events of these scenes unless the author confirmed them. Pages stay. It
    /// takes as many scenes as `done` tells, so that the author can save in between.
    WithdrawFound {
        scenes: Vec<Vec<Uuid>>,
    },
    /// Leaves out an event, or one of its changes.
    Refuse {
        scene_id: Uuid,
        run_id: Uuid,
        event: usize,
        #[serde(default)]
        change: Option<usize>,
    },
    Restore {
        scene_id: Uuid,
        run_id: Uuid,
        event: usize,
        #[serde(default)]
        change: Option<usize>,
    },
    /// Takes an accepted event back, with the changes accepted with it. Pages stay. One that
    /// only the analysis recorded is refused as well.
    Withdraw {
        event_id: Uuid,
        revision: CanonRevision,
    },
    Place {
        scene_id: Uuid,
        place: Option<ScenePlace>,
    },
    CreatePages {
        names: Vec<String>,
    },
    /// Two names for one thing. `other` is a name found in the book or the ID of a page.
    SameAs {
        name: String,
        other: String,
    },
    /// Two names that look alike and belong to different people.
    Distinct {
        name: String,
        others: Vec<String>,
    },
    /// Two pages about one person. The first one joins the other, and can be brought back.
    JoinPages {
        page: Uuid,
        into: Uuid,
    },
    /// Pages with names that look alike and that are about different people.
    DistinctPages {
        page: Uuid,
        others: Vec<Uuid>,
    },
    /// A name taken for another one of the same person, and that belongs to someone else.
    Separate {
        name: String,
    },
    /// What a place is to another one whose name it contains. None forgets the answer.
    LinkPlace {
        name: String,
        other: String,
        relation: Option<PlaceRelation>,
    },
    IgnoreName {
        name: String,
    },
    RestoreName {
        name: String,
    },
}

/// A scene, and the analysis of it that is on screen.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneRun {
    pub scene_id: Uuid,
    pub run_id: Uuid,
}

#[derive(Debug, Serialize)]
pub struct AnalysisAnswered {
    pub analysis: StoryAnalysis,
    /// How many of the scenes to record were taken, from the first one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done: Option<usize>,
    /// Events left out because the recorded dates and order of others exclude them.
    pub conflicts: Vec<String>,
}

pub(super) struct Page {
    pub(super) id: Uuid,
    pub(super) name: String,
    pub(super) kind: String,
    reference: EntityRef,
}

/// How much the book comes back to a page.
struct Presence {
    scenes: usize,
    /// Its events and facts.
    told: usize,
    is_main: bool,
    /// The author wrote on it or corrected it.
    kept: bool,
}

/// The book as analyzed, next to what the author has recorded.
pub(super) struct Book {
    pub(super) project: Project,
    pub(super) scenes: Vec<BookScene>,
    pub(super) analyses: Vec<Option<SceneAnalysis>>,
    pub(super) review: AnalysisReview,
    entities: Arc<Vec<Entity>>,
    pub(super) pages: HashMap<String, Vec<Page>>,
    pub(super) retired: RetiredPages,
    found: HashMap<String, (String, NameKind)>,
    recorded: Vec<RecordedEvent>,
    pub(super) facts: ApprovedFacts,
    /// For each scene and suggested event, the recorded event it stands for.
    matches: Vec<Vec<Option<usize>>>,
    /// Recorded events of each scene that no suggestion stands for.
    others: Vec<Vec<usize>>,
    /// For each scene and suggested event, the confirmed event it may only tell in other words.
    resembles: Vec<Vec<Option<usize>>>,
    /// The words of each scene, once names have to be looked for in all of them.
    texts: OnceCell<Vec<String>>,
    /// What the bible follows about each page, draft or approved.
    properties: Vec<Property>,
    alike: Alike,
    spots: Spots,
    /// The pages with something of the author's own on them.
    described: HashSet<Uuid>,
    /// Those with a text of the author.
    noted: HashSet<Uuid>,
    /// How the model grouped the traits of the pages.
    pub(super) digests: Vec<TraitDigest>,
}

/// The title and the people of an event, as the author gives them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventCorrection {
    pub id: Uuid,
    /// The version the author saw.
    pub revision: CanonRevision,
    pub title: String,
    pub participants: Vec<Uuid>,
}

/// Another value for one change of an event, or none to take it back.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeCorrection {
    /// The approved revision the author saw.
    pub id: Uuid,
    pub value: Option<NewValue>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NewValue {
    Text { text: String },
    Page { id: Uuid },
}

/// An event the author adds from a sheet.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedEvent {
    /// How the added changes name the event until it is recorded.
    pub key: Uuid,
    pub anchor: SourceAnchor,
    pub title: String,
    pub state: EventState,
    pub participants: Vec<Uuid>,
    pub place: AddedPlace,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AddedPlace {
    Unknown,
    Start,
    After { id: Uuid },
}

/// Something the author says holds from an event on.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddedChange {
    /// A recorded event, or the key of one added with it.
    pub event_id: Uuid,
    pub subject: Uuid,
    pub kind: ChangeKind,
    pub value: NewValue,
    pub believed_by: Option<Uuid>,
}

/// Something said of a page, ready to be written as a fact.
pub(super) struct Statement {
    pub(super) subject: Uuid,
    pub(super) predicate: &'static str,
    pub(super) value_type: ValueType,
    pub(super) argument_key: Option<String>,
    pub(super) value: Value,
    pub(super) epistemic_status: EpistemicStatus,
}

/// An event of a scene that is about to be recorded, with what it changes.
struct Planned {
    scene: usize,
    index: usize,
    source: SourceRef,
    participants: Vec<Uuid>,
    changes: Vec<(Statement, Vec<Provenance>)>,
}

/// How many events one request records at most, unless a single scene has more.
const MAX_RECORDED: usize = 100;

/// How many events one request takes back at most, unless a single scene has more.
const MAX_WITHDRAWN: usize = 500;

/// What a change is about. Two changes of one event about the same thing need the author.
type Slot = (String, ChangeKind, Option<String>, Option<String>);

impl Book {
    /// To record something: every page is read from its file and checked.
    pub(super) fn open(project: Project) -> Result<Self> {
        let entities = project.catalog_entities(None)?;
        Self::with(project, Arc::new(entities))
    }

    /// To show something: the pages are those read for the current state of the story.
    pub(super) fn look(project: Project) -> Result<Self> {
        let entities = project.pages()?;
        Self::with(project, entities)
    }

    fn with(project: Project, entities: Arc<Vec<Entity>>) -> Result<Self> {
        let scenes = scenes(&project)?;
        let analyses = readings(&project, &scenes)?;
        let noted: HashSet<_> = entities
            .iter()
            .filter(|entity| entity.body().is_ok_and(|body| !body.trim().is_empty()))
            .map(|entity| entity.id)
            .collect();
        let described = entities
            .iter()
            .filter(|entity| {
                let own = &entity.metadata;
                !own.properties.is_empty()
                    || !own.locale_forms.is_empty()
                    || noted.contains(&entity.id)
            })
            .map(|entity| entity.id)
            .collect();
        let recorded = project.recorded_events()?;
        let Matched {
            matches,
            others,
            resembles,
        } = match_events(&scenes, &analyses, &recorded);
        let mut book = Self {
            digests: project.trait_digests(PORTRAITS_VERSION)?,
            alike: Alike::default(),
            spots: Spots::default(),
            described,
            noted,
            review: project.analysis_review()?,
            properties: project
                .load_knowledge()?
                .map_or_else(Vec::new, |saved| saved.records.properties),
            facts: project.approved_facts()?,
            retired: project.retired_pages()?,
            project,
            scenes,
            analyses,
            entities,
            pages: HashMap::new(),
            found: HashMap::new(),
            recorded,
            matches,
            others,
            resembles,
            texts: OnceCell::new(),
        };
        book.read_names()?;
        Ok(book)
    }

    /// Works out who and what the names of the book mean, given its pages.
    fn read_names(&mut self) -> Result<()> {
        let mut pages: HashMap<String, Vec<Page>> = HashMap::new();
        for entity in self.entities.iter() {
            let keys: HashSet<_> = entity.metadata.all_names().map(name_key).collect();
            for key in keys {
                pages.entry(key).or_default().push(Page {
                    id: entity.id,
                    name: entity.metadata.name.clone(),
                    kind: entity.metadata.kind.clone(),
                    reference: reference(entity),
                });
            }
        }
        let mut found = HashMap::new();
        for name in self.analyses.iter().flatten().flat_map(|item| &item.names) {
            found
                .entry(name_key(&name.name))
                .or_insert_with(|| (name.name.clone(), name.kind));
        }
        let locations = Locations::open(&self.project, &self.entities)?;
        self.spots = Spots::read(&self.analyses, &found, &self.entities, &locations);
        for (key, spot) in self.spots.known.iter().filter(|(_, spot)| spot.named) {
            found
                .entry(key.clone())
                .or_insert_with(|| (spot.name.clone(), NameKind::Location));
        }
        // The author removed these pages, so the analysis does not bring them back.
        let removed = self.retired.removed_names().map(|(_, name)| name_key(name));
        self.review
            .ignored_names
            .extend(removed.filter(|key| !pages.contains_key(key)));
        let writes_both = |name: &str, fuller: &BTreeSet<&str>| {
            let texts = self.texts.get_or_init(|| {
                let scenes = self.scenes.iter();
                scenes
                    .map(|scene| format!(" {} ", words(&scene.text.text)))
                    .collect()
            });
            let name = format!(" {} ", words(name));
            let fuller: Vec<_> = fuller
                .iter()
                .map(|name| format!(" {} ", words(name)))
                .collect();
            texts.iter().any(|text| {
                let times = |name: &String| text.matches(name.as_str()).count();
                fuller.iter().any(|whole| {
                    let known = times(whole);
                    // The fuller name writes the short one too, unless a title differs.
                    let inside = if whole.contains(&name) { known } else { 0 };
                    known > 0 && times(&name) > inside
                })
            })
        };
        self.alike = names::compare(
            &self.analyses,
            &pages,
            &self.review,
            &self.project.name_verdicts(NAMES_VERSION)?,
            writes_both,
        );
        self.found = found;
        self.pages = pages;
        Ok(())
    }

    /// Keeps the current version of a page, in the order of the catalog.
    fn keep_entity(&mut self, entity: Entity) {
        let entities = Arc::make_mut(&mut self.entities);
        entities.retain(|known| known.id != entity.id);
        let rank = |entity: &Entity| (name_key(&entity.metadata.name), entity.id);
        let place = entities.partition_point(|known| rank(known) < rank(&entity));
        entities.insert(place, entity);
    }

    pub(super) fn pages(&self, name: &str) -> &[Page] {
        self.pages.get(&name_key(name)).map_or(&[], Vec::as_slice)
    }

    /// The name a page or the rest of the book already uses.
    pub(super) fn spelling(&self, name: &str) -> String {
        match self.pages(name) {
            [page] => page.name.clone(),
            _ => match self.alike.same.get(&name_key(name)) {
                Some(other) => self.spelling(other),
                None => self
                    .found
                    .get(&name_key(name))
                    .map_or_else(|| name.to_owned(), |(name, _)| name.clone()),
            },
        }
    }

    /// The scene and suggestion an answer names, if the analysis is still the one shown.
    fn scene(&self, scene_id: Uuid, run_id: Uuid) -> Result<(usize, &SceneAnalysis)> {
        let index = self
            .scenes
            .iter()
            .position(|item| item.scene.id == scene_id)
            .ok_or(Error::ChangedScene)?;
        let analysis = self.analyses[index]
            .as_ref()
            .filter(|analysis| analysis.run_id == run_id)
            .ok_or(Error::ChangedScene)?;
        Ok((index, analysis))
    }

    fn quote(&self, scene: usize, event: &FoundEvent) -> String {
        event
            .evidence
            .slice(&self.scenes[scene].text.text)
            .unwrap_or_default()
            .to_owned()
    }

    fn is_refused(&self, scene: usize, event: &FoundEvent, change: Option<&FoundChange>) -> bool {
        let id = self.scenes[scene].scene.id;
        let quote = self.quote(scene, event);
        self.review.refused.iter().any(|refusal| {
            refusal.scene_id == id
                && refusal.change.as_ref() == change
                && (same_text(&refusal.title, &event.title) || refusal.quote == quote)
        })
    }

    /// The author wants no page for this name, so nothing is recorded about it.
    pub(super) fn is_ignored(&self, name: &str) -> bool {
        self.pages(name).is_empty() && self.review.ignored_names.contains(&name_key(name))
    }

    /// Whether the bible follows the same thing with another type of value.
    fn is_followed_otherwise(&self, change: &FoundChange) -> bool {
        let [page] = self.pages(&change.subject) else {
            return false;
        };
        let argument = self.argument(change);
        self.properties.iter().any(|property| {
            property.subject_id == page.id
                && property.predicate == predicate(change.kind)
                && property.argument_key == argument
                && property.value_type != value_type(change.kind)
        })
    }

    /// Whether a name may mean someone the book also calls otherwise.
    pub(super) fn is_doubtful(&self, name: &str) -> bool {
        self.alike.open.contains_key(&name_key(name))
    }

    /// The names an event needs that may mean someone the book also calls otherwise.
    fn doubtful(&self, event: &FoundEvent, changes: &[FindingState]) -> Vec<String> {
        self.people(event, changes)
            .into_iter()
            .filter(|(name, _)| self.alike.open.contains_key(&name_key(name)))
            .map(|(name, _)| self.spelling(name))
            .collect()
    }

    /// Whether the analysis can record an event, or what is left of it, on its own.
    fn is_ready(&self, scene: usize, index: usize, changes: &[FindingState]) -> bool {
        let Some(analysis) = self.analyses[scene]
            .as_ref()
            .filter(|analysis| !analysis.simulated)
        else {
            return false;
        };
        let event = &analysis.events[index];
        let is_clear = || {
            self.people(event, changes).iter().all(|(name, _)| {
                self.pages(name).len() < 2 && !self.alike.open.contains_key(&name_key(name))
            })
        };
        let has_open = || {
            event.changes.iter().zip(changes).any(|(change, state)| {
                *state == FindingState::Open && !self.is_followed_otherwise(change)
            })
        };
        match self.event_state(scene, index, changes) {
            FindingState::Open => is_clear() && self.resembled(scene, index).is_none(),
            // What the author corrected in an event is not completed without them.
            FindingState::Partial => {
                has_open()
                    && is_clear()
                    && !self.matches[scene][index]
                        .is_some_and(|record| self.is_corrected(self.recorded[record].id))
            }
            // A passage the author rewrote after confirming the event is theirs to read again.
            FindingState::Outdated => {
                self.matches[scene][index].is_some_and(|record| !self.recorded[record].confirmed)
                    && is_clear()
            }
            _ => false,
        }
    }

    /// The event the author confirmed that a suggestion may only tell in other words: their
    /// titles are close, or it says something of what the suggestion changes.
    fn resembled(&self, scene: usize, index: usize) -> Option<&RecordedEvent> {
        if self.matches[scene][index].is_some() {
            return None;
        }
        let changes = self.analyses[scene].iter().flat_map(|analysis| {
            let event = analysis.events.get(index);
            event.into_iter().flat_map(|event| &event.changes)
        });
        self.resembles[scene][index]
            .map(|record| &self.recorded[record])
            .or_else(|| {
                let others = self.others[scene]
                    .iter()
                    .map(|record| &self.recorded[*record]);
                let mut confirmed = others.filter(|record| record.confirmed);
                let changes: Vec<_> = changes.collect();
                confirmed.find(|record| {
                    let mut changes = changes.iter();
                    changes.any(|change| self.is_recorded(record, change))
                })
            })
    }

    /// Whether the author gave one of the values of an event.
    fn is_corrected(&self, event_id: Uuid) -> bool {
        self.facts.all_active().any(|fact| {
            fact.story_scope == StoryScope::Since { event_id }
                && fact.attribution == Attribution::Author
        })
    }

    /// The name of the page that stands for a recorded one now.
    fn page_name(&self, id: Uuid) -> Option<String> {
        let id = self.retired.now(id)?;
        let mut pages = self.pages.values().flatten();
        pages
            .find(|page| page.id == id)
            .map(|page| page.name.clone())
    }

    /// A page the author chose.
    pub(super) fn chosen(&self, id: Uuid) -> Result<&Page> {
        let mut pages = self.pages.values().flatten();
        pages
            .find(|page| page.id == id)
            .ok_or(Error::InvalidTask("A chosen page no longer exists."))
    }

    /// The words of a passage of the current text.
    fn sentence(&self, source: &SourceRef) -> Result<String> {
        let chapter = self.project.chapter_by_id(source.document_id)?;
        if chapter.revision().id != source.revision_id {
            return Err(REWRITTEN);
        }
        let text = source.byte_range.slice(chapter.source());
        text.map(str::to_owned).ok_or(REWRITTEN)
    }

    /// Records an event the author wrote. Repeating an interrupted addition finds it done.
    fn add_event(&mut self, added: AddedEvent) -> Result<Uuid> {
        let title = crate::storyline::event_title(&added.title)?;
        let source = added.anchor.source;
        let known = self.recorded.iter().find(|event| {
            event.confirmed && event.title == title && event.source.as_ref() == Some(&source)
        });
        if let Some(known) = known {
            return Ok(known.id);
        }
        let line = || -> Result<Vec<Uuid>> {
            let events = self.project.storyline()?.events.into_iter();
            Ok(events
                .filter(|event| event.placed)
                .map(|event| event.id)
                .collect())
        };
        let place = match added.place {
            AddedPlace::Unknown => None,
            AddedPlace::Start => Some(Place {
                after: None,
                before: line()?.first().copied(),
            }),
            AddedPlace::After { id } => {
                let line = line()?;
                let index = line.iter().position(|event| *event == id).ok_or(GONE)?;
                Some(Place {
                    after: Some(id),
                    before: line.get(index + 1).copied(),
                })
            }
        };
        // The first event of all has no neighbour to be placed by.
        let place = place.filter(|place| place.after.is_some() || place.before.is_some());
        let event = NewEvent {
            title,
            state: added.state,
            participants: added.participants,
            place,
        };
        let id = crate::storyline::create(&self.project, source, event)?;
        self.recorded = self.project.recorded_events()?;
        Ok(id)
    }

    fn statement(&self, added: &AddedChange) -> Result<Statement> {
        let subject = self.chosen(added.subject)?;
        let value = match (&added.value, value_type(added.kind)) {
            (NewValue::Text { text }, ValueType::Text) if !text.trim().is_empty() => Value::Text {
                text: text.split_whitespace().collect::<Vec<_>>().join(" "),
            },
            (NewValue::Page { id }, ValueType::Entity) => Value::Entity {
                entity: self.chosen(*id)?.reference.clone(),
            },
            _ => return Err(Error::InvalidTask("Give this line a value of its kind.")),
        };
        let argument_key = match &value {
            Value::Text { text } => self.argument(&FoundChange {
                subject: subject.name.clone(),
                kind: added.kind,
                value: Some(text.clone()),
                believed_by: None,
            }),
            _ => None,
        };
        let epistemic_status = match added.believed_by {
            Some(id) => EpistemicStatus::Belief {
                holder: Some(self.chosen(id)?.reference.clone()),
            },
            None => EpistemicStatus::Assertion,
        };
        Ok(Statement {
            subject: subject.id,
            predicate: predicate(added.kind),
            value_type: value_type(added.kind),
            argument_key,
            value,
            epistemic_status,
        })
    }

    /// Records what the author says holds from an event on. It takes the place of what the
    /// event already said about the same thing.
    fn add_change(&self, event_id: Uuid, statement: Statement) -> Result<()> {
        let facts = self.project.approved_facts()?;
        let believer = |status: &EpistemicStatus| match status {
            EpistemicStatus::Belief { holder } => holder
                .as_ref()
                .map(|holder| self.retired.now(holder.entity_id)),
            _ => None,
        };
        let known = facts.all_active().find(|fact| {
            fact.story_scope == StoryScope::Since { event_id }
                && believer(&fact.epistemic_status) == believer(&statement.epistemic_status)
                && facts.property(fact.property_id).is_some_and(|property| {
                    self.retired.now(property.subject_id) == Some(statement.subject)
                        && property.predicate == statement.predicate
                        && property.argument_key == statement.argument_key
                })
        });
        if let Some(known) = known {
            let (id, value) = (known.revision_id, statement.value);
            self.project
                .restate_fact(id, statement.argument_key, value, AUTHOR)?;
            return Ok(());
        }
        let event = self.recorded.iter().find(|event| event.id == event_id);
        let source = event.ok_or(GONE)?.source.as_ref().ok_or(REWRITTEN)?;
        let quote = self.sentence(source)?;
        self.record_statements(
            vec![(
                StoryScope::Since { event_id },
                statement,
                vec![passage(source, &quote)],
            )],
            Attribution::Author,
            AUTHOR,
        )
    }

    /// What sets a change apart from another of the same kind.
    fn argument(&self, change: &FoundChange) -> Option<String> {
        let value = change.value.as_deref()?;
        match change.kind {
            ChangeKind::Knowledge => Some(value.to_owned()),
            ChangeKind::Relationship => {
                let words = format!(" {} ", words(value));
                let subject = name_key(&change.subject);
                let pages = self.pages.iter().flat_map(|(key, pages)| {
                    pages.iter().map(move |page| (key, page.name.clone()))
                });
                let found = self
                    .found
                    .iter()
                    .map(|(key, (name, _))| (key, name.clone()));
                pages
                    .chain(found)
                    .filter(|(key, _)| {
                        **key != subject && words.contains(&format!(" {} ", self::words(key)))
                    })
                    .max_by_key(|(key, name)| (key.len(), std::cmp::Reverse(name.clone())))
                    .map(|(_, name)| self.spelling(&name))
            }
            _ => None,
        }
    }

    fn slot(&self, change: &FoundChange) -> Slot {
        (
            name_key(&self.spelling(&change.subject)),
            change.kind,
            self.argument(change),
            change
                .believed_by
                .as_deref()
                .map(|name| name_key(&self.spelling(name))),
        )
    }

    fn change_states(&self, scene: usize, event: usize) -> Vec<FindingState> {
        let Some(item) = self.analyses[scene]
            .as_ref()
            .and_then(|analysis| analysis.events.get(event))
        else {
            return Vec::new();
        };
        // Nothing recorded from a rewritten passage still counts.
        let record = self.matches[scene][event]
            .map(|index| &self.recorded[index])
            .filter(|record| record.source.is_some());
        let mut slots: HashMap<Slot, BTreeSet<Option<String>>> = HashMap::new();
        let mut states: Vec<_> = item
            .changes
            .iter()
            .map(|change| {
                if record.is_some_and(|record| self.is_recorded(record, change)) {
                    FindingState::Recorded
                } else if self.is_refused(scene, item, Some(change))
                    || [Some(&change.subject), change.believed_by.as_ref()]
                        .into_iter()
                        .chain([change
                            .value
                            .as_ref()
                            .filter(|_| change.kind == ChangeKind::Holder)])
                        .flatten()
                        .any(|name| self.is_ignored(name))
                {
                    FindingState::Refused
                } else {
                    slots
                        .entry(self.slot(change))
                        .or_default()
                        .insert(change.value.as_deref().map(name_key));
                    FindingState::Open
                }
            })
            .collect();
        for (state, change) in states.iter_mut().zip(&item.changes) {
            if *state == FindingState::Open
                && slots
                    .get(&self.slot(change))
                    .is_some_and(|values| values.len() > 1)
            {
                *state = FindingState::Clashing;
            }
        }
        states
    }

    /// Whether an approved fact already says what the event changed.
    fn is_recorded(&self, record: &RecordedEvent, change: &FoundChange) -> bool {
        let scope = StoryScope::Since {
            event_id: record.id,
        };
        self.facts
            .all_active()
            .any(|fact| fact.story_scope == scope && self.is_about(fact, change))
    }

    /// Whether a fact follows the same thing as a suggested change, whatever its value.
    fn is_about(&self, fact: &AssertionRevision, change: &FoundChange) -> bool {
        let is_one_of = |name: &str, id: Uuid| {
            let now = self.retired.now(id);
            self.pages(name).iter().any(|page| Some(page.id) == now)
        };
        self.facts
            .property(fact.property_id)
            .is_some_and(|property| {
                property.predicate == predicate(change.kind)
                    && property.argument_key == self.argument(change)
                    && is_one_of(&change.subject, property.subject_id)
            })
            && match (&fact.epistemic_status, &change.believed_by) {
                (
                    EpistemicStatus::Belief {
                        holder: Some(holder),
                    },
                    Some(name),
                ) => is_one_of(name, holder.entity_id),
                (EpistemicStatus::Belief { .. }, _) | (_, Some(_)) => false,
                _ => true,
            }
    }

    /// The suggestions that would record a fact again. Without a reading of the current text,
    /// the next one is expected to say what the fact says.
    fn refusals_of(&self, fact: &AssertionRevision) -> Vec<Refusal> {
        let StoryScope::Since { event_id } = fact.story_scope else {
            return Vec::new();
        };
        let Some(index) = self.recorded.iter().position(|event| event.id == event_id) else {
            return Vec::new();
        };
        let record = &self.recorded[index];
        let mut refusals = Vec::new();
        for (scene, events) in self.matches.iter().enumerate() {
            let Some(event) = events.iter().position(|event| *event == Some(index)) else {
                continue;
            };
            let Some(event) = self.analyses[scene]
                .as_ref()
                .and_then(|analysis| analysis.events.get(event))
            else {
                continue;
            };
            for change in &event.changes {
                if self.is_about(fact, change) && !self.is_refused(scene, event, Some(change)) {
                    refusals.push(Refusal {
                        scene_id: self.scenes[scene].scene.id,
                        title: event.title.clone(),
                        quote: self.quote(scene, event),
                        change: Some(change.clone()),
                    });
                }
            }
            return refusals;
        }
        let is_unread = self
            .scenes
            .iter()
            .zip(&self.analyses)
            .any(|(item, analysis)| record.scene_id == Some(item.scene.id) && analysis.is_none());
        if is_unread && !record.confirmed {
            refusals.extend(self.expected(record, fact));
        }
        refusals
    }

    fn expected(&self, record: &RecordedEvent, fact: &AssertionRevision) -> Option<Refusal> {
        let name = |id: Uuid| self.page_name(id);
        let property = self.facts.property(fact.property_id)?;
        let kind = change_kind(&property.predicate)?;
        Some(Refusal {
            scene_id: record.scene_id?,
            title: record.title.clone(),
            quote: String::new(),
            change: Some(FoundChange {
                subject: name(property.subject_id)?,
                kind,
                value: match &fact.value {
                    Value::Text { text } => Some(text.clone()),
                    Value::Entity { entity } => Some(name(entity.entity_id)?),
                    _ => None,
                },
                believed_by: match &fact.epistemic_status {
                    EpistemicStatus::Belief { holder } => Some(name(holder.as_ref()?.entity_id)?),
                    _ => None,
                },
            }),
        })
    }

    fn event_state(&self, scene: usize, event: usize, changes: &[FindingState]) -> FindingState {
        let Some(item) = self.analyses[scene]
            .as_ref()
            .and_then(|analysis| analysis.events.get(event))
        else {
            return FindingState::Open;
        };
        match self.matches[scene][event].map(|index| &self.recorded[index]) {
            Some(record) if record.source.is_none() => FindingState::Outdated,
            Some(_)
                if changes
                    .iter()
                    .any(|state| matches!(state, FindingState::Open | FindingState::Clashing)) =>
            {
                FindingState::Partial
            }
            Some(_) => FindingState::Recorded,
            None if self.is_refused(scene, item, None) => FindingState::Refused,
            None => FindingState::Open,
        }
    }

    /// The names that must have one page before the event can be recorded.
    fn people<'a>(
        &self,
        event: &'a FoundEvent,
        changes: &[FindingState],
    ) -> Vec<(&'a str, NameKind)> {
        let mut names: Vec<(&str, NameKind)> = event
            .who
            .iter()
            .map(|name| (name.as_str(), NameKind::Character))
            .collect();
        for (change, state) in event.changes.iter().zip(changes) {
            if *state == FindingState::Refused || *state == FindingState::Recorded {
                continue;
            }
            names.push((
                &change.subject,
                match change.kind {
                    ChangeKind::Holder | ChangeKind::Place | ChangeKind::Condition => {
                        NameKind::Object
                    }
                    _ => NameKind::Character,
                },
            ));
            if change.kind == ChangeKind::Holder {
                names.extend(
                    change
                        .value
                        .as_deref()
                        .map(|name| (name, NameKind::Character)),
                );
            }
            names.extend(
                change
                    .believed_by
                    .as_deref()
                    .map(|name| (name, NameKind::Character)),
            );
        }
        let mut seen = HashSet::new();
        names.retain(|(name, _)| !self.is_ignored(name) && seen.insert(name_key(name)));
        names
    }

    fn placements(&self) -> Vec<Option<super::order::Placement>> {
        let scenes: Vec<_> = self
            .scenes
            .iter()
            .zip(&self.analyses)
            .map(|(item, analysis)| (item.scene.id, analysis.as_ref()))
            .collect();
        places(&scenes, &self.books(), &self.review.places)
    }

    /// The book of each scene, by its place in the reading order.
    fn books(&self) -> Vec<usize> {
        let books = self.project.books();
        self.scenes
            .iter()
            .map(|item| {
                let own = self.project.book_named(&item.file_name);
                own.and_then(|own| books.iter().position(|book| book.id == own.id))
                    .unwrap_or(0)
            })
            .collect()
    }

    fn order(&self) -> Order {
        let events: Vec<Vec<Told>> = self
            .analyses
            .iter()
            .zip(&self.others)
            .map(|(analysis, others)| {
                analysis
                    .iter()
                    .flat_map(|analysis| &analysis.events)
                    .map(|event| Told {
                        after: event.after.clone(),
                        recalled: event.recalled,
                        date: event.date.filter(|_| event.state != EventState::Planned),
                    })
                    .chain(others.iter().map(|_| Told::default()))
                    .collect()
            })
            .collect();
        Order::new(&self.placements(), &self.books(), &events)
    }

    fn view(&self) -> Result<StoryAnalysis> {
        let placements = self.placements();
        let mut names: Vec<NameFindings> = Vec::new();
        let mut known: HashMap<String, usize> = HashMap::new();
        let mut found = Vec::new();
        for (index, (item, analysis)) in self.scenes.iter().zip(&self.analyses).enumerate() {
            let mut findings = SceneFindings {
                scene_id: item.scene.id,
                document_id: item.document_id,
                file_name: item.file_name.clone(),
                number: item.number,
                title: item.title.clone(),
                scene_sha256: item.scene.sha256.clone(),
                analyzed: analysis.is_some(),
                lacks_traits: analysis.is_some() && self.lacks_traits(index),
                simulated: analysis.as_ref().is_some_and(|found| found.simulated),
                run_id: analysis.as_ref().map(|found| found.run_id),
                time: None,
                place: None,
                events: Vec::new(),
                others: Vec::new(),
            };
            if let Some(analysis) = analysis {
                let mut counted = HashSet::new();
                for name in &analysis.names {
                    let source = name.evidence.and_then(|range| item.source(range));
                    // Several names of one person make one entry.
                    let spelling = self.spelling(&name.name);
                    let key = name_key(&spelling);
                    let place = *known.entry(key.clone()).or_insert_with(|| {
                        names.push(NameFindings {
                            name: spelling,
                            kind: name.kind,
                            pages: self.pages(&name.name).iter().map(|page| page.id).collect(),
                            ignored: self.review.ignored_names.contains(&key),
                            alike: self.alike.open.get(&key).cloned().unwrap_or_default(),
                            also: Vec::new(),
                            returns: self.spots.returns.contains(&key),
                            same_place: self.spots.same.get(&key).cloned(),
                            scenes: 0,
                            source: None,
                        });
                        names.len() - 1
                    });
                    if name_key(&name.name) != key && !names[place].also.contains(&name.name) {
                        names[place].also.push(name.name.clone());
                    }
                    if counted.insert(place) {
                        names[place].scenes += 1;
                    }
                    if names[place].source.is_none() {
                        names[place].source = source;
                    }
                }
                findings.time = analysis.time.clone().and_then(|time| {
                    let evidence = time.evidence;
                    item.passage(time, evidence)
                });
                findings.events = analysis
                    .events
                    .iter()
                    .enumerate()
                    .filter_map(|(event, found)| {
                        let changes = self.change_states(index, event);
                        let state = self.event_state(index, event, &changes);
                        let settled =
                            matches!(state, FindingState::Recorded | FindingState::Refused);
                        let unclear = self
                            .people(found, &changes)
                            .into_iter()
                            .filter(|_| !settled)
                            .filter_map(|(name, _)| {
                                let pages = self.pages(name);
                                (pages.len() > 1).then(|| UnclearName {
                                    name: name.to_owned(),
                                    pages: pages
                                        .iter()
                                        .map(|page| PageChoice {
                                            id: page.id,
                                            name: page.name.clone(),
                                            kind: page.kind.clone(),
                                        })
                                        .collect(),
                                })
                            })
                            .collect();
                        let record =
                            self.matches[index][event].map(|record| &self.recorded[record]);
                        let doubtful = if settled {
                            Vec::new()
                        } else {
                            self.doubtful(found, &changes)
                        };
                        let resembles = if settled {
                            None
                        } else {
                            self.resembled(index, event)
                        };
                        item.passage(
                            EventFindings {
                                resembles: resembles.map(|record| record.title.clone()),
                                event: found.clone(),
                                state,
                                ready: self.is_ready(index, event, &changes),
                                change_states: changes,
                                event_id: record.map(|record| record.id),
                                revision: record.map(|record| record.revision.clone()),
                                unclear,
                                doubtful,
                                confirmed: record.is_some_and(|record| record.confirmed),
                            },
                            found.evidence,
                        )
                    })
                    .collect();
                findings.others = self.others[index]
                    .iter()
                    .map(|record| self.recorded[*record].clone().into())
                    .collect();
                findings.place = placements[index].and_then(|place| {
                    Some(SceneStanding {
                        relation: place.relation?,
                        assumed: place.assumed,
                        resumes: place.resumes.map(|scene| self.scenes[scene].scene.id),
                        // The links of accepted events already say where the scene stands.
                        settled: self.matches[index].iter().any(Option::is_some),
                    })
                });
            }
            found.push(findings);
        }
        // Where people go is a name of the book too, when the scenes come back to it.
        for (key, spot) in self.spots.known.iter().filter(|(_, spot)| spot.named) {
            if known.contains_key(&name_key(&self.spelling(&spot.name))) {
                continue;
            }
            names.push(NameFindings {
                name: spot.name.clone(),
                kind: NameKind::Location,
                pages: self.pages(&spot.name).iter().map(|page| page.id).collect(),
                ignored: self.review.ignored_names.contains(key),
                alike: Vec::new(),
                also: Vec::new(),
                returns: self.spots.returns.contains(key),
                same_place: self.spots.same.get(key).cloned(),
                scenes: spot.scenes.len(),
                source: self.told(spot.told),
            });
        }
        Ok(StoryAnalysis {
            traits_pending: found.iter().filter(|scene| scene.lacks_traits).count(),
            traits_ready: self.trait_changes()?.count(),
            places: self
                .spots
                .doubts
                .iter()
                .map(|doubt| PlaceDoubt {
                    name: doubt.name.clone(),
                    other: doubt.other.clone(),
                    source: self.told(doubt.told),
                })
                .collect(),
            pending: found.iter().filter(|scene| !scene.analyzed).count(),
            uncompared: self.question_count(),
            ungrouped: self.crowded().len(),
            scenes: found,
            names,
            twins: self.twins(),
            minor: self.minor_pages()?,
        })
    }

    fn twins(&self) -> Vec<PageTwin> {
        let named = |id: Uuid, same| {
            let pages = self.pages.values().flatten();
            let page = pages.into_iter().find(|page| page.id == id)?;
            let (source, text) = self.first_passage(page).unzip();
            Some(NamedPage {
                id,
                name: page.name.clone(),
                same,
                source,
                text: text.unwrap_or_default(),
            })
        };
        let twins = self.alike.twins.iter().filter_map(|twin| {
            let others = twin.others.iter();
            Some(PageTwin {
                page: named(twin.page, None)?,
                others: others.filter_map(|(id, same)| named(*id, *same)).collect(),
            })
        });
        twins.collect()
    }

    /// Where the book first names someone, as the analysis found it or else in the text, or a
    /// passage of what the bible says of them.
    fn first_passage(&self, page: &Page) -> Option<(SourceRef, String)> {
        let is_page = |name: &str| self.pages(name).iter().any(|item| item.id == page.id);
        let mut scenes = self.scenes.iter().zip(&self.analyses);
        let named = scenes.find_map(|(scene, analysis)| {
            let mut names = analysis.as_ref()?.names.iter();
            let range = names.find(|name| is_page(&name.name))?.evidence?;
            Some((scene.source(range)?, scene.text.around(range)))
        });
        let written = || {
            let mut scenes = self.scenes.iter();
            scenes.find_map(|scene| {
                let range = scene.text.first(&page.name)?;
                Some((scene.source(range)?, scene.text.around(range)))
            })
        };
        named.or_else(written).or_else(|| {
            let mut facts = self.facts.all_active().filter(|fact| {
                self.facts
                    .property(fact.property_id)
                    .is_some_and(|property| self.retired.now(property.subject_id) == Some(page.id))
            });
            facts.find_map(|fact| {
                let (source, text) = self.facts.passage(fact)?;
                Some((source, text.to_owned()))
            })
        })
    }

    /// Pages made by the analysis for what the book hardly comes back to. One the author has
    /// written on, or has had a text written for, is never among them.
    fn minor_pages(&self) -> Result<Vec<Uuid>> {
        let store = self.project.analysis_store();
        let mut minor = Vec::new();
        for (id, presence) in self.presences() {
            if !presence.is_main && !presence.kept && store.article(id)?.is_none() {
                minor.push(id);
            }
        }
        Ok(minor)
    }

    /// The main pages that nobody has written a text for, the most present first. One that may
    /// be about the same person as another page waits for the author's answer.
    pub(super) fn unwritten(&self) -> Result<Vec<TextPage>> {
        let waiting: HashSet<_> = self.alike.twins.iter().map(|twin| twin.page).collect();
        let store = self.project.analysis_store();
        let mut found = Vec::new();
        for (page, presence) in self.presences() {
            if !presence.is_main
                || waiting.contains(&page)
                || self.noted.contains(&page)
                || self.review.texts.iter().any(|text| text.page == page)
                || articles::has_text(&store, page)?
            {
                continue;
            }
            let metadata = self.project.catalog_entity(page, None)?.metadata;
            let is_named = self.scenes.iter().any(|scene| {
                metadata
                    .all_names()
                    .any(|name| scene.text.first(name).is_some())
            });
            if is_named {
                let rank = Reverse((presence.scenes, presence.told));
                found.push((rank, metadata.name, page));
            }
        }
        found.sort();
        let pages = found.into_iter();
        Ok(pages
            .map(|(_, name, page)| TextPage { page, name })
            .collect())
    }

    /// How much the book comes back to each page. Nothing before the book is analyzed.
    fn presences(&self) -> BTreeMap<Uuid, Presence> {
        const MANY_SCENES: usize = 3;
        const MANY_FACTS: usize = 4;
        if !self.analyses.iter().flatten().any(|found| !found.simulated) {
            return BTreeMap::new();
        }
        let mut scenes: HashMap<Uuid, BTreeSet<usize>> = HashMap::new();
        let mut told: HashMap<Uuid, usize> = HashMap::new();
        for (index, (scene, analysis)) in self.scenes.iter().zip(&self.analyses).enumerate() {
            match analysis {
                Some(analysis) => {
                    let names = analysis.names.iter().map(|name| &name.name);
                    for page in names.flat_map(|name| self.pages(name)) {
                        scenes.entry(page.id).or_default().insert(index);
                    }
                    let people = analysis.events.iter().flat_map(|event| &event.who);
                    for page in people.flat_map(|name| self.pages(name)) {
                        *told.entry(page.id).or_default() += 1;
                    }
                }
                // Until a changed scene is read, its words tell who is there.
                None => {
                    for page in self.pages.values().flatten() {
                        if scene.text.first(&page.name).is_some() {
                            scenes.entry(page.id).or_default().insert(index);
                        }
                    }
                }
            }
        }
        let mut kept: HashSet<_> = self.described.clone();
        kept.extend(self.review.texts.iter().map(|text| text.page));
        for fact in self.facts.all_active() {
            let subject = self
                .facts
                .property(fact.property_id)
                .map(|it| it.subject_id);
            let value = match &fact.value {
                Value::Entity { entity } => Some(entity.entity_id),
                _ => None,
            };
            for id in subject.into_iter().chain(value) {
                let Some(id) = self.retired.now(id) else {
                    continue;
                };
                *told.entry(id).or_default() += 1;
                if fact.attribution == Attribution::Author {
                    kept.insert(id);
                }
            }
        }
        let pages = self.pages.values().flatten().map(|page| page.id);
        pages
            .map(|id| {
                let scenes = scenes.get(&id).map_or(0, BTreeSet::len);
                let told = told.get(&id).copied().unwrap_or(0);
                let presence = Presence {
                    scenes,
                    told,
                    is_main: scenes >= MANY_SCENES || scenes == 2 && told > 0 || told >= MANY_FACTS,
                    kept: kept.contains(&id),
                };
                (id, presence)
            })
            .collect()
    }

    fn told(&self, told: Option<(usize, ByteRange)>) -> Option<SourceRef> {
        let (scene, range) = told?;
        self.scenes[scene].source(range)
    }

    fn kind(&self, name: &str, otherwise: NameKind) -> NameKind {
        self.found
            .get(&name_key(name))
            .map_or(otherwise, |(_, kind)| *kind)
    }

    /// The one page of a name, created when the bible has none.
    fn page(&mut self, name: &str, otherwise: NameKind) -> Result<EntityRef> {
        match self.pages(name) {
            [page] => return Ok(page.reference.clone()),
            [] => {}
            _ => {
                return Err(Error::InvalidTask(
                    "Several pages share this name. Choose the one the scene means.",
                ));
            }
        }
        let kind = page_kind(self.kind(name, otherwise));
        let title = capitalized(&self.spelling(name));
        // The page keeps no passage of its own: the records that name it have theirs.
        let candidate = self
            .project
            .propose_wiki_page(title.clone(), kind.to_owned(), "", None)?;
        let entity = self
            .project
            .approve_entity_candidate(candidate.id, &candidate.revision)?;
        let reference = reference(&entity);
        self.pages.entry(name_key(name)).or_default().push(Page {
            id: entity.id,
            name: title,
            kind: kind.to_owned(),
            reference: reference.clone(),
        });
        self.keep_entity(entity);
        Ok(reference)
    }

    /// Keeps only the page the author chose for each shared name.
    fn choose(&mut self, chosen: &BTreeMap<String, Uuid>) -> Result<()> {
        for (name, id) in chosen {
            let pages = self
                .pages
                .get_mut(&name_key(name))
                .filter(|pages| pages.iter().any(|page| page.id == *id))
                .ok_or(Error::InvalidTask(
                    "This page no longer has that name. Choose again.",
                ))?;
            pages.retain(|page| page.id == *id);
        }
        Ok(())
    }

    /// Records events of a scene for `actor`. The analysis leaves out the changes that need the
    /// author, while an author is told about them.
    fn accept(&mut self, scene: usize, events: &[usize], actor: &str) -> Result<Vec<String>> {
        let planned = self.plan(scene, events, actor)?;
        self.record_planned(planned, actor)
    }

    /// Records what the first of these scenes leave no doubt about. Says how many were taken,
    /// and the events left out.
    fn accept_ready(&mut self, runs: &[SceneRun]) -> Result<(usize, Vec<String>)> {
        let mut scenes = Vec::new();
        let mut count = 0;
        for run in runs {
            let (scene, analysis) = self.scene(run.scene_id, run.run_id)?;
            if analysis.simulated {
                return Err(SIMULATED);
            }
            count += analysis.events.len();
            if !scenes.is_empty() && count > MAX_RECORDED {
                break;
            }
            scenes.push(scene);
        }
        // A new reading replaces what an earlier one recorded and nobody confirmed.
        let replaced: Vec<_> = scenes
            .iter()
            .flat_map(|scene| &self.others[*scene])
            .map(|record| self.recorded[*record].id)
            .collect();
        if withdraw_found(&self.project, &replaced)? {
            *self = Self::open(self.project.reopen()?)?;
        }
        let mut planned = Vec::new();
        for scene in &scenes {
            let analysis = self.analyses[*scene].as_ref();
            let count = analysis.map_or(0, |analysis| analysis.events.len());
            self.join(*scene)?;
            let pages = self.entities.len();
            let events: Vec<_> = (0..count).collect();
            planned.extend(self.plan(*scene, &events, ANALYSIS_ACTOR)?);
            // Whom a name may mean depends on who has a page.
            if self.entities.len() > pages {
                self.read_names()?;
            }
        }
        let conflicts = self.record_planned(planned, ANALYSIS_ACTOR)?;
        Ok((scenes.len(), conflicts))
    }

    /// Checks events of a scene and creates the pages they need, before anything is recorded.
    fn plan(&mut self, scene: usize, events: &[usize], actor: &str) -> Result<Vec<Planned>> {
        let analysis = self.analyses[scene].clone().ok_or(Error::ChangedScene)?;
        if analysis.simulated {
            return Err(SIMULATED);
        }
        // Everything is checked before anything is written.
        let mut wanted = Vec::new();
        for index in events.iter().copied().collect::<BTreeSet<_>>() {
            let event = analysis.events.get(index).ok_or(Error::ChangedScene)?;
            let mut changes = self.change_states(scene, index);
            if actor == ANALYSIS_ACTOR {
                if !self.is_ready(scene, index, &changes) {
                    continue;
                }
                for (change, state) in event.changes.iter().zip(&mut changes) {
                    if *state == FindingState::Open && self.is_followed_otherwise(change) {
                        *state = FindingState::Clashing;
                    }
                }
            } else if changes.contains(&FindingState::Clashing) {
                return Err(Error::InvalidTask(
                    "Two changes of this event contradict each other. Remove one first.",
                ));
            }
            for (name, _) in self.people(event, &changes) {
                if self.pages(name).len() > 1 {
                    return Err(Error::InvalidTask(
                        "Several pages share this name. Choose the one the scene means.",
                    ));
                }
            }
            for (change, state) in event.changes.iter().zip(&changes) {
                if *state == FindingState::Open && self.is_followed_otherwise(change) {
                    return Err(OTHER_VALUE);
                }
            }
            if self.event_state(scene, index, &changes) != FindingState::Recorded {
                wanted.push((index, event, changes));
            }
        }
        let mut planned = Vec::new();
        for (index, event, changes) in wanted {
            for (name, kind) in self.people(event, &changes) {
                self.page(name, kind)?;
            }
            let source = self.scenes[scene]
                .source(event.evidence)
                .ok_or(Error::ChangedScene)?;
            // A rewritten passage gets a new record. The old one keeps its own history.
            if let Some(record) = self.matches[scene][index]
                && self.recorded[record].source.is_none()
            {
                let id = self.recorded[record].id;
                // Taking back one event can give its neighbours new links.
                let revision = self.project.canon_record(id, None)?.revision;
                withdraw(&self.project, id, &revision, actor)?;
                self.matches[scene][index] = None;
            }
            let mut participants = Vec::new();
            for name in &event.who {
                if let [page] = self.pages(name)
                    && !participants.contains(&page.id)
                {
                    participants.push(page.id);
                }
            }
            let quote = self.quote(scene, event);
            let changes = event
                .changes
                .iter()
                .zip(&changes)
                .filter(|(_, state)| **state == FindingState::Open)
                .map(|(change, _)| Ok((self.statement_of(change)?, vec![passage(&source, &quote)])))
                .collect::<Result<_>>()?;
            planned.push(Planned {
                scene,
                index,
                source,
                participants,
                changes,
            });
        }
        Ok(planned)
    }

    /// Records events in their order, then what they change. An interruption leaves events
    /// without their changes, which the next acceptance completes.
    fn record_planned(&mut self, planned: Vec<Planned>, actor: &str) -> Result<Vec<String>> {
        let order = self.order();
        let is_known = |event: &Planned| self.matches[event.scene][event.index].is_some();
        let mut writer = if planned.iter().all(is_known) {
            None
        } else {
            Some(self.project.canon_writer()?)
        };
        let mut conflicts = Vec::new();
        let mut statements = Vec::new();
        for event in planned {
            let (scene, index) = (event.scene, event.index);
            let id = match (self.matches[scene][index], &mut writer) {
                (Some(record), _) => self.recorded[record].id,
                (None, Some(writer)) => {
                    let definition = self.definition(&event, &order)?;
                    let record = match writer.record(&definition, actor) {
                        Ok(record) => record,
                        Err(narrative_project::Error::Canon(CanonError::Conflict)) => {
                            let Entry::Event { title, .. } = definition.entry else {
                                unreachable!("the analysis records events");
                            };
                            conflicts.push(title);
                            continue;
                        }
                        Err(error) => return Err(error.into()),
                    };
                    let Entry::Event { title, state, .. } = definition.entry else {
                        unreachable!("the analysis records events");
                    };
                    self.matches[scene][index] = Some(self.recorded.len());
                    self.recorded.push(RecordedEvent {
                        id: record.id,
                        revision: record.revision,
                        title,
                        state,
                        scene_id: Some(self.scenes[scene].scene.id),
                        source: Some(event.source),
                        confirmed: actor != ANALYSIS_ACTOR,
                    });
                    record.id
                }
                (None, None) => unreachable!("a new event has a writer"),
            };
            let scope = StoryScope::Since { event_id: id };
            let changes = event.changes.into_iter();
            statements.extend(changes.map(|(said, passages)| (scope, said, passages)));
        }
        drop(writer);
        self.record_statements(statements, Attribution::Narrator, actor)?;
        Ok(conflicts)
    }

    /// An event as the bible keeps it, in its place among those recorded so far.
    fn definition(&self, planned: &Planned, order: &Order) -> Result<Definition> {
        let (scene, index, source) = (planned.scene, planned.index, &planned.source);
        let event = self.analyses[scene]
            .as_ref()
            .and_then(|analysis| analysis.events.get(index))
            .ok_or(Error::ChangedScene)?;
        // A page may have got another name since the event was planned.
        let participants = planned
            .participants
            .iter()
            .filter_map(|id| self.entities.iter().find(|entity| entity.id == *id))
            .map(reference)
            .collect();
        // Only what happened can hold the order of something else.
        let placed = |scene: usize, event: usize| -> Option<usize> {
            let suggested = self.matches[scene].len();
            let record = if event < suggested {
                self.matches[scene][event]?
            } else {
                *self.others[scene].get(event - suggested)?
            };
            let known = &self.recorded[record];
            (known.state == EventState::Occurred && known.source.is_some()).then_some(record)
        };
        let (earlier, later) = if event.state == EventState::Planned {
            Default::default()
        } else {
            order.neighbours(scene, index, placed)
        };
        let link = |relation| {
            move |record: usize| Dependency {
                relation,
                target: Endpoint::Record {
                    record_id: self.recorded[record].id,
                    revision: self.recorded[record].revision.clone(),
                },
                evidence: source.clone(),
                gap: None,
            }
        };
        Ok(Definition {
            schema_version: SCHEMA_VERSION,
            entry: Entry::Event {
                title: event.title.clone(),
                state: event.state,
                participants,
                location: None,
            },
            authority: Authority::Manuscript,
            story_time: StoryTime::Unknown,
            visibility: Visibility::AuthorOnly,
            evidence: vec![source.clone()],
            dependencies: earlier
                .into_iter()
                .map(link(Relation::Follows))
                .chain(later.into_iter().map(link(Relation::Precedes)))
                .collect(),
        })
    }

    /// What a change of an event says of a page.
    fn statement_of(&self, change: &FoundChange) -> Result<Statement> {
        let one = |name: &str| match self.pages(name) {
            [page] => Ok(page.reference.clone()),
            _ => Err(Error::ChangedScene),
        };
        Ok(Statement {
            subject: one(&change.subject)?.entity_id,
            predicate: predicate(change.kind),
            value_type: value_type(change.kind),
            argument_key: self.argument(change),
            value: match &change.value {
                None => Value::Unknown,
                Some(name) if change.kind == ChangeKind::Holder => {
                    Value::Entity { entity: one(name)? }
                }
                Some(text) => Value::Text {
                    text: self.spelling(text),
                },
            },
            epistemic_status: match &change.believed_by {
                Some(name) => EpistemicStatus::Belief {
                    holder: Some(one(name)?),
                },
                None => EpistemicStatus::Assertion,
            },
        })
    }

    /// Approves what is said of the pages, each from when it holds and with everything that
    /// supports it.
    pub(super) fn record_statements(
        &self,
        statements: Vec<(StoryScope, Statement, Vec<Provenance>)>,
        attribution: Attribution,
        actor: &str,
    ) -> Result<()> {
        if statements.is_empty() {
            return Ok(());
        }
        let snapshot = self.project.load_knowledge()?;
        let expected = snapshot.as_ref().map(|saved| saved.sha256.clone());
        let mut records = snapshot.map_or_else(
            || Records {
                schema_version: Default::default(),
                project_id: self.project.config().project_id,
                properties: Vec::new(),
                assertions: Vec::new(),
                usages: Vec::new(),
            },
            |saved| saved.records,
        );
        let reviewed: HashSet<Uuid> = self
            .project
            .knowledge_reviews()?
            .into_iter()
            .filter_map(|receipt| match receipt.binding.target {
                narrative_project::knowledge::ReviewTarget::Assertion { assertion } => {
                    Some(assertion.revision.id)
                }
                narrative_project::knowledge::ReviewTarget::LiteraryUsage { .. } => None,
            })
            .collect();
        let mut approve = Vec::new();
        for (story_scope, statement, passages) in statements {
            let Statement {
                subject,
                predicate,
                value_type,
                argument_key,
                value,
                epistemic_status,
            } = statement;
            let slot = |property: &&Property| {
                property.subject_id == subject
                    && property.predicate == predicate
                    && property.argument_key == argument_key
            };
            let property_id = match records.properties.iter().find(slot) {
                Some(property) if property.value_type != value_type => {
                    return Err(OTHER_VALUE);
                }
                Some(property) => property.id,
                None => {
                    let id = Uuid::new_v4();
                    records.properties.push(Property {
                        id,
                        subject_id: subject,
                        predicate: predicate.to_owned(),
                        argument_key,
                        value_type,
                        cardinality: Cardinality::Single,
                        persistence: Persistence::UntilTransition,
                    });
                    id
                }
            };
            // An interrupted acceptance may have left the same draft.
            let draft = records.assertions.iter().find(|record| {
                record.property_id == property_id
                    && record.story_scope == story_scope
                    && record.value == value
                    && record.epistemic_status == epistemic_status
                    && !reviewed.contains(&record.revision_id)
            });
            if let Some(draft) = draft {
                approve.push(draft.revision_id);
                continue;
            }
            let revision_id = Uuid::new_v4();
            approve.push(revision_id);
            records.assertions.push(AssertionRevision {
                id: Uuid::new_v4(),
                revision_id,
                revision_number: NonZeroU32::MIN,
                previous: None,
                property_id,
                value,
                story_scope,
                modality: Modality::AsStated,
                polarity: Polarity::Positive,
                attribution: attribution.clone(),
                epistemic_status,
                authority: Authority::Draft,
                review_status: ReviewStatus::Pending,
                visibility: Visibility::AuthorOnly,
                branch: Branch::Main,
                supports: passages
                    .into_iter()
                    .map(|provenance| Support {
                        id: Uuid::new_v4(),
                        relation: SupportRelation::Establishes,
                        state: SupportState::Active,
                        basis: SupportBasis::Candidate,
                        attribution: attribution.clone(),
                        provenance,
                    })
                    .collect(),
                qualification: None,
            });
        }
        self.project
            .save_knowledge_draft(expected.as_ref(), &records)?;
        let bindings = approve
            .into_iter()
            .map(|revision_id| records.assertion_review_binding(revision_id))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        self.project
            .review_all_knowledge(&bindings, Disposition::Approved, actor)?;
        Ok(())
    }

    /// Gives the page of a person the other names this scene uses for them.
    fn join(&mut self, scene: usize) -> Result<()> {
        let Some(analysis) = &self.analyses[scene] else {
            return Ok(());
        };
        let mut joined = BTreeMap::new();
        for (index, event) in analysis.events.iter().enumerate() {
            for (name, _) in self.people(event, &self.change_states(scene, index)) {
                if let Some(other) = self.alike.same.get(&name_key(name)) {
                    joined.insert(name.to_owned(), other.clone());
                }
            }
        }
        for (name, other) in &joined {
            let id = self.page(other, NameKind::Character)?.entity_id;
            let entity = self.project.add_entity_alias(id, name)?;
            self.keep_entity(entity);
        }
        if joined.is_empty() {
            return Ok(());
        }
        self.read_names()
    }

    /// Takes a name off the page it was joined to. What the analysis recorded under it is
    /// taken back too, so that it can be recorded again for the right person.
    fn separate(&self, name: &str) -> Result<()> {
        let key = name_key(name);
        let other = match self.pages(name) {
            [page] if name_key(&page.name) != key => page.name.clone(),
            [] => self.alike.same.get(&key).cloned().unwrap_or_default(),
            _ => String::new(),
        };
        if other.is_empty() {
            return Err(Error::InvalidTask(
                "This name is not joined to another one.",
            ));
        }
        let mut recorded = Vec::new();
        for (scene, analysis) in self.analyses.iter().enumerate() {
            for (index, event) in analysis.iter().flat_map(|item| &item.events).enumerate() {
                let uses = event
                    .who
                    .iter()
                    .chain(event.changes.iter().flat_map(|change| {
                        [Some(&change.subject), change.value.as_ref()]
                            .into_iter()
                            .flatten()
                            .chain(&change.believed_by)
                    }))
                    .any(|name| name_key(name) == key);
                if uses && let Some(record) = self.matches[scene][index] {
                    recorded.push(self.recorded[record].id);
                }
            }
        }
        self.project.update_analysis_review(|review| {
            review.distinct.insert(pair(&key, &name_key(&other)));
        })?;
        withdraw_found(&self.project, &recorded)?;
        if let [page] = self.pages(name) {
            // A name that came with a page goes back to it.
            let joined = self
                .retired
                .iter()
                .find(|retired| retired.joined == Some(page.id) && name_key(&retired.name) == key);
            match joined {
                Some(retired) => self.project.restore_entity(retired.id)?,
                None => {
                    self.project.remove_entity_alias(page.id, name)?;
                }
            }
        }
        Ok(())
    }

    /// The names to compare, as many as one request takes, with where the book uses them.
    pub(super) fn questions(&self, about: Compared) -> Vec<(Question, [Vec<Usage>; 2])> {
        let questions = match about {
            Compared::People => &self.alike.questions,
            Compared::Places => &self.spots.questions,
        };
        questions
            .iter()
            .take(names::MAX_QUESTIONS)
            .map(|question| {
                let usages = [&question.name, &question.other].map(|name| match about {
                    Compared::People => self.usages(name),
                    Compared::Places => locations::usages(name, &self.scenes, &self.analyses),
                });
                (question.clone(), usages)
            })
            .collect()
    }

    pub(super) fn question_count(&self) -> usize {
        self.alike.questions.len() + self.spots.questions.len()
    }

    fn usages(&self, name: &str) -> Vec<Usage> {
        let spelling = self.spelling(name);
        let is_name = |found: &str| name_key(&self.spelling(found)) == name_key(&spelling);
        let usages = self.scenes.iter().zip(&self.analyses).enumerate();
        let usages = usages.filter_map(|(index, (scene, analysis))| {
            let analysis = analysis.as_ref()?;
            let found = analysis.names.iter().find(|found| is_name(&found.name))?;
            Some(Usage {
                scene: index + 1,
                passage: found
                    .evidence
                    .map(|range| scene.text.around(range))
                    .unwrap_or_default(),
                events: analysis
                    .events
                    .iter()
                    .filter(|event| event.who.iter().any(|name| is_name(name)))
                    .take(2)
                    .map(|event| event.title.clone())
                    .collect(),
            })
        });
        names::chosen(usages.collect())
    }

    fn same_as(&mut self, name: &str, other: &str) -> Result<()> {
        if !self.pages(name).is_empty() {
            return Err(Error::InvalidTask(
                "This name already has a page in the Story Bible.",
            ));
        }
        let id = match other.parse::<Uuid>() {
            Ok(id) => id,
            Err(_) if name_key(name) == name_key(other) => return Ok(()),
            Err(_) => self.page(other, NameKind::Object)?.entity_id,
        };
        self.project.add_entity_alias(id, &self.spelling(name))?;
        Ok(())
    }
}

/// How the suggestions of each scene stand to its recorded events.
#[derive(Default)]
struct Matched {
    matches: Vec<Vec<Option<usize>>>,
    others: Vec<Vec<usize>>,
    resembles: Vec<Vec<Option<usize>>>,
}

/// Pairs suggestions with recorded events of the same scene: first by title, then by
/// passage, then with those the author confirmed by the words of their titles. Each recorded
/// event stands for one suggestion at most.
fn match_events(
    scenes: &[BookScene],
    analyses: &[Option<SceneAnalysis>],
    recorded: &[RecordedEvent],
) -> Matched {
    let found = analyses
        .iter()
        .flatten()
        .flat_map(|analysis| &analysis.events)
        .map(|event| event.title.as_str());
    let known = Likeness::new(found.chain(recorded.iter().map(|record| record.title.as_str())));
    let mut matched = Matched::default();
    for (item, analysis) in scenes.iter().zip(analyses) {
        let mut left: Vec<usize> = recorded
            .iter()
            .enumerate()
            .filter(|(_, record)| record.scene_id == Some(item.scene.id))
            .map(|(index, _)| index)
            .collect();
        let events: &[FoundEvent] = analysis.as_ref().map_or(&[], |item| &item.events);
        let mut paired = vec![None; events.len()];
        let mut pair = |is_same: &dyn Fn(&FoundEvent, &RecordedEvent) -> bool| {
            for (event, slot) in events.iter().zip(&mut paired) {
                if slot.is_none()
                    && let Some(place) = left
                        .iter()
                        .position(|record| is_same(event, &recorded[*record]))
                {
                    *slot = Some(left.remove(place));
                }
            }
        };
        let touches = |event: &FoundEvent, record: &RecordedEvent| {
            item.source(event.evidence)
                .zip(record.source.as_ref())
                .is_some_and(|(source, known)| overlaps(&source, known))
        };
        let titled =
            |event: &FoundEvent, record: &RecordedEvent| same_text(&event.title, &record.title);
        pair(&|event, record| titled(event, record) && touches(event, record));
        pair(&titled);
        // What the author wrote or confirmed on a passage does not hide what it also tells.
        pair(&|event, record| !record.confirmed && touches(event, record));
        pair(&touches);
        // A new reading tells what the author confirmed in other words, from another passage.
        let likeness = |event: &FoundEvent, record: &RecordedEvent| {
            let source = item.source(event.evidence);
            let apart = source.zip(record.source.as_ref()).map(|(source, known)| {
                let (one, two) = (source.byte_range, known.byte_range);
                let gap = one.start.max(two.start);
                gap.saturating_sub(one.end.min(two.end))
            });
            // The paragraph of the recorded one was rewritten, and only the words can tell.
            known.of(&event.title, &record.title, apart.unwrap_or(0))
        };
        let mut close: Vec<(f64, usize, usize)> = Vec::new();
        for (index, event) in events.iter().enumerate() {
            for record in left.iter().filter(|record| recorded[**record].confirmed) {
                let near = likeness(event, &recorded[*record]);
                if paired[index].is_none() && near >= likeness::NEAR {
                    close.push((near, index, *record));
                }
            }
        }
        close.sort_by(|one, two| two.0.total_cmp(&one.0));
        let names = analysis.iter().flat_map(|analysis| &analysis.names);
        let people: Vec<_> = names
            .filter(|name| name.kind == NameKind::Character)
            .map(|name| name.name.as_str())
            .collect();
        for (near, index, record) in &close {
            let is_free = paired[*index].is_none() && left.contains(record);
            if is_free
                && *near >= likeness::SAME
                && shares_people(&people, &events[*index], &recorded[*record])
            {
                paired[*index] = Some(*record);
                left.retain(|other| other != record);
            }
        }
        let mut resembles = vec![None; events.len()];
        for (_, index, record) in close {
            if paired[index].is_none() && resembles[index].is_none() && left.contains(&record) {
                resembles[index] = Some(record);
            }
        }
        matched.matches.push(paired);
        matched.others.push(left);
        matched.resembles.push(resembles);
    }
    matched
}

/// Whether two titles can be about the same people. One bets and another one accepts the bet:
/// the words are the same, and the events are two. A title that names nobody fits any other.
fn shares_people(people: &[&str], event: &FoundEvent, record: &RecordedEvent) -> bool {
    let named = |title: &str| -> Vec<BTreeSet<String>> {
        let title = format!(" {} ", words(title));
        let is_in = |word: &String| title.contains(&format!(" {word} "));
        let people = people.iter().map(|name| names::words(name));
        people.filter(|name| name.iter().any(is_in)).collect()
    };
    let (one, two) = (named(&event.title), named(&record.title));
    one.is_empty() || two.is_empty() || one.iter().any(|name| two.contains(name))
}

/// Takes back an event and the facts that rest on its own passage.
pub(crate) fn withdraw(
    project: &Project,
    event_id: Uuid,
    revision: &CanonRevision,
    actor: &str,
) -> Result<()> {
    withdraw_all(project, &[(event_id, revision.clone())], actor)
}

fn withdraw_all(project: &Project, events: &[(Uuid, CanonRevision)], actor: &str) -> Result<()> {
    let mut evidence = HashMap::new();
    for (id, revision) in events {
        let record = project.canon_record(*id, Some(revision.id))?;
        evidence.insert(*id, record.definition.evidence);
    }
    let facts = project.approved_facts()?;
    let rests_on = |fact: &AssertionRevision| {
        let StoryScope::Since { event_id } = &fact.story_scope else {
            return false;
        };
        evidence.get(event_id).is_some_and(|evidence| {
            fact.supports.iter().any(|support| {
                matches!(&support.provenance, Provenance::Text { anchor }
                    if evidence.contains(&anchor.source))
            })
        })
    };
    let dependent = facts.all_active().filter(|fact| rests_on(fact));
    let dependent = dependent.map(|fact| fact.revision_id).collect();
    withdraw_facts(project, dependent, actor)?;
    project.withdraw_events(events, actor)?;
    Ok(())
}

/// Takes back an event for the author. The analysis does not suggest again what it recorded
/// on its own and the author removed.
pub(crate) fn remove(project: &Project, event_id: Uuid, revision: &CanonRevision) -> Result<()> {
    let book = Book::open(project.reopen()?)?;
    let refusal = book.recorded.iter().position(|event| event.id == event_id);
    let refusal = refusal.and_then(|index| {
        let event = &book.recorded[index];
        if !event.confirmed {
            return Some((event.scene_id?, event.title.clone()));
        }
        // The analysis still finds the event under the title the author replaced.
        let found = book.analyses.iter().zip(&book.matches).zip(&book.scenes);
        found
            .filter_map(|((analysis, matches), item)| {
                let place = matches.iter().position(|record| *record == Some(index))?;
                Some((
                    item.scene.id,
                    analysis.as_ref()?.events[place].title.clone(),
                ))
            })
            .find(|(_, title)| !same_text(title, &event.title))
    });
    withdraw(project, event_id, revision, AUTHOR)?;
    if let Some((scene_id, title)) = refusal {
        project.update_analysis_review(|review| {
            review.refused.push(Refusal {
                scene_id,
                title,
                quote: String::new(),
                change: None,
            });
        })?;
    }
    Ok(())
}

/// Takes back one change of an event for the author, and keeps the analysis from recording it
/// again. Returns what was refused for that, so that it can be undone.
pub(crate) fn remove_change(project: Project, id: Uuid) -> Result<Vec<Refusal>> {
    let book = Book::open(project)?;
    let fact = book
        .facts
        .all_active()
        .find(|fact| fact.revision_id == id)
        .ok_or(GONE)?;
    let refusals = book.refusals_of(fact);
    let refused_traits = book.trait_refusals(fact);
    // Refused first: after an interruption, the change is still recorded and can be removed.
    if !refusals.is_empty() || !refused_traits.is_empty() {
        book.project.update_analysis_review(|review| {
            review.refused.extend(refusals.iter().cloned());
            review.refused_traits.extend(refused_traits);
        })?;
    }
    book.project.withdraw_fact(id, AUTHOR)?;
    Ok(refusals)
}

/// Writes the corrections of a sheet. The events they belong to become the author's, so that a
/// new reading of the scene neither replaces them nor adds back what was corrected.
pub(crate) fn correct(
    project: Project,
    events: &[EventCorrection],
    changes: &[ChangeCorrection],
    added_events: Vec<AddedEvent>,
    added_changes: &[AddedChange],
    added_traits: &[AddedTrait],
) -> Result<()> {
    let mut book = Book::open(project)?;
    let recorded = |id: Uuid| {
        let event = book.recorded.iter().find(|event| event.id == id);
        event.ok_or(GONE)
    };
    // Everything is checked before anything is written.
    let mut titles = Vec::new();
    for correction in events {
        if recorded(correction.id)?.source.is_none() {
            return Err(REWRITTEN);
        }
        titles.push(crate::storyline::event_title(&correction.title)?);
        for id in &correction.participants {
            book.chosen(*id)?;
        }
    }
    for added in &added_events {
        crate::storyline::event_title(&added.title)?;
        if book.sentence(&added.anchor.source)? != added.anchor.quote {
            return Err(REWRITTEN);
        }
        for id in &added.participants {
            book.chosen(*id)?;
        }
        if let AddedPlace::After { id } = added.place {
            recorded(id)?;
        }
    }
    for added in added_changes {
        book.statement(added)?;
        if !added_events.iter().any(|event| event.key == added.event_id)
            && recorded(added.event_id)?.source.is_none()
        {
            return Err(REWRITTEN);
        }
    }
    let mut wanted = Vec::new();
    let mut refused_traits = Vec::new();
    for correction in changes {
        let fact = book
            .facts
            .all_active()
            .find(|fact| fact.revision_id == correction.id)
            .ok_or(GONE)?;
        let property = book.facts.property(fact.property_id).ok_or(GONE)?;
        let event_id = match fact.story_scope {
            StoryScope::Since { event_id } => Some(event_id),
            _ if correction.value.is_none() => None,
            _ => {
                book.check_trait(fact)?;
                None
            }
        };
        let value = match (&correction.value, property.value_type) {
            (None, _) => None,
            (Some(NewValue::Text { text }), ValueType::Text) if !text.trim().is_empty() => {
                Some(Value::Text {
                    text: text.split_whitespace().collect::<Vec<_>>().join(" "),
                })
            }
            (Some(NewValue::Page { id }), ValueType::Entity) => Some(Value::Entity {
                entity: book.chosen(*id)?.reference.clone(),
            }),
            _ => return Err(Error::InvalidTask("Give this line a value of its kind.")),
        };
        if let Some(event_id) = event_id.filter(|_| value.is_some())
            && recorded(event_id)?.source.is_none()
        {
            return Err(REWRITTEN);
        }
        let argument = match (&value, change_kind(&property.predicate)) {
            (
                Some(Value::Text { text }),
                Some(kind @ (ChangeKind::Knowledge | ChangeKind::Relationship)),
            ) => book.argument(&FoundChange {
                subject: book.page_name(property.subject_id).ok_or(GONE)?,
                kind,
                value: Some(text.clone()),
                believed_by: None,
            }),
            // Each trait is followed by its own words.
            (Some(Value::Text { text }), _) if event_id.is_none() => Some(text.clone()),
            _ => property.argument_key.clone(),
        };
        // The analysis would say again what no longer follows the same thing.
        let is_gone = value.is_none() || argument != property.argument_key;
        let refusals = if is_gone {
            book.refusals_of(fact)
        } else {
            Vec::new()
        };
        if is_gone {
            refused_traits.extend(book.trait_refusals(fact));
        }
        wanted.push((fact.revision_id, event_id, value, argument, refusals));
    }
    let added_traits = added_traits
        .iter()
        .map(|added| book.added_trait(added))
        .collect::<Result<Vec<_>>>()?;

    // An order that recorded dates exclude is refused here, before the rest is written.
    let mut keys = HashMap::new();
    // Several events after the same one keep the order they were added in.
    for added in added_events.into_iter().rev() {
        keys.insert(added.key, book.add_event(added)?);
    }

    let mut corrected: Vec<Uuid> = events.iter().map(|event| event.id).collect();
    let kept = wanted.iter().filter(|(_, _, value, ..)| value.is_some());
    corrected.extend(kept.filter_map(|(_, event_id, ..)| *event_id));
    let event_of = |added: &AddedChange| *keys.get(&added.event_id).unwrap_or(&added.event_id);
    corrected.extend(added_changes.iter().map(event_of));
    confirm(&book.project, &corrected)?;
    for (correction, title) in events.iter().zip(&titles) {
        let EventCorrection {
            id,
            revision,
            participants,
            ..
        } = correction;
        let project = &book.project;
        project.correct_event(*id, revision, title, participants, AUTHOR)?;
    }
    if !refused_traits.is_empty() {
        book.project
            .update_analysis_review(|review| review.refused_traits.extend(refused_traits))?;
    }
    for (id, _, value, argument, refusals) in wanted {
        // Refused first: after an interruption, the change is still there to correct.
        if !refusals.is_empty() {
            book.project
                .update_analysis_review(|review| review.refused.extend(refusals))?;
        }
        match value {
            Some(value) => book.project.restate_fact(id, argument, value, AUTHOR)?,
            None => book.project.withdraw_fact(id, AUTHOR)?,
        }
    }
    for added in added_changes {
        book.add_change(event_of(added), book.statement(added)?)?;
    }
    if !added_traits.is_empty() {
        Book::open(book.project)?.add_traits(added_traits)?;
    }
    Ok(())
}

fn passage(source: &SourceRef, quote: &str) -> Provenance {
    Provenance::Text {
        anchor: SourceAnchor {
            source: source.clone(),
            span_sha256: ContentHash::of(quote.as_bytes()),
            quote: quote.to_owned(),
        },
    }
}

/// Keeps what the author says a place is to another one. Returns the answer before.
pub(crate) fn link_place(
    project: &Project,
    place: &str,
    other: &str,
    relation: Option<PlaceRelation>,
) -> Result<Option<PlaceRelation>> {
    let names = (name_key(place), name_key(other));
    if names.0 == names.1 {
        return Err(Error::InvalidTask("These are two names of one page."));
    }
    let mut before = None;
    project.update_analysis_review(|review| before = review.link_place(names, relation))?;
    Ok(before)
}

/// Undoes `remove_change`.
pub(crate) fn restore_change(project: &Project, id: Uuid, refused: &[Refusal]) -> Result<()> {
    project.restore_fact(id, AUTHOR)?;
    let book = Book::open(project.reopen()?)?;
    let restored = book.facts.all_active();
    // The one just restored is the next version of what was removed.
    let restored = restored
        .filter(|fact| {
            fact.previous
                .as_ref()
                .is_some_and(|known| known.revision.id == id)
        })
        .flat_map(|fact| book.trait_refusals(fact))
        .collect::<Vec<_>>();
    if !refused.is_empty() || !restored.is_empty() {
        project.update_analysis_review(|review| {
            review.refused.retain(|known| !refused.contains(known));
            review
                .refused_traits
                .retain(|known| !restored.contains(known));
        })?;
    }
    Ok(())
}

/// Remembers that the author stands behind these events.
pub(crate) fn confirm(project: &Project, events: &[Uuid]) -> Result<()> {
    let events: Vec<_> = project
        .recorded_events()?
        .into_iter()
        .filter(|event| !event.confirmed && events.contains(&event.id))
        .map(|event| event.id)
        .collect();
    if !events.is_empty() {
        project.update_analysis_review(|review| review.confirmed.extend(events))?;
    }
    Ok(())
}

/// What the analysis says about when the recorded events happen: whether their scene only
/// looks back on them, and their date.
pub(crate) fn moments(
    project: &Project,
    events: &[StorylineEvent],
) -> Result<HashMap<Uuid, (bool, Option<FoundDate>)>> {
    let scenes = scenes(project)?;
    let analyses = readings(project, &scenes)?;
    let recorded: Vec<_> = events
        .iter()
        .map(|event| RecordedEvent {
            id: event.id,
            revision: event.revision.clone(),
            title: event.title.clone(),
            state: event.state,
            scene_id: event.scene_id,
            source: event.evidence.first().cloned(),
            confirmed: event.confirmed,
        })
        .collect();
    // The author may have given an event another title. Its passage still tells which it is.
    let matches = match_events(&scenes, &analyses, &recorded).matches;
    Ok(analyses
        .iter()
        .zip(&matches)
        .filter_map(|(analysis, found)| Some((analysis.as_ref()?, found)))
        .flat_map(|(analysis, found)| analysis.events.iter().zip(found))
        .filter(|(event, _)| event.recalled || event.date.is_some())
        .filter_map(|(event, record)| Some((recorded[(*record)?].id, (event.recalled, event.date))))
        .collect())
}

fn page_kind(kind: NameKind) -> &'static str {
    match kind {
        NameKind::Character => "character",
        NameKind::Location => "location",
        NameKind::Institution => "institution",
        NameKind::Object => "object",
    }
}

fn predicate(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Place => "place",
        ChangeKind::Holder => "holder",
        ChangeKind::Condition => "condition",
        ChangeKind::Relationship => "relationship",
        ChangeKind::Knowledge => "knowledge",
        ChangeKind::Role => "role",
    }
}

fn change_kind(name: &str) -> Option<ChangeKind> {
    [
        ChangeKind::Place,
        ChangeKind::Holder,
        ChangeKind::Condition,
        ChangeKind::Relationship,
        ChangeKind::Knowledge,
        ChangeKind::Role,
    ]
    .into_iter()
    .find(|kind| predicate(*kind) == name)
}

fn value_type(kind: ChangeKind) -> ValueType {
    match kind {
        ChangeKind::Holder => ValueType::Entity,
        _ => ValueType::Text,
    }
}

pub(super) fn words(text: &str) -> String {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was found in each scene whose current text needs no more reading.
fn readings(project: &Project, scenes: &[BookScene]) -> Result<Vec<Option<SceneAnalysis>>> {
    let readings = Readings::new(project, false);
    scenes.iter().map(|item| readings.whole(item)).collect()
}

pub(super) fn same_text(a: &str, b: &str) -> bool {
    words(a) == words(b)
}

/// Takes approved facts back.
pub(super) fn withdraw_facts(project: &Project, facts: Vec<Uuid>, actor: &str) -> Result<()> {
    if !facts.is_empty()
        && let Some(saved) = project.load_knowledge()?
    {
        let bindings = facts
            .into_iter()
            .map(|id| saved.records.assertion_review_binding(id))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        project.review_all_knowledge(&bindings, Disposition::Withdrawn, actor)?;
    }
    Ok(())
}

fn reference(entity: &Entity) -> EntityRef {
    EntityRef {
        entity_id: entity.id,
        revision: entity.revision.clone(),
    }
}

fn capitalized(name: &str) -> String {
    let mut characters = name.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}

/// Takes back the events that only the analysis stands behind. Says whether there were any.
fn withdraw_found(project: &Project, events: &[Uuid]) -> Result<bool> {
    if events.is_empty() {
        return Ok(false);
    }
    let events: HashSet<_> = events.iter().collect();
    let known = project.recorded_events()?.into_iter();
    let found: Vec<_> = known
        .filter(|event| events.contains(&event.id) && !event.confirmed)
        .map(|event| (event.id, event.revision))
        .collect();
    withdraw_all(project, &found, AUTHOR)?;
    Ok(!found.is_empty())
}

impl Editor {
    /// What the analysis found in the current text of the book, and what the author has
    /// answered so far. Reads only.
    pub fn story_analysis(&self) -> Result<StoryAnalysis> {
        Book::look(self.project().reopen()?)?.view()
    }

    /// Records one answer of the author and shows the result.
    pub fn answer_story_analysis(&self, answer: AnalysisAnswer) -> Result<AnalysisAnswered> {
        let mut book = Book::open(self.project().reopen()?)?;
        let mut conflicts = Vec::new();
        let mut done = None;
        match answer {
            AnalysisAnswer::Accept {
                scene_id,
                run_id,
                events,
                pages,
            } => {
                let (scene, _) = book.scene(scene_id, run_id)?;
                book.join(scene)?;
                book.choose(&pages)?;
                conflicts = book.accept(scene, &events, AUTHOR)?;
                let recorded: Vec<_> = events
                    .iter()
                    .filter_map(|event| Some(book.recorded[book.matches[scene][*event]?].id))
                    .collect();
                confirm(&book.project, &recorded)?;
            }
            AnalysisAnswer::AcceptReady { scenes } => {
                let (taken, excluded) = book.accept_ready(&scenes)?;
                (done, conflicts) = (Some(taken), excluded);
            }
            AnalysisAnswer::SettleTraits => book.settle_traits()?,
            AnalysisAnswer::WithdrawTraits => book.withdraw_traits()?,
            AnalysisAnswer::Confirm { events } => confirm(&book.project, &events)?,
            AnalysisAnswer::WithdrawFound { scenes } => {
                let mut events = Vec::new();
                let mut taken = 0;
                for scene in scenes {
                    if taken > 0 && events.len() + scene.len() > MAX_WITHDRAWN {
                        break;
                    }
                    events.extend(scene);
                    taken += 1;
                }
                withdraw_found(&book.project, &events)?;
                done = Some(taken);
            }
            AnalysisAnswer::Refuse {
                scene_id,
                run_id,
                event,
                change,
            } => {
                let refusal = book.refusal(scene_id, run_id, event, change)?;
                book.project.update_analysis_review(|review| {
                    if !review.refused.contains(&refusal) {
                        review.refused.push(refusal);
                    }
                })?;
            }
            AnalysisAnswer::Restore {
                scene_id,
                run_id,
                event,
                change,
            } => {
                let refusal = book.refusal(scene_id, run_id, event, change)?;
                book.project.update_analysis_review(|review| {
                    review.refused.retain(|known| {
                        known.scene_id != refusal.scene_id
                            || known.change != refusal.change
                            || !(same_text(&known.title, &refusal.title)
                                || known.quote == refusal.quote)
                    });
                })?;
            }
            AnalysisAnswer::Withdraw { event_id, revision } => {
                remove(&book.project, event_id, &revision)?;
            }
            AnalysisAnswer::Place { scene_id, place } => {
                if book.scenes.iter().all(|item| item.scene.id != scene_id) {
                    return Err(Error::ChangedScene);
                }
                book.project.update_analysis_review(|review| {
                    match place {
                        Some(place) => review.places.insert(scene_id, place),
                        None => review.places.remove(&scene_id),
                    };
                })?;
            }
            AnalysisAnswer::CreatePages { names } => {
                for name in names {
                    // A name that got its page meanwhile needs nothing more.
                    if book.pages(&name).is_empty() {
                        book.page(&name, NameKind::Object)?;
                    }
                }
            }
            AnalysisAnswer::SameAs { name, other } => book.same_as(&name, &other)?,
            AnalysisAnswer::Distinct { name, others } => {
                book.project.update_analysis_review(|review| {
                    let key = name_key(&name);
                    let pairs = others.iter().map(|other| pair(&key, &name_key(other)));
                    review.distinct.extend(pairs);
                })?;
            }
            AnalysisAnswer::JoinPages { page, into } => {
                let expected = book.chosen(page)?.reference.revision.clone();
                let into = book.chosen(into)?.id;
                book.project.retire_entity(page, &expected, Some(into))?;
            }
            AnalysisAnswer::DistinctPages { page, others } => {
                let keys = |id: Uuid| -> Vec<_> {
                    let pages = book.pages.iter();
                    let own = pages.filter(|(_, pages)| pages.iter().any(|page| page.id == id));
                    own.map(|(key, _)| key.clone()).collect()
                };
                let own = keys(page);
                let others: Vec<_> = others.into_iter().flat_map(keys).collect();
                book.project.update_analysis_review(|review| {
                    for key in &own {
                        review
                            .distinct
                            .extend(others.iter().map(|other| pair(key, other)));
                    }
                })?;
            }
            AnalysisAnswer::Separate { name } => book.separate(&name)?,
            AnalysisAnswer::LinkPlace {
                name,
                other,
                relation,
            } => {
                link_place(&book.project, &name, &other, relation)?;
            }
            AnalysisAnswer::IgnoreName { name } => {
                book.project.update_analysis_review(|review| {
                    review.ignored_names.insert(name_key(&name));
                })?;
            }
            AnalysisAnswer::RestoreName { name } => {
                let key = name_key(&name);
                for (id, removed) in book.retired.removed_names() {
                    if name_key(removed) == key && !book.pages.contains_key(&key) {
                        book.project.restore_entity(id)?;
                    }
                }
                book.project.update_analysis_review(|review| {
                    review.ignored_names.remove(&name_key(&name));
                })?;
            }
        }
        Ok(AnalysisAnswered {
            analysis: self.story_analysis()?,
            done,
            conflicts,
        })
    }
}

impl Book {
    fn refusal(
        &self,
        scene_id: Uuid,
        run_id: Uuid,
        event: usize,
        change: Option<usize>,
    ) -> Result<Refusal> {
        let (scene, analysis) = self.scene(scene_id, run_id)?;
        let event = analysis.events.get(event).ok_or(Error::ChangedScene)?;
        Ok(Refusal {
            scene_id,
            title: event.title.clone(),
            quote: self.quote(scene, event),
            change: change
                .map(|index| event.changes.get(index).cloned().ok_or(Error::ChangedScene))
                .transpose()?,
        })
    }
}
