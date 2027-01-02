//! The Story Bible at a glance: its pages with what identifies each, and how much every chapter
//! names them. One reading answers for all the pages, and no model takes part.
//!
//! The author can stop the reading at a point of the book. Everything is then worked out again from
//! what the text has said by there, in reading order: a page shows only under a name the reader has
//! met, and what rests on a later passage, even in part, is left out. The texts written for a page
//! know the whole book, so none of them is used.

use crate::{
    Editor, Result, analysis,
    mentions::{self, Kept, Mention, Names},
    sheet::{self, PageSheet},
    storyline::{self, ChangeView, PassageText, StorylineView, TraitView},
};
use narrative_core::{ByteRange, SourceRef};
use narrative_project::{
    Manifest, Project,
    analysis::TraitKind,
    articles::{PartKind, carried},
    bible_view::BibleView,
    canon::{Authority, EventState},
    knowledge::Value,
};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

/// The pages shown first when the author has chosen none.
const FEATURED: usize = 6;
/// Characters of what a card says, and of the line of a list.
const ABOUT_CHARS: usize = 200;
const LINE_CHARS: usize = 96;
/// The passages one look at a chapter gives.
const MOST_PASSAGES: usize = 40;
const QUOTE_CHARS: usize = 160;

/// Where the reading stops, in the order of the book. Without a scene, at an edge of the chapter.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    pub document_id: Uuid,
    #[serde(default)]
    pub scene_id: Option<Uuid>,
    pub edge: Edge,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    Start,
    End,
}

/// What is read of a chapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ChapterState {
    Read,
    /// The file changed outside Plume, or its scenes wait for an answer.
    Changed,
    Gone,
}

struct Chapter {
    id: Uuid,
    state: ChapterState,
    scenes: Vec<(Uuid, ByteRange)>,
}

struct Page {
    id: Uuid,
    name: String,
    aliases: Vec<String>,
    kind: String,
    about: Option<String>,
    line: Option<String>,
    written: bool,
}

/// An event that concerns a page.
struct Told {
    page: usize,
    /// Where the book first tells it.
    chapter: usize,
    /// Where its last passage ends. The reader knows it from there.
    known: (usize, usize),
    event: Uuid,
    takes_part: bool,
}

/// The pages and the chapters, put together once for each state of the story.
pub(crate) struct Known {
    pages: Vec<Page>,
    places: HashMap<Uuid, usize>,
    names: Names,
    chapters: Vec<Chapter>,
    mentions: Vec<Vec<Mention>>,
    told: Vec<Told>,
    story: Arc<StorylineView>,
}

/// How much one chapter has of a page: its place among the chapters, the mentions, the events that
/// concern the page, and those it takes part in.
#[derive(Clone, Copy, Debug, Default, Serialize)]
struct Cell(usize, usize, usize, usize);

#[derive(Debug, Serialize)]
struct ChapterRow {
    id: Uuid,
    state: ChapterState,
}

#[derive(Debug, Serialize)]
struct PageRow<'a> {
    id: Uuid,
    name: &'a str,
    kind: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    aliases: Vec<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<String>,
    written: bool,
    /// The mentions, and the chapters that have one.
    mentions: usize,
    chapters: usize,
    /// Its place in the order of how much the book comes back to each page, from 0.
    rank: usize,
    /// What the chapter the author is in has of the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    here: Option<(usize, usize, usize)>,
    /// Other pages have one of its names, so some mentions belong to nobody.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    shared: bool,
}

#[derive(Debug, Serialize)]
struct Card {
    id: Uuid,
    pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    place: Option<LastPlace>,
    strip: Vec<Cell>,
}

/// Where the story last puts someone, with the chapter that says so.
#[derive(Debug, Serialize)]
struct LastPlace {
    name: String,
    document_id: Uuid,
}

#[derive(Debug, Serialize)]
struct Outline<'a> {
    /// The chapters of the reading, in order. Those after its end are not here.
    chapters: Vec<ChapterRow>,
    pages: Vec<PageRow<'a>>,
    featured: Vec<Card>,
    /// None when its file cannot be read. It is left as it is.
    view: Option<BibleView>,
    /// The pages that another one took over, and which. Notes can still be about them.
    joined: BTreeMap<Uuid, Uuid>,
}

/// A passage that names a page, with the paragraph around it.
#[derive(Debug, Serialize)]
struct NamedAt {
    source: SourceRef,
    #[serde(flatten)]
    text: PassageText,
}

#[derive(Debug, Serialize)]
struct ToldAt {
    title: String,
    source: SourceRef,
    state: EventState,
    recalled: bool,
    takes_part: bool,
}

#[derive(Debug, Serialize)]
struct Evidence {
    mentions: usize,
    passages: Vec<NamedAt>,
    events: Vec<ToldAt>,
}

