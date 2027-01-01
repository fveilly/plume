//! A character sheet as a tool: how things stand for one page of the Story Bible at a point of
//! the story, and what happened to it before.
//!
//! What rests on rewritten words is left out, and the scenes no reading has seen since they changed
//! are named instead, so that the model reads those itself. Each fact is one short line, with the
//! chapter and scene that tell it.

use super::{Book, Outcome, SagaBook, Search, failed, fit, scene_at};
use crate::{
    analysis::{self, Articles, NewText},
    naming::PageNames,
    sheet::{self, Point, SheetEvent},
    storyline::{ChangeView, Effect, StorylineView, spaced},
};
use narrative_core::{ByteRange, SourceRef};
use narrative_project::{
    Entity, FrozenChapter, Manifest, Project,
    articles::{PartKind, carried},
    canon::EventState,
    knowledge::{Precision, Value},
    normalize_catalog_name,
};
use serde::Deserialize;
use serde_json::json;
use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};
use uuid::Uuid;

/// What stands leaves room for the events that led there.
const STANDING_BYTES: usize = 3_500;
const TRAITS_BYTES: usize = 2_000;
/// What the author wrote in place of a part of the page.
const TEXT_BYTES: usize = 3_000;
/// What the author wrote on the page, in characters.
const NOTES_CHARS: usize = 1_000;
const MAX_SUGGESTIONS: usize = 8;
/// More changed scenes than this are counted, the latest ones are named.
const MOST_CHANGED: usize = 8;
const MOST_PARAGRAPHS: usize = 12;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StateArgs {
    name: String,
    chapter: Option<usize>,
    scene: Option<usize>,
    limit: Option<usize>,
}

/// Reads `project`, which in a saga is one of its books. The story is that of every book. What
/// another book than the open one tells carries its number, and a book outside `books` is left
/// out.
pub(super) fn story_state(view: &Project, books: &[SagaBook], args: StateArgs) -> Outcome {
    let limit = Search {
        query: args.name.clone(),
        limit: args.limit,
    }
    .checked()?;
    let at = match (args.chapter, args.scene) {
        (Some(chapter), scene) => {
            let scene = scene.unwrap_or(1);
            scene_at(&whole(view), chapter, scene)?;
            Some((chapter, scene))
        }
        (None, Some(_)) => return Err("Give the chapter of the scene too.".into()),
        (None, None) => None,
    };
    let project = &view.whole();
    let bible = Bible::open(view, project)?;
    let subjects = &bible.subjects;
    let wanted = normalize_catalog_name(&args.name);
    let named = |fits: &dyn Fn(&str) -> bool| -> Vec<_> {
        subjects
            .iter()
            .filter(|subject| subject.metadata.all_names().any(fits))
            .collect()
    };
    let words = spaced(&args.name);
    let has_word = |name: &str, word: &str| spaced(name).contains(&format!(" {word} "));
    let mut found = named(&|name| normalize_catalog_name(name) == wanted);
    if found.is_empty() {
        // A surname alone will do while only one page has it. The answer gives the full name.
        found = named(&|name| words.split_whitespace().all(|word| has_word(name, word)));
    }
    let subject = match found.as_slice() {
        [subject] => *subject,
        [] => {
            let close: Vec<_> = named(&|name| {
                let mut words = words.split_whitespace();
                words.any(|word| word.chars().count() > 2 && has_word(name, word))
            })
            .into_iter()
            .take(MAX_SUGGESTIONS)
            .map(|subject| subject.metadata.name.as_str())
            .collect();
            let mut message = "The story bible has no page with this name.".to_owned();
            if !close.is_empty() {
                message.push_str(&format!(" Close names: {}.", close.join("; ")));
            }
            let names_it = |text: &str| spaced(text).contains(&words);
            let none = HashSet::new();
            if let Some(changed) = changed_scenes(project, books, &none, None, &names_it)? {
                message.push_str(&format!(
                    " Scenes not read for the story bible yet have it: {}.",
                    changed.scenes.join("; ")
                ));
            }
            return Err(message);
        }
        several => {
            let pages: Vec<_> = several
                .iter()
                .map(|subject| &subject.metadata)
                .map(|subject| format!("{} ({})", subject.name, subject.kind))
                .collect();
            return Err(format!(
                "Several pages fit this name: {}. Use a name that only one has.",
                pages.join("; ")
            ));
        }
    };
    let wanted = Wanted {
        before: at,
        latest: limit,
        later: 0,
        without_it: false,
    };
    Ok(state_of(&bible, books, subject.id, &wanted)?.value)
}