/// An answer, or the word that the chosen point of the book is not there any more. Nothing ever
/// reads further than what was asked.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum Answer<T> {
    Found(T),
    /// The chapter or the scene is gone.
    NoBoundary,
    /// The page does not show at this point.
    Withheld,
}

/// The pages as one reading has them.
struct Reading<'a> {
    known: &'a Known,
    /// The chapter the reading stops in, and the byte where it does.
    limit: Option<(usize, usize)>,
    /// The name each page shows under, in the order of the pages. None while the text has not
    /// named it.
    shown: Vec<Option<&'a str>>,
    /// The names met so far. None when the whole book is read.
    met: Option<HashSet<usize>>,
    cells: Vec<BTreeMap<usize, Cell>>,
    /// The chapters with an event on record that someone takes part in.
    acted: HashSet<usize>,
}

impl Known {
    pub(crate) fn read(project: &Project, kept: &Mutex<Kept>) -> Result<Arc<Self>> {
        project.remembered_with_articles(|| Self::compose(project, kept))
    }

    fn compose(project: &Project, kept: &Mutex<Kept>) -> Result<Self> {
        let manifest = project.manifest()?;
        let entities = project.pages()?;
        let names = Names::of(&entities);
        let mut named = Vec::new();
        let mut chapters = Vec::new();
        {
            let mut kept = kept
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut current = HashSet::new();
            for chapter in &manifest.chapters {
                let frozen = project.chapter_in(&manifest, chapter.document_id).ok();
                let state = match &frozen {
                    Some(_) => ChapterState::Read,
                    None if project.chapter_file_missing(&chapter.file_name) => ChapterState::Gone,
                    None => ChapterState::Changed,
                };
                let scenes = frozen.iter().flat_map(|frozen| &frozen.revision().scenes);
                chapters.push(Chapter {
                    id: chapter.document_id,
                    state,
                    scenes: scenes.map(|scene| (scene.id, scene.byte_range)).collect(),
                });
                named.push(frozen.map(|frozen| {
                    current.insert(frozen.revision().id);
                    kept.chapter(&names, &frozen)
                }));
            }
            kept.keep(&current);
        }
        let story = storyline::read(project)?;
        let order: HashMap<_, _> = chapters
            .iter()
            .enumerate()
            .map(|(index, chapter)| (chapter.id, index))
            .collect();
        let places: HashMap<_, _> = entities
            .iter()
            .enumerate()
            .map(|(index, entity)| (entity.id, index))
            .collect();
        let told = told(&story, &places, &order);
        let articles = analysis::Articles::open(project)?;
        let mut traits: HashMap<Uuid, &TraitView> = HashMap::new();
        for row in &story.traits {
            if !matches!(
                row.kind,
                TraitKind::Looks | TraitKind::Temper | TraitKind::Age
            ) {
                let best = traits.entry(row.subject_id).or_insert(row);
                // What someone does says more than where they come from.
                if best.kind != row.kind && row.kind == TraitKind::Trade {
                    *best = row;
                }
            }
        }
        let mut pages = Vec::new();
        for entity in entities.iter() {
            let article = articles.read(entity.id)?;
            let parts = article.iter().flat_map(|article| &article.parts);
            let written = parts.clone().any(|part| !part.text.trim().is_empty());
            let lead = parts
                .filter(|part| part.kind == PartKind::Lead)
                .map(|part| part.text.as_str())
                .find(|text| !text.trim().is_empty());
            let body = entity.body()?;
            let own = body.split("\n\n").map(str::trim).find(|text| {
                text.chars()
                    .next()
                    .is_some_and(|ch| ch.is_alphanumeric() || "«\"“*_[".contains(ch))
            });
            let text = lead.or(own).map(plain).filter(|text| !text.is_empty());
            let trait_line = || traits.get(&entity.id).map(|row| upper(row.text.trim()));
            let mut names = entity.metadata.all_names();
            let name = names.next().unwrap_or_default().to_owned();
            let all: Vec<_> = entity.metadata.all_names().collect();
            pages.push(Page {
                id: entity.id,
                about: text
                    .as_deref()
                    .map(|text| whole_sentences(text, ABOUT_CHARS))
                    .or_else(trait_line),
                line: text
                    .as_deref()
                    .map(|text| identity(text, &all))
                    .or_else(trait_line)
                    .map(|line| cut(&line, LINE_CHARS)),
                written: written || !body.trim().is_empty(),
                aliases: names.map(str::to_owned).collect(),
                name,
                kind: entity.metadata.kind.clone(),
            });
        }
        Ok(Self {
            pages,
            places,
            names,
            chapters,
            mentions: mentions::settle(&named),
            told,
            story,
        })
    }