fn whole(project: &Project) -> Book<'_> {
    Book {
        project,
        reach: None,
    }
}

/// The Story Bible of a saga seen from one of its books, read once for all the pages and scenes
/// that need it.
pub(crate) struct Bible<'a> {
    view: &'a Project,
    project: &'a Project,
    pub(crate) subjects: Vec<Entity>,
    story: Arc<StorylineView>,
    names: Names,
    pub(crate) naming: PageNames,
    manifest: Manifest,
    ranks: HashMap<Uuid, usize>,
    scenes: Places,
    /// The scenes of each chapter with their places, in order.
    spans: HashMap<Uuid, Vec<(ByteRange, Place)>>,
    /// The last chapter of the open book of a saga.
    last: Option<Uuid>,
    articles: Articles<'a>,
    chapters: RefCell<HashMap<usize, Rc<FrozenChapter>>>,
    new: OnceCell<NewTexts>,
}

/// The scenes to read again, for any page.
struct NewTexts {
    texts: Vec<NewText>,
    /// Those whose words changed. The others only lost something they told.
    changed: HashSet<Uuid>,
}

impl<'a> Bible<'a> {
    /// `project` is the whole saga of `view`.
    pub(crate) fn open(view: &'a Project, project: &'a Project) -> Result<Self, String> {
        let subjects = project.catalog_entities(None).map_err(failed)?;
        let story = crate::storyline::read(project).map_err(failed)?;
        let mut names = story.names.clone();
        for subject in &subjects {
            names.insert(subject.id, subject.metadata.name.clone());
        }
        let scenes = places(project)?;
        let manifest = project.manifest().map_err(failed)?;
        let mut spans: HashMap<Uuid, Vec<_>> = HashMap::new();
        for entry in &manifest.chapters {
            for scene in entry.latest().into_iter().flat_map(|last| &last.scenes) {
                let told = (scene.byte_range, scenes[&scene.id]);
                spans.entry(entry.document_id).or_default().push(told);
            }
        }
        let last = match view.current_book() {
            Some(_) => view.manifest().map_err(failed)?.chapters.pop(),
            None => None,
        };
        Ok(Self {
            view,
            project,
            naming: PageNames::of(&subjects),
            subjects,
            story,
            names: Names(names),
            ranks: project.story_ranks(&manifest),
            manifest,
            scenes,
            spans,
            last: last.map(|last| last.document_id),
            articles: Articles::open(project).map_err(failed)?,
            chapters: RefCell::default(),
            new: OnceCell::new(),
        })
    }

    /// The numbers of a scene in its book.
    pub(crate) fn number(&self, scene: Uuid) -> Option<(usize, usize)> {
        let (_, chapter, scene) = self.scenes.get(&scene)?;
        Some((*chapter, *scene))
    }

    /// Whether the book still has the words of a passage.
    pub(crate) fn still_tells(&self, source: &SourceRef) -> bool {
        carried(&self.manifest, source).is_some()
    }

    /// A chapter of the open book, by number.
    fn chapter(&self, chapter: usize, scene: usize) -> Result<(Rc<FrozenChapter>, usize), String> {
        if let Some(known) = self.chapters.borrow().get(&chapter)
            && let Some(index) = scene.checked_sub(1)
            && index < known.revision().scenes.len()
        {
            return Ok((known.clone(), index));
        }
        let (frozen, index) = scene_at(&whole(self.view), chapter, scene)?;
        let frozen = Rc::new(frozen);
        // One chapter after the other: the last one is enough.
        let mut chapters = self.chapters.borrow_mut();
        chapters.clear();
        chapters.insert(chapter, frozen.clone());
        Ok((frozen, index))
    }