    /// Where a reading stops, or nothing when that point is gone.
    fn limit(&self, at: Boundary) -> Option<(usize, usize)> {
        let chapter = self
            .chapters
            .iter()
            .position(|chapter| chapter.id == at.document_id)?;
        let place = match (at.scene_id, at.edge) {
            (None, Edge::Start) => 0,
            (None, Edge::End) => usize::MAX,
            (Some(id), edge) => {
                let mut scenes = self.chapters[chapter].scenes.iter();
                let (_, range) = scenes.find(|(scene, _)| *scene == id)?;
                match edge {
                    Edge::Start => range.start,
                    Edge::End => range.end,
                }
            }
        };
        Some((chapter, place))
    }
}

/// The current passages of the events, each with the pages the event concerns.
fn told(
    story: &StorylineView,
    places: &HashMap<Uuid, usize>,
    order: &HashMap<Uuid, usize>,
) -> Vec<Told> {
    let mut told = Vec::new();
    for event in &story.events {
        let at = |source: &SourceRef| {
            let chapter = *order.get(&source.document_id)?;
            Some((chapter, source.byte_range.end))
        };
        let passages: Option<Vec<_>> = event.evidence.iter().map(at).collect();
        // An event counts once, in the chapter that tells it first.
        let Some((known, (chapter, _))) =
            passages.and_then(|passages| Some((*passages.iter().max()?, *passages.iter().min()?)))
        else {
            continue;
        };
        let changes = story.changes.get(&event.id).into_iter().flatten();
        let mut pages: HashSet<Uuid> = event.participants.iter().copied().collect();
        for change in changes {
            pages.insert(change.subject_id);
            pages.extend(change.place);
            if let Value::Entity { entity } = &change.value {
                pages.insert(entity.entity_id);
            }
        }
        let is_recalled = story
            .moments
            .get(&event.id)
            .is_some_and(|moment| moment.recalled);
        let happened = event.state == EventState::Occurred
            && event.authority != Authority::Draft
            && !is_recalled;
        for id in pages {
            if let Some(page) = places.get(&id) {
                told.push(Told {
                    page: *page,
                    chapter,
                    known,
                    event: event.id,
                    takes_part: happened && event.participants.contains(&id),
                });
            }
        }
    }
    told
}

impl<'a> Reading<'a> {
    fn new(known: &'a Known, limit: Option<(usize, usize)>) -> Self {
        let mut reading = Self {
            known,
            limit,
            shown: Vec::new(),
            met: None,
            cells: vec![BTreeMap::new(); known.pages.len()],
            acted: HashSet::new(),
        };
        // How often each name was met, for the pages that only go by another name so far.
        let mut met: HashMap<usize, usize> = HashMap::new();
        for (chapter, mention) in reading.mentions() {
            *met.entry(mention.name).or_default() += 1;
            if let Some(page) = mention.page {
                let cell = reading.cells[page]
                    .entry(chapter)
                    .or_insert(Cell(chapter, 0, 0, 0));
                cell.1 += 1;
            }
        }
        for told in &known.told {
            if reading.has(told.known.0, told.known.1) {
                let cells = &mut reading.cells[told.page];
                let cell = cells
                    .entry(told.chapter)
                    .or_insert(Cell(told.chapter, 0, 0, 0));
                cell.2 += 1;
                cell.3 += usize::from(told.takes_part);
                if told.takes_part {
                    reading.acted.insert(told.chapter);
                }
            }
        }
        reading.shown = known
            .pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                if limit.is_none() {
                    return Some(page.name.as_str());
                }
                // A name that several pages have does not say that this one was met.
                let is_named = reading.cells[index].values().any(|cell| cell.1 > 0);
                let count = |name: &str| {
                    let place = known.names.place(name)?;
                    met.get(&place).copied()
                };
                if !is_named {
                    return None;
                }
                let names = std::iter::once(page.name.as_str());
                let mut aliases = page.aliases.iter().map(String::as_str).collect::<Vec<_>>();
                aliases.sort_by_key(|name| Reverse(count(name)));
                let mut names = names.chain(aliases);
                names.find(|name| count(name).is_some())
            })
            .collect();
        reading.met = limit.map(|_| met.into_keys().collect());
        // What is not named yet says nothing, not even where its events are.
        for (page, shown) in reading.shown.iter().enumerate() {
            if shown.is_none() {
                reading.cells[page].clear();
            }
        }
        reading
    }

    /// Whether the reading has come to the end of a passage.
    fn has(&self, chapter: usize, end: usize) -> bool {
        self.limit
            .is_none_or(|(last, place)| chapter < last || chapter == last && end <= place)
    }

    fn mentions(&self) -> impl Iterator<Item = (usize, &'a Mention)> + use<'a> {
        let (known, limit) = (self.known, self.limit);
        let chapters = known.mentions.iter().enumerate();
        chapters
            .take_while(move |(chapter, _)| limit.is_none_or(|(last, _)| *chapter <= last))
            .flat_map(|(chapter, found)| found.iter().map(move |mention| (chapter, mention)))
            .filter(move |(chapter, mention)| {
                limit.is_none_or(|(last, place)| *chapter < last || mention.at.end <= place)
            })
    }

    /// The chapters that are in the reading, even in part.
    fn chapters(&self) -> &'a [Chapter] {
        let count = match self.limit {
            // The reading stops before the first word of the chapter.
            Some((chapter, 0)) => chapter,
            Some((chapter, _)) => chapter + 1,
            None => self.known.chapters.len(),
        };
        &self.known.chapters[..count]
    }

    fn name(&self, id: Uuid) -> Option<&'a str> {
        self.shown[*self.known.places.get(&id)?]
    }

    fn aliases(&self, page: usize) -> Vec<&'a str> {
        let Page { name, aliases, .. } = &self.known.pages[page];
        let is_met = |name: &str| match &self.met {
            None => true,
            Some(met) => self
                .known
                .names
                .place(name)
                .is_some_and(|place| met.contains(&place)),
        };
        let all = std::iter::once(name).chain(aliases).map(String::as_str);
        all.filter(|name| Some(*name) != self.shown[page] && is_met(name))
            .collect()
    }

    /// Whether a text written by a model has no name that the reader has not met.
    fn is_clean(&self, text: &str) -> bool {
        let Some(met) = &self.met else {
            return true;
        };
        self.known
            .names
            .within(text)
            .iter()
            .all(|name| met.contains(name))
    }

    fn has_source(&self, source: &SourceRef) -> bool {
        let chapters = &self.known.chapters;
        let place = chapters
            .iter()
            .position(|chapter| chapter.id == source.document_id);
        place.is_some_and(|chapter| self.has(chapter, source.byte_range.end))
    }

    /// The story as the reading has it: only what its passages, all of them, have told by then.
    fn story(&self, project: &Project) -> Result<Arc<StorylineView>> {
        let whole = &self.known.story;
        if self.limit.is_none() {
            return Ok(whole.clone());
        }
        let is_told = |sources: &[SourceRef]| {
            !sources.is_empty() && sources.iter().all(|source| self.has_source(source))
        };
        let mut events = Vec::new();
        for event in whole.events.iter().filter(|event| is_told(&event.evidence)) {
            let mut event = event.clone();
            if !self.is_clean(&event.title) {
                // The words of the book itself, since the title knows a name that comes later.
                let texts = storyline::passage_texts(project, &event.evidence[..1])?;
                let Some(text) = texts.into_iter().flatten().next() else {
                    continue;
                };
                event.title = cut(text.words.trim(), QUOTE_CHARS);
            }
            event.participants.retain(|id| self.name(*id).is_some());
            events.push(event);
        }
        let kept: HashSet<_> = events.iter().map(|event| event.id).collect();
        let changes = whole
            .changes
            .iter()
            .filter(|(event, _)| kept.contains(event))
            .map(|(event, changes)| {
                let changes = changes.iter().filter_map(|change| self.change(change));
                (*event, changes.collect())
            })
            .collect();
        let moments = whole
            .moments
            .iter()
            .filter(|(event, _)| kept.contains(event));
        let names = self.known.pages.iter().zip(&self.shown);
        Ok(Arc::new(StorylineView {
            changes,
            moments: moments.map(|(event, moment)| (*event, *moment)).collect(),
            names: names
                .filter_map(|(page, name)| Some((page.id, (*name)?.to_owned())))
                .collect(),
            traits: whole
                .traits
                .iter()
                .filter_map(|row| self.trait_row(row))
                .collect(),
            events,
        }))
    }

    fn change(&self, change: &ChangeView) -> Option<ChangeView> {
        let is_shown = |id: Uuid| self.name(id).is_some();
        let is_known = match &change.value {
            Value::Entity { entity } => is_shown(entity.entity_id),
            Value::Text { text } => self.is_clean(text),
            _ => true,
        };
        let is_known = is_known
            && is_shown(change.subject_id)
            && change.believed_by.is_none_or(is_shown)
            && change
                .argument_key
                .as_deref()
                .is_none_or(|key| self.is_clean(key));
        is_known.then(|| {
            let mut change = change.clone();
            change.place = change.place.filter(|id| is_shown(*id));
            change.around.retain(|id| is_shown(*id));
            change
        })
    }

    /// A trait in the words that were grouped from several passages knows all of them. When some
    /// come later, the words of the book at the first one stand in its place.
    fn trait_row(&self, row: &TraitView) -> Option<TraitView> {
        self.name(row.subject_id)?;
        let first = row.source.clone().zip(row.quote.clone());
        let passages: Vec<_> = first.into_iter().chain(row.also.iter().cloned()).collect();
        let count = passages.len();
        let mut told = passages
            .into_iter()
            .filter(|(source, _)| self.has_source(source));
        let (source, quote) = told.next()?;
        let also: Vec<_> = told.collect();
        let text = match also.len() + 1 == count && self.is_clean(&row.text) {
            true => row.text.clone(),
            false => cut(&plain(&quote), QUOTE_CHARS),
        };
        Some(TraitView {
            text,
            source: Some(source),
            quote: Some(quote),
            also,
            ..row.clone()
        })
    }

    /// What the page says at this point, from the facts alone.
    fn line(&self, story: &StorylineView, page: usize, most: usize) -> Option<String> {
        let Page {
            id, about, line, ..
        } = &self.known.pages[page];
        if self.limit.is_none() {
            return if most == LINE_CHARS {
                line.clone()
            } else {
                about.clone()
            };
        }
        let is_telling = |row: &&TraitView| {
            row.subject_id == *id
                && !matches!(
                    row.kind,
                    TraitKind::Looks | TraitKind::Temper | TraitKind::Age
                )
        };
        let rows = || story.traits.iter().filter(is_telling);
        let best = rows()
            .find(|row| row.kind == TraitKind::Trade)
            .or_else(|| rows().next())?;
        Some(cut(&upper(best.text.trim()), most))
    }

    /// In how many chapters someone counts, and how many events they take part in. Where events are
    /// on record, only those who take part in them count: a common word such as "guide" is written
    /// in many chapters without anyone there. For any other page, the chapters that name it.
    fn presence(&self, page: usize) -> (usize, usize) {
        let cells = self.cells[page].values();
        if self.known.pages[page].kind != "character" {
            return (cells.filter(|cell| cell.1 > 0).count(), 0);
        }
        cells.fold((0, 0), |(chapters, events), cell| {
            let is_there = cell.3 > 0 || cell.1 > 0 && !self.acted.contains(&cell.0);
            (chapters + usize::from(is_there), events + cell.3)
        })
    }

    /// The pages in the order of how much the book comes back to them.
    fn by_presence(&self) -> Vec<usize> {
        let mut pages: Vec<_> = (0..self.known.pages.len())
            .filter(|page| self.shown[*page].is_some())
            .collect();
        pages.sort_by_cached_key(|page| {
            let (mentions, chapters) = self.named(*page);
            let name = self.shown[*page].unwrap_or_default();
            (
                Reverse(self.presence(*page)),
                Reverse(chapters),
                Reverse(mentions),
                narrative_project::normalize_catalog_name(name),
            )
        });
        pages
    }

    fn named(&self, page: usize) -> (usize, usize) {
        let cells = self.cells[page].values().filter(|cell| cell.1 > 0);
        cells.fold((0, 0), |(mentions, chapters), cell| {
            (mentions + cell.1, chapters + 1)
        })
    }

    /// The pages the author put first, then the characters most present in the book. A book
    /// without characters shows its other pages.
    fn featured(&self, view: Option<&BibleView>) -> Vec<(usize, bool)> {
        let pins = view.map_or(&[][..], |view| &view.pins);
        let pins = pins
            .iter()
            .filter_map(|id| self.known.places.get(id).copied());
        let mut chosen: Vec<_> = pins
            .filter(|page| self.shown[*page].is_some())
            .map(|page| (page, true))
            .collect();
        let is_person = |page: &usize| self.known.pages[*page].kind == "character";
        let order = self.by_presence();
        let people = order.iter().any(&is_person);
        for page in order {
            if chosen.len() >= FEATURED {
                break;
            }
            let Page { id, written, .. } = &self.known.pages[page];
            let (mentions, chapters) = self.named(page);
            let is_hidden = view.is_some_and(|view| view.hidden.contains(id));
            // Nothing is put first only to fill the room.
            let is_telling = chapters > 1 || mentions > 0 && *written && self.limit.is_none();
            if is_telling
                && !is_hidden
                && (is_person(&page) || !people)
                && !chosen.iter().any(|(known, _)| *known == page)
            {
                chosen.push((page, false));
            }
        }
        chosen
    }

    fn outline(&self, project: &Project, here: Option<Uuid>) -> Result<Outline<'a>> {
        let story = self.story(project)?;
        let retired = project.retired_pages()?;
        let view = project.bible_view().ok();
        let view = view.map(|view| view.in_use(&|page| retired.now(page)));
        let chapters = self.chapters();
        let here = here.and_then(|id| chapters.iter().position(|chapter| chapter.id == id));
        let mut order = vec![0; self.known.pages.len()];
        for (rank, page) in self.by_presence().into_iter().enumerate() {
            order[page] = rank;
        }
        let pages = self.known.pages.iter().enumerate();
        let pages = pages
            .filter_map(|(index, page)| {
                let (mentions, chapters) = self.named(index);
                let found = here.and_then(|chapter| self.cells[index].get(&chapter));
                Some(PageRow {
                    id: page.id,
                    name: self.shown[index]?,
                    kind: &page.kind,
                    aliases: self.aliases(index),
                    line: self.line(&story, index, LINE_CHARS),
                    written: page.written && self.limit.is_none(),
                    mentions,
                    chapters,
                    rank: order[index],
                    here: found.map(|cell| (cell.1, cell.2, cell.3)),
                    shared: self.known.names.shared(index).next().is_some() && self.limit.is_none(),
                })
            })
            .collect();
        let ranks = project.story_ranks(&project.manifest()?);
        let mut featured = Vec::new();
        for (index, pinned) in self.featured(view.as_ref()) {
            let id = self.known.pages[index].id;
            let over = self.over(project, id)?;
            let place = sheet::last_place(&story, &ranks, &over, id).and_then(|(value, source)| {
                let name = match value {
                    Value::Entity { entity } => self.name(entity.entity_id)?.to_owned(),
                    Value::Text { text } => text,
                    _ => return None,
                };
                Some(LastPlace {
                    name,
                    document_id: source?.document_id,
                })
            });
            featured.push(Card {
                id,
                pinned,
                about: self.line(&story, index, ABOUT_CHARS),
                place,
                strip: self.cells[index].values().copied().collect(),
            });
        }
        Ok(Outline {
            chapters: chapters
                .iter()
                .map(|chapter| ChapterRow {
                    id: chapter.id,
                    state: chapter.state,
                })
                .collect(),
            pages,
            featured,
            view: view.map(|view| self.arranged(view)),
            joined: retired
                .iter()
                .filter(|_| self.limit.is_none())
                .filter_map(|page| Some((page.id, retired.now(page.id)?)))
                .collect(),
        })
    }

    /// The arrangement without the pages that are gone or not met yet. The file keeps them.
    fn arranged(&self, mut view: BibleView) -> BibleView {
        view.pins.retain(|id| self.name(*id).is_some());
        view.favorites.retain(|id| self.name(*id).is_some());
        view.hidden.retain(|id| self.name(*id).is_some());
        view.members.retain(|id, _| self.name(*id).is_some());
        if self.limit.is_some() {
            // A category of the author may say what a page turns out to be.
            view.categories.clear();
            view.members.clear();
        }
        view
    }

    /// What the text of a page says no longer holds, as far as the reading goes.
    fn over(&self, project: &Project, id: Uuid) -> Result<Vec<narrative_project::articles::Over>> {
        let mut over = analysis::over(project, id)?;
        if self.limit.is_some() {
            let manifest = project.manifest()?;
            over.retain(|over| self.has_passage(&manifest, &over.by));
        }
        Ok(over)
    }

    fn has_passage(&self, manifest: &Manifest, source: &SourceRef) -> bool {
        carried(manifest, source).is_some_and(|source| self.has_source(&source))
    }

    fn evidence(&self, project: &Project, page: usize, chapters: &[Uuid]) -> Result<Evidence> {
        let manifest = project.manifest()?;
        let id = self.known.pages[page].id;
        let wanted: HashSet<_> = self
            .known
            .chapters
            .iter()
            .enumerate()
            .filter(|(_, chapter)| chapters.contains(&chapter.id))
            .map(|(index, _)| index)
            .collect();
        let found: Vec<_> = self
            .mentions()
            .filter(|(chapter, mention)| mention.page == Some(page) && wanted.contains(chapter))
            .collect();
        let sources: Vec<_> = found
            .iter()
            .take(MOST_PASSAGES)
            .filter_map(|(chapter, mention)| {
                let document_id = self.known.chapters[*chapter].id;
                let mut all = manifest.chapters.iter();
                let revision = all
                    .find(|chapter| chapter.document_id == document_id)?
                    .latest()?;
                Some(SourceRef {
                    document_id,
                    revision_id: revision.id,
                    revision_sha256: revision.sha256.clone(),
                    block_id: mention.block,
                    byte_range: mention.at,
                })
            })
            .collect();
        let texts = storyline::passage_texts(project, &sources)?;
        let passages = sources.into_iter().zip(texts);
        let story = self.story(project)?;
        let told: HashMap<_, _> = self
            .known
            .told
            .iter()
            .filter(|told| told.page == page && wanted.contains(&told.chapter))
            .map(|told| (told.event, told.takes_part))
            .collect();
        let events = story.events.iter().filter_map(|event| {
            let takes_part = *told.get(&event.id)?;
            Some(ToldAt {
                title: event.title.clone(),
                source: event.evidence.first()?.clone(),
                state: event.state,
                recalled: story
                    .moments
                    .get(&event.id)
                    .is_some_and(|moment| moment.recalled),
                takes_part,
            })
        });
        debug_assert!(self.name(id).is_some());
        Ok(Evidence {
            mentions: found.len(),
            passages: passages
                .filter_map(|(source, text)| {
                    Some(NamedAt {
                        source,
                        text: text?,
                    })
                })
                .collect(),
            events: events.collect(),
        })
    }
}