    /// The scenes that changed, with those of `lost`.
    fn new_texts(&self, lost: &HashSet<Uuid>) -> Result<Vec<&NewText>, String> {
        if self.new.get().is_none() {
            let events = self.story.events.iter();
            let gone = events.filter(|event| event.evidence.is_empty());
            let gone: HashSet<_> = gone.filter_map(|event| event.scene_id).collect();
            let none = HashSet::new();
            let texts = analysis::new_texts(self.project, &none).map_err(failed)?;
            let changed = texts.iter().map(|text| text.scene_id).collect();
            let texts = match gone.is_empty() {
                true => texts,
                false => analysis::new_texts(self.project, &gone).map_err(failed)?,
            };
            let _ = self.new.set(NewTexts { texts, changed });
        }
        let new = self.new.get().expect("the list was read");
        let texts = new
            .texts
            .iter()
            .filter(|text| new.changed.contains(&text.scene_id) || lost.contains(&text.scene_id));
        Ok(texts.collect())
    }
}

/// How things stand for one page.
pub(crate) struct State {
    pub(crate) value: serde_json::Value,
    /// What the book tells only after the point, in the order of the story.
    pub(crate) later: Vec<String>,
    /// Where the book tells each line that rests on one passage.
    pub(crate) sources: HashMap<String, SourceRef>,
}

/// What to say of a page.
pub(crate) struct Wanted {
    /// The numbers of a chapter and a scene in the open book. None for its end.
    pub(crate) before: Option<(usize, usize)>,
    /// How many events before that point to give, and how many after it. A tool of the model asks
    /// for none after it.
    pub(crate) latest: usize,
    pub(crate) later: usize,
    /// Leaves out what only that scene tells, to compare the scene with the rest of the book.
    pub(crate) without_it: bool,
}

/// The state of a page just before a scene, or at the end of the open book.
pub(crate) fn state_of(
    bible: &Bible<'_>,
    books: &[SagaBook],
    subject: Uuid,
    wanted: &Wanted,
) -> Result<State, String> {
    let Wanted {
        before,
        latest: limit,
        later,
        without_it,
    } = *wanted;
    let at = before
        .map(|(chapter, scene)| bible.chapter(chapter, scene))
        .transpose()?;
    let subject = bible
        .subjects
        .iter()
        .find(|known| known.id == subject)
        .ok_or("The story bible has no such page.")?;
    let mut sources = HashMap::new();

    let point = match (&at, bible.last) {
        (Some((chapter, index)), _) => Point::Opening(chapter, &chapter.revision().scenes[*index]),
        (None, Some(last)) => Point::Close(last),
        (None, None) => Point::End,
    };
    let end = match point {
        Point::Opening(chapter, scene) => {
            Some((chapter.chapter().document_id, scene.byte_range.start))
        }
        Point::Close(last) => Some((last, usize::MAX)),
        Point::End => None,
    };
    let own = at
        .as_ref()
        .filter(|_| without_it)
        .map(|(chapter, index)| (chapter, &chapter.revision().scenes[*index]));
    let is_own = |source: &SourceRef| {
        own.is_some_and(|(chapter, scene)| {
            source.document_id == chapter.chapter().document_id
                && source.byte_range.start >= scene.byte_range.start
                && source.byte_range.start < scene.byte_range.end
        })
    };
    let (names, scenes, spans, ranks) = (&bible.names, &bible.scenes, &bible.spans, &bible.ranks);
    let sheet = {
        let over = bible.articles.over(subject.id).map_err(failed)?;
        let own = own.map(|(_, scene)| scene.id);
        sheet::until_in(&bible.story, ranks, &over, subject.id, point, own)
    };
    let told_at = |source: &SourceRef| {
        let start = source.byte_range.start;
        let told = spans.get(&source.document_id)?.iter();
        told.rev()
            .find(|(span, _)| span.start <= start)
            .map(|(_, place)| *place)
    };
    let place_of = |id: &Uuid| {
        let events = sheet.story.events.iter();
        let scene = events
            .filter(|event| event.id == *id)
            .find_map(|event| event.scene_id)?;
        scenes.get(&scene)
    };
    let number = |event: &Uuid| match place_of(event) {
        Some((Some(book), ..)) => {
            let index = books.iter().position(|known| known.id == *book)?;
            Some((!books[index].open).then_some(index + 1))
        }
        // An event without a scene is told by no book in particular.
        _ => Some(None),
    };
    let events: HashMap<_, _> = sheet
        .story
        .events
        .iter()
        .map(|event| (event.id, event))
        .collect();
    let place = |id: &Uuid| {
        let scene = events.get(id).and_then(|event| event.scene_id);
        let place = scene.and_then(|scene| scenes.get(&scene))?;
        Some(written(place, number(id).flatten()))
    };
    let with_place = |line: String, place: Option<String>| match place {
        Some(place) => format!("{line} ({place})"),
        None => line,
    };

    let id = subject.id;
    // Someone was born where they were born, whatever the point of the story.
    let known: Vec<_> = sheet
        .story
        .traits
        .iter()
        .filter(|row| row.subject_id == id)
        .filter_map(|row| {
            let line = format!("{}: {}", row.kind.predicate(), row.text);
            let Some(source) = &row.source else {
                // Without its words in the book, only what the author says still counts.
                return row
                    .quote
                    .is_none()
                    .then(|| with_place(line, Some("the author".into())));
            };
            let mut passages = std::iter::once(source).chain(row.also.iter().map(|(also, _)| also));
            let source = passages.find(|source| !is_own(source))?;
            let told @ (own, ..) = told_at(source)?;
            let book = match own {
                Some(own) => {
                    let index = books.iter().position(|known| known.id == own)?;
                    (!books[index].open).then_some(index + 1)
                }
                None => None,
            };
            let line = with_place(line, Some(written(&told, book)));
            sources.insert(line.clone(), source.clone());
            Some(line)
        })
        .collect();
    let known_total = known.len();
    let mut bytes = 0;
    let traits: Vec<_> = known
        .into_iter()
        .take_while(|line| {
            bytes += line.len() + 3;
            bytes <= TRAITS_BYTES
        })
        .collect();
    let article = bible.articles.told(id).map_err(failed)?;
    let mut parts: Vec<_> = Vec::new();
    for (place, part) in article
        .iter()
        .flat_map(|article| &article.parts)
        .filter(|part| part.written)
        .enumerate()
    {
        let mut is_told = end.is_none();
        let mut said = Vec::new();
        for sentence in &part.sentences {
            // What a later passage tells, or a book the model cannot open, stays out. Words of
            // the author go with the sentence before them.
            if !sentence.sources.is_empty() {
                is_told = sentence.sources.iter().all(|source| {
                    let at = |(document, start): (Uuid, usize)| (ranks.get(&document), start);
                    let is_before = end.is_none_or(|end| {
                        at((source.document_id, source.byte_range.start)) < at(end)
                    });
                    let own = told_at(source).and_then(|(own, ..)| own);
                    is_before && own.is_none_or(|own| books.iter().any(|book| book.id == own))
                });
            }
            if is_told {
                said.push(sentence.text.as_str());
            }
        }
        if said.is_empty() {
            continue;
        }
        let about = part.about.map(|about| names.of(about));
        let row = match part.title.as_deref().or(about) {
            Some(title) => format!("{title}: {}", said.join(" ")),
            None => said.join(" "),
        };
        parts.push((place, part.kind, row));
    }
    // The latest history matters more than its beginning, and who it is more than both.
    parts.sort_by_key(|(place, kind, _)| match kind {
        PartKind::Lead => (0, 0),
        PartKind::Relation => (1, *place as i64),
        PartKind::History => (2, -(*place as i64)),
    });
    let parts_total = parts.len();
    let mut bytes = 0;
    parts.retain(|(.., row)| {
        bytes += row.len();
        bytes <= TEXT_BYTES
    });
    parts.sort_by_key(|(place, ..)| *place);
    let text: Vec<_> = parts.into_iter().map(|(.., row)| row).collect();
    let notes = subject.body().map_err(failed)?.trim();
    let mut standing: Vec<_> = sheet
        .standing
        .iter()
        .filter(|row| number(&row.since).is_some())
        .collect();
    // A long list of beliefs must not push out where someone is.
    standing.sort_by_key(|row| match row.change.believed_by {
        Some(_) => 2,
        None => u8::from(row.change.predicate == "knowledge"),
    });
    let total = standing.len();
    let mut rows = Vec::new();
    let mut bytes = 0;
    for row in standing {
        let change = &row.change;
        let of = if change.subject_id == id {
            String::new()
        } else {
            format!(" of {}", names.of(change.subject_id))
        };
        let believed = if change.believed_by.is_some() {
            " [only believed]"
        } else {
            ""
        };
        let line = format!(
            "{}{of}: {}{believed}",
            what(change),
            names.value(&change.value)
        );
        let line = with_place(line, place(&row.since));
        let told = events
            .get(&row.since)
            .and_then(|event| event.evidence.first());
        if let Some(source) = told {
            sources.insert(line.clone(), source.clone());
        }
        bytes += line.len() + 3;
        if bytes > STANDING_BYTES {
            break;
        }
        rows.push(line);
    }
    let mut happened: Vec<_> = sheet
        .events
        .iter()
        .rev()
        // Nobody knows whether an event still happens once its words were rewritten.
        .filter(|event| number(&event.id).is_some() && !events[&event.id].evidence.is_empty())
        .collect();
    // A plan that nothing dates is not the latest thing that happened.
    happened.sort_by_key(|event| !event.placed);
    let earlier = happened.len().saturating_sub(limit);
    let mut line_of = |event: &SheetEvent| {
        let known = events[&event.id];
        let mut row = known.title.clone();
        let others: Vec<_> = known
            .participants
            .iter()
            .filter(|other| **other != id)
            .map(|other| names.of(*other))
            // The title often names them.
            .filter(|name| !row.contains(name))
            .collect();
        if !others.is_empty() {
            row.push_str(&format!(" [with {}]", others.join(", ")));
        }
        match event.state {
            EventState::Occurred => {}
            EventState::Planned => row.push_str(" [planned]"),
            EventState::Uncertain => row.push_str(" [uncertain]"),
        }
        if !event.placed {
            row.push_str(" [time unknown]");
        }
        if event.recalled {
            row.push_str(" [only recalled here]");
        }
        let changes: Vec<_> = event
            .changes
            .iter()
            .map(|change| names.change(change))
            .collect();
        if !changes.is_empty() {
            row.push_str(&format!(" -> {}", changes.join("; ")));
        }
        let row = with_place(row, place(&event.id));
        if let Some(source) = known.evidence.first() {
            sources.insert(row.clone(), source.clone());
        }
        row
    };
    let latest = happened
        .into_iter()
        .take(limit)
        .map(|event| json!(line_of(event)))
        .collect();
    // An event that is only recalled comes later when the book has not spoken of it yet.
    let is_unread = |event: &SheetEvent| {
        let source = events[&event.id].evidence.first();
        let at = |(document, start): (Uuid, usize)| (ranks.get(&document).copied(), start);
        source.zip(end).is_some_and(|(source, end)| {
            at((source.document_id, source.byte_range.start)) >= at(end)
        })
    };
    let mut to_come: Vec<_> = sheet
        .later
        .iter()
        .filter(|event| event.state == EventState::Occurred && number(&event.id).is_some())
        .filter(|event| !events[&event.id].evidence.is_empty())
        .filter(|event| (event.placed && !event.recalled) || is_unread(event))
        .enumerate()
        .collect();
    // What changes something tells best that it is not so yet.
    to_come.sort_by_key(|(_, event)| event.changes.is_empty());
    to_come.truncate(later);
    to_come.sort_by_key(|(order, _)| *order);
    let to_come: Vec<_> = to_come
        .into_iter()
        .map(|(_, event)| line_of(event))
        .collect();
    let mut base = json!({
        "name": subject.metadata.name,
        "kind": subject.metadata.kind,
        "traits_omitted": known_total - traits.len(),
        "traits": traits,
        "as_of": match before {
            Some((chapter, scene)) => format!("the opening of chapter {chapter}, scene {scene}"),
            None => "the end of the book".to_owned(),
        },
        "standing_omitted": total - rows.len(),
        "standing": rows,
    });
    if !text.is_empty() {
        base["author_text_omitted"] = json!(parts_total - text.len());
        base["author_text"] = json!(text);
    }
    let own_names = bible.naming.page(subject.id);
    let names_it = |text: &str| own_names.is_in(&spaced(text));
    let is_told_by_then = |place: (Uuid, usize)| {
        let at = |(document, start): (Uuid, usize)| (ranks.get(&document).copied(), start);
        end.is_none_or(|end| at(place) < at(end))
    };
    // Where this page lost something it was told in, though the scene may not name it any more.
    let lost: HashSet<_> = sheet
        .events
        .iter()
        .map(|event| events[&event.id])
        .filter(|event| event.evidence.is_empty())
        .filter_map(|event| event.scene_id)
        .collect();
    let until: Option<&dyn Fn((Uuid, usize)) -> bool> = match later {
        0 => Some(&is_told_by_then),
        _ => None,
    };
    let new = bible.new_texts(&lost)?;
    if let Some(changed) = among(new, scenes, books, &lost, until, &names_it) {
        base["changed_scenes"] = json!({
            "scenes": changed.scenes,
            "omitted": changed.omitted,
            "note": "They changed after the story bible last read them, so what they now say of this page is missing here. Read them before you rely on this.",
        });
    }
    if !subject.metadata.aliases.is_empty() {
        base["other_names"] = json!(subject.metadata.aliases);
    }
    if !notes.is_empty() {
        base["author_notes"] = json!(notes.chars().take(NOTES_CHARS).collect::<String>());
        if notes.chars().count() > NOTES_CHARS {
            base["author_notes_cut"] = json!(true);
        }
    }
    let mut value = fit("latest_events", latest, base)?;
    value["omitted"] = json!(value["omitted"].as_u64().unwrap_or(0) + earlier as u64);
    Ok(State {
        value,
        later: to_come,
        sources,
    })
}