/// What a page is at a point of the book.
#[derive(Debug, Serialize)]
struct BoundedPage<'a> {
    id: Uuid,
    name: &'a str,
    kind: &'a str,
    aliases: Vec<&'a str>,
}

#[derive(Debug, Serialize)]
struct Sheet<'a> {
    #[serde(flatten)]
    sheet: PageSheet,
    strip: Vec<Cell>,
    /// Only for a reading that stops before the end. Nothing else of the page may be shown then.
    #[serde(skip_serializing_if = "Option::is_none")]
    bounded: Option<BoundedPage<'a>>,
}

impl Editor {
    fn outline_of(&self, project: &Project) -> Result<Arc<Known>> {
        Known::read(&project.whole(), &self.mentions)
    }

    pub(crate) fn bible_outline(
        &self,
        project: &Project,
        here: Option<Uuid>,
        until: Option<Boundary>,
    ) -> Result<serde_json::Value> {
        let known = self.outline_of(project)?;
        let limit = until.map(|until| known.limit(until));
        let Ok(limit) = limit.map_or(Ok(None), |limit| limit.map(Some).ok_or(())) else {
            return Ok(serde_json::to_value(Answer::<Outline<'_>>::NoBoundary)?);
        };
        let reading = Reading::new(&known, limit);
        let outline = reading.outline(&project.whole(), here)?;
        Ok(serde_json::to_value(Answer::Found(outline))?)
    }

    pub(crate) fn page_sheet(
        &self,
        project: &Project,
        id: Uuid,
        until: Option<Boundary>,
    ) -> Result<serde_json::Value> {
        let known = self.outline_of(project)?;
        let Some(until) = until else {
            // One that joined another page can still be read, and no name leads to it.
            let strip = known.places.get(&id).map(|page| {
                let cells = &Reading::new(&known, None).cells[*page];
                cells.values().copied().collect()
            });
            return Ok(serde_json::to_value(Sheet {
                sheet: sheet::page(project, id)?,
                strip: strip.unwrap_or_default(),
                bounded: None,
            })?);
        };
        let whole = project.whole();
        let Some(limit) = known.limit(until) else {
            return Ok(serde_json::to_value(Answer::<()>::NoBoundary)?);
        };
        let reading = Reading::new(&known, Some(limit));
        let Some((page, name)) = known
            .places
            .get(&id)
            .and_then(|page| Some((*page, reading.shown[*page]?)))
        else {
            return Ok(serde_json::to_value(Answer::<()>::Withheld)?);
        };
        let story = reading.story(&whole)?;
        let ranks = whole.story_ranks(&whole.manifest()?);
        let over = reading.over(&whole, id)?;
        Ok(serde_json::to_value(Answer::Found(Sheet {
            sheet: sheet::page_of(&story, &ranks, &over, id, None),
            strip: reading.cells[page].values().copied().collect(),
            bounded: Some(BoundedPage {
                id,
                name,
                kind: &known.pages[page].kind,
                aliases: reading.aliases(page),
            }),
        }))?)
    }

    pub(crate) fn page_mentions(
        &self,
        project: &Project,
        id: Uuid,
        chapters: &[Uuid],
        until: Option<Boundary>,
    ) -> Result<serde_json::Value> {
        let known = self.outline_of(project)?;
        let limit = match until.map(|until| known.limit(until)) {
            Some(None) => return Ok(serde_json::to_value(Answer::<()>::NoBoundary)?),
            limit => limit.flatten(),
        };
        let reading = Reading::new(&known, limit);
        let page = known
            .places
            .get(&id)
            .filter(|page| reading.shown[**page].is_some());
        let Some(page) = page else {
            return Ok(serde_json::to_value(Answer::<()>::Withheld)?);
        };
        let evidence = reading.evidence(&project.whole(), *page, chapters)?;
        Ok(serde_json::to_value(Answer::Found(evidence))?)
    }
}

// The words of a card ---------------------------------------------------------------------------------

/// A paragraph without the marks of its Markdown.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['[', '*', '_', '`', '\n', '\r']) {
        plain.push_str(&rest[..at]);
        let mark = rest[at..].chars().next().unwrap_or(' ');
        rest = &rest[at + mark.len_utf8()..];
        match mark {
            '\n' | '\r' => plain.push(' '),
            // `[[Name|words]]` and `[words](address)` read as their words.
            '[' => {
                let inner = rest.trim_start_matches('[');
                let Some(end) = inner.find(']') else {
                    continue;
                };
                let words = &inner[..end];
                plain.push_str(words.rsplit('|').next().unwrap_or(words));
                rest = inner[end..].trim_start_matches(']');
                if let Some(address) = rest.strip_prefix('(')
                    && let Some(close) = address.find(')')
                {
                    rest = &address[close + 1..];
                }
            }
            _ => {}
        }
    }
    plain.push_str(rest);
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn upper(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|ch| ch.to_uppercase().collect::<String>());
    first.unwrap_or_default() + chars.as_str()
}