/// The book, chapter and scene of each scene, by its id. Chapters start from one in each book.
type Places = HashMap<Uuid, Place>;
type Place = (Option<Uuid>, usize, usize);

fn places(project: &Project) -> Result<Places, String> {
    let mut scenes = HashMap::new();
    let (mut book, mut chapter) = (None, 0);
    for entry in &project.manifest().map_err(failed)?.chapters {
        let own = project.book_named(&entry.file_name).map(|book| book.id);
        chapter = if own == book { chapter + 1 } else { 1 };
        book = own;
        let latest = entry.latest().into_iter();
        for (scene, found) in latest.flat_map(|revision| &revision.scenes).enumerate() {
            scenes.insert(found.id, (book, chapter, scene + 1));
        }
    }
    Ok(scenes)
}

/// "12.1" is the first scene of chapter 12. `book` is the number of another book than the open
/// one.
fn written((_, chapter, scene): &(Option<Uuid>, usize, usize), book: Option<usize>) -> String {
    match book {
        Some(book) => format!("book {book}, {chapter}.{scene}"),
        None => format!("{chapter}.{scene}"),
    }
}

/// Scenes that changed since they were read for the Story Bible.
pub(super) struct Changed {
    pub scenes: Vec<String>,
    pub omitted: usize,
}

/// The changed scenes whose text fits, or that are among `lost`, and whose place comes `before`
/// the point of the story that was asked about. The latest of them when they are many.
pub(super) fn changed_scenes(
    project: &Project,
    books: &[SagaBook],
    lost: &HashSet<Uuid>,
    before: Option<&dyn Fn((Uuid, usize)) -> bool>,
    fits: &dyn Fn(&str) -> bool,
) -> Result<Option<Changed>, String> {
    let new = analysis::new_texts(project, lost).map_err(failed)?;
    if new.is_empty() {
        return Ok(None);
    }
    let new = new.iter().collect();
    Ok(among(new, &places(project)?, books, lost, before, fits))
}

/// Those of the scenes to read again that matter here.
fn among(
    new: Vec<&NewText>,
    places: &Places,
    books: &[SagaBook],
    lost: &HashSet<Uuid>,
    before: Option<&dyn Fn((Uuid, usize)) -> bool>,
    fits: &dyn Fn(&str) -> bool,
) -> Option<Changed> {
    let mut scenes = Vec::new();
    for item in new {
        let is_before = before.is_none_or(|before| before((item.document_id, item.start)));
        if !is_before || !lost.contains(&item.scene_id) && !fits(&item.text) {
            continue;
        }
        let Some(place) = places.get(&item.scene_id) else {
            continue;
        };
        let book = match place.0 {
            Some(own) => match books.iter().position(|known| known.id == own) {
                Some(index) => (!books[index].open).then_some(index + 1),
                // The model cannot open this book.
                None => continue,
            },
            None => None,
        };
        let mut line = written(place, book);
        if (1..=MOST_PARAGRAPHS).contains(&item.paragraphs.len()) {
            let numbers: Vec<_> = item.paragraphs.iter().map(usize::to_string).collect();
            line.push_str(&format!(", paragraph {}", numbers.join(", ")));
        }
        scenes.push(line);
    }
    let omitted = scenes.len().saturating_sub(MOST_CHANGED);
    scenes.drain(..omitted);
    (!scenes.is_empty()).then_some(Changed { scenes, omitted })
}