/// The text as it is when it is short enough, or cut after a whole word.
fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let end = text
        .char_indices()
        .nth(most)
        .map_or(text.len(), |(at, _)| at);
    let kept = text[..end]
        .rsplit_once(char::is_whitespace)
        .map_or(&text[..end], |(kept, _)| kept);
    format!(
        "{}…",
        kept.trim_end_matches(|ch: char| !ch.is_alphanumeric() && !")»”\"".contains(ch))
    )
}

/// Where the sentences of a text end. The dot of "M." or of an initial ends none.
fn sentence_ends(text: &str) -> Vec<usize> {
    let mut ends = Vec::new();
    for (at, mark) in text.char_indices().filter(|(_, ch)| ".!?…".contains(*ch)) {
        let after = &text[at + mark.len_utf8()..];
        let closing: usize = after
            .chars()
            .take_while(|ch| ".!?…»”\")\u{a0}\u{202f}".contains(*ch))
            .map(char::len_utf8)
            .sum();
        let follows = &after[closing..];
        let word = text[..at]
            .rsplit(|ch: char| !ch.is_alphanumeric())
            .next()
            .unwrap_or("");
        let is_short = mark == '.'
            && word.chars().count() <= 3
            && word.chars().next().is_some_and(char::is_uppercase);
        if follows.is_empty() || follows.starts_with(char::is_whitespace) && !is_short {
            ends.push(at + mark.len_utf8() + closing);
        }
    }
    ends.dedup();
    ends
}