fn what(change: &ChangeView) -> String {
    match &change.argument_key {
        Some(argument) if !matches!(&change.value, Value::Text { text } if text == argument) => {
            format!("{} ({argument})", change.predicate)
        }
        _ => change.predicate.clone(),
    }
}

pub(super) struct Names(pub(super) BTreeMap<Uuid, String>);

impl Names {
    pub(super) fn of(&self, id: Uuid) -> &str {
        self.0.get(&id).map_or("unnamed", String::as_str)
    }

    pub(super) fn value(&self, value: &Value) -> String {
        match value {
            Value::Text { text } => text.clone(),
            Value::Quantity {
                amount,
                unit,
                precision,
            } => {
                let about = match precision {
                    Precision::Exact => "",
                    Precision::Approximate => "about ",
                };
                format!("{about}{amount} {unit}").trim_end().to_owned()
            }
            Value::Entity { entity } => self.of(entity.entity_id).to_owned(),
            Value::Boolean { value } => value.to_string(),
            Value::Unknown | Value::NotYetObserved => "unknown".into(),
            Value::NotApplicable => "not applicable".into(),
            Value::Unbounded => "unbounded".into(),
        }
    }

    fn change(&self, change: &ChangeView) -> String {
        let believed = change.believed_by.map_or_else(String::new, |holder| {
            format!("{} believes: ", self.of(holder))
        });
        let effect = match change.effect {
            Effect::Sets => "",
            Effect::Ends => " no longer",
            Effect::Unsure => " perhaps",
        };
        format!(
            "{believed}{} · {}{effect}: {}",
            self.of(change.subject_id),
            what(change),
            self.value(&change.value)
        )
    }
}