/// As many whole sentences as there is room for, or the beginning of the first one.
fn whole_sentences(text: &str, most: usize) -> String {
    let fits = |end: &&usize| text[..**end].chars().count() <= most;
    let ends = sentence_ends(text);
    match ends.iter().rev().find(fits) {
        Some(end) => text[..*end].trim().to_owned(),
        None => cut(text, most),
    }
}

/// What a first sentence says its subject is: "Nora is a surgeon." gives "A surgeon".
fn identity(text: &str, names: &[&str]) -> String {
    const BE: [&str; 12] = [
        " est ", " était ", " sont ", " is ", " was ", " are ", " es ", " era ", " son ", " ist ",
        " è ", " é ",
    ];
    let first = sentence_ends(text)
        .first()
        .map_or(text, |end| &text[..*end])
        .trim();
    let is_named = |subject: &str| {
        let words = mentions::words_of(subject);
        names.iter().any(|name| {
            let name = mentions::words_of(name);
            !name.is_empty() && words.windows(name.len()).any(|part| part == name)
        })
    };
    let rest = BE
        .iter()
        .filter_map(|be| first.split_once(be))
        .filter(|(subject, _)| !subject.contains([',', ';', ':', '(']) && is_named(subject))
        .min_by_key(|(subject, _)| subject.len())
        .map(|(_, rest)| upper(rest));
    let line = rest.unwrap_or_else(|| first.to_owned());
    line.trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_the_page_is() {
        let text = "Andrew Stuart est un ingénieur, membre du Reform-Club. Il parie.";
        assert_eq!(
            identity(text, &["Andrew Stuart"]),
            "Un ingénieur, membre du Reform-Club"
        );
        assert_eq!(
            identity("Dr. Nora Vale is a surgeon. She leaves.", &["Nora Vale"]),
            "A surgeon"
        );
        // The sentence speaks of something else first.
        let other = "Le port est vide quand Nora arrive.";
        assert_eq!(identity(other, &["Nora"]), other.trim_end_matches('.'));
    }

    #[test]
    fn a_card_never_stops_inside_a_word() {
        let text =
            "M. Fogg vit à Londres. Il joue au whist au Reform-Club tous les jours de l’année.";
        assert_eq!(whole_sentences(text, 40), "M. Fogg vit à Londres.");
        assert_eq!(whole_sentences(text, 12), "M. Fogg vit…");
        assert_eq!(whole_sentences(text, 200), text);
        assert_eq!(cut("Un pont, large", 9), "Un pont…");
    }

    #[test]
    fn markdown_reads_as_its_words() {
        assert_eq!(
            plain("**Nora** suit [[Élie Roux|Élie]] au\n[port](x.md)."),
            "Nora suit Élie au port."
        );
    }
}
