//! Takes books that are projects of their own into an open project.
//!
//! The books are only read. Everything new is first written to a folder apart, then moved into
//! place under a journal that can take all of it back. The records of the open project stay as
//! they are. When a page of a book becomes one with a page that is already there, the copied
//! records that name it are written with the page that stays, and every copied record that pins
//! such a record by its digest follows.

use crate::{
    AnalysisReview, Book, CONFIG, CatalogRevision, Chapter, Error, MANIFEST, Project, Result,
    SNAPSHOTS,
    analysis::ANALYSIS,
    articles::ARTICLES,
    book, check_metadata_size,
    images::{self, IMAGES},
    name_key,
    readings::READINGS,
    storage::{self, MAX_METADATA_BYTES, MAX_SOURCE_BYTES, at},
    write_json,
};
use narrative_core::{ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
    time::SystemTime,
};
use uuid::Uuid;

/// Where the files of an import wait until all of them are ready.
const STAGING: &str = ".narrative/import";
/// Lists the files an import puts in place. While it exists, the import can be taken back.
const JOURNAL: &str = ".narrative/pending-import.json";
/// The files that an import may replace. Everything else it writes is new.
const REPLACED: [&str; 13] = [
    images::LIST,
    crate::notebook::SHELVES,
    crate::bible_view::BIBLE_VIEW,
    "bible/catalog.json",
    "bible/decisions/index.json",
    "bible/knowledge.json",
    "bible/knowledge-reviews.json",
    "bible/analysis-review.json",
    ".narrative/analysis/names.json",
    ".narrative/analysis/places.json",
    ".narrative/analysis/traits.json",
    ".narrative/patch-locks.json",
    CONFIG,
];
const SUMMARIES: &str = ".narrative/summaries";
/// Files named after the text or the scene they belong to, which an import does not change.
const BY_CONTENT: [&str; 4] = [SNAPSHOTS, ANALYSIS, SUMMARIES, crate::checks::DISMISSALS];
const RULES: [&str; 2] = ["BOOK.md", "STYLE.md"];
/// How many kinds of records are counted before and after an import.
const COUNTS: usize = 10;
/// What a project holds at its root.
const KNOWN: [&str; 7] = [
    "manuscript",
    "translations",
    ".narrative",
    "bible",
    "BOOK.md",
    "STYLE.md",
    CONFIG,
];

#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("“{0}” is in the saga already, or was made from a copy of one of its books")]
    Copy(String),
    #[error("“{0}” has an unfinished change; open it in Plume first, then try again")]
    Unfinished(String),
    #[error("“{0}” is written in another language than the first book")]
    Language(String),
    #[error("“{0}” separates its scenes in another way than the first book")]
    Separator(String),
    #[error("“{0}” changed while it was read; try again")]
    Changed(String),
    #[error("say for each page left open whether it is about the same person or thing")]
    OpenQuestions,
    #[error("two pages of one book cannot become the same page")]
    SameBook,
    #[error("adding books was interrupted; close the project and open it again")]
    Interrupted,
}

/// A book to take into the open project, or the books of another saga.
#[derive(Clone)]
pub struct MergeSource {
    pub project: Project,
    pub title: String,
}

/// For a page of a later book, the earlier page about the same subject, or none.
pub type PageAnswers = BTreeMap<Uuid, Option<Uuid>>;

#[derive(Debug, Serialize)]
pub struct MergePlan {
    pub books: Vec<MergedBook>,
    /// The pages that could be about someone or something of an earlier book.
    pub questions: Vec<PageQuestion>,
    /// Every page, for the author who knows that two of them are about one subject.
    pub pages: Vec<PlannedPage>,
}

#[derive(Debug, Serialize)]
pub struct PlannedPage {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub book: Uuid,
}

#[derive(Debug, Serialize)]
pub struct MergedBook {
    pub id: Uuid,
    pub title: String,
    pub chapters: usize,
    /// The titles in a source that is a saga already.
    pub books: Vec<String>,
    /// Translations stay with the book they were made in.
    pub translated: bool,
    /// Files and folders beside the book that Plume does not know.
    pub others: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PageQuestion {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub book: Uuid,
    pub choices: Vec<EarlierChoice>,
    pub answer: PageAnswer,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageAnswer {
    /// Several pages could be meant, and only the author knows.
    Open,
    Same {
        id: Uuid,
    },
    Different,
}

#[derive(Debug, Serialize)]
pub struct EarlierChoice {
    pub id: Uuid,
    pub name: String,
    pub books: Vec<Uuid>,
}

/// The IDs and digests that change when records move to the saga.
#[derive(Default)]
pub(crate) struct Relabel {
    pub ids: HashMap<Uuid, Uuid>,
    pub hashes: HashMap<ContentHash, ContentHash>,
    /// The current revisions of joined pages, by ID. Two pages can say the same byte for byte,
    /// so the digest alone does not tell which page a record pins.
    pub pages: HashMap<Uuid, (ContentHash, CatalogRevision)>,
}

impl Relabel {
    /// The text with every known ID and digest replaced. The rest stays byte for byte.
    pub fn text(&self, text: &str) -> String {
        let parts: Vec<_> = tokens(text).collect();
        let mut pinned = HashMap::new();
        if !self.pages.is_empty() {
            for (index, (part, _)) in parts.iter().enumerate() {
                let Some((old, new)) = uuid(part).and_then(|id| self.pages.get(&id)) else {
                    continue;
                };
                // `"id": "…", "sha256": "…"`, in either order.
                let places = [index.checked_add(4), index.checked_sub(4)];
                let hash = places.into_iter().flatten().find(|place| {
                    parts
                        .get(*place)
                        .is_some_and(|(part, _)| *part == old.as_str())
                });
                if let Some(hash) = hash {
                    pinned.insert(index, new.id.to_string());
                    pinned.insert(hash, new.sha256.as_str().to_owned());
                }
            }
        }
        let mut out = String::with_capacity(text.len());
        for (index, (part, is_token)) in parts.into_iter().enumerate() {
            let id = || Some(self.ids.get(&uuid(part)?)?.to_string());
            let hash = || {
                let hash = part.parse::<ContentHash>().ok()?;
                Some(self.hashes.get(&hash)?.as_str().to_owned())
            };
            let new = pinned
                .remove(&index)
                .or_else(|| is_token.then(|| id().or_else(hash)).flatten());
            match new {
                Some(new) => out.push_str(&new),
                None => out.push_str(part),
            }
        }
        out
    }

    pub fn item<T: Serialize + DeserializeOwned>(&self, item: &T) -> Result<T> {
        Ok(serde_json::from_str(
            &self.text(&serde_json::to_string(item)?),
        )?)
    }

    /// Learns the new digests of texts that may pin each other. A text pins only texts that
    /// existed before it, so there is always one whose pins are settled.
    pub fn rehash(&mut self, texts: &[(Uuid, String, ContentHash)]) -> Result<()> {
        let places: HashMap<Uuid, usize> = texts
            .iter()
            .enumerate()
            .map(|(index, (id, ..))| (*id, index))
            .collect();
        let mut waiting = vec![0; texts.len()];
        let mut pinned_by = vec![Vec::new(); texts.len()];
        for (index, (_, text, _)) in texts.iter().enumerate() {
            let pins: HashSet<usize> = tokens(text)
                .filter(|(_, is_token)| *is_token)
                .filter_map(|(part, _)| places.get(&uuid(part)?).copied())
                .filter(|other| *other != index)
                .collect();
            waiting[index] = pins.len();
            for other in pins {
                pinned_by[other].push(index);
            }
        }
        let mut ready: Vec<_> = (0..texts.len())
            .filter(|index| waiting[*index] == 0)
            .collect();
        let mut settled = 0;
        while let Some(index) = ready.pop() {
            settled += 1;
            let (_, text, old) = &texts[index];
            let new = ContentHash::of(self.text(text).as_bytes());
            if new != *old {
                self.hashes.insert(old.clone(), new);
            }
            for other in &pinned_by[index] {
                waiting[*other] -= 1;
                if waiting[*other] == 0 {
                    ready.push(*other);
                }
            }
        }
        if settled == texts.len() {
            Ok(())
        } else {
            Err(Error::InvalidBooks)
        }
    }
}

fn uuid(part: &str) -> Option<Uuid> {
    (part.len() == 36).then(|| part.parse().ok()).flatten()
}

/// Splits a text into what an ID or a digest can be made of and what lies between.
fn tokens(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let is_part = |c: char| c.is_ascii_hexdigit() || c == '-';
    let mut rest = text;
    std::iter::from_fn(move || {
        let inside = is_part(rest.chars().next()?);
        let end = rest.find(|c| is_part(c) != inside).unwrap_or(rest.len());
        let (part, after) = rest.split_at(end);
        rest = after;
        Some((part, inside))
    })
}

/// Someone or something, with its page in each source that has one.
struct Subject {
    kind: String,
    names: HashSet<String>,
    /// The latest title, by which a later page can know it.
    title: String,
    name: String,
    pages: Vec<(usize, Uuid)>,
}

struct Matches {
    pages: Vec<PlannedPage>,
    subjects: Vec<Subject>,
    questions: Vec<PageQuestion>,
}

/// Finds the pages about one subject. A page that has the title of a single earlier page of its
/// kind is taken for it until the author says otherwise.
fn compare(sources: &[MergeSource], answers: &PageAnswers) -> Result<Matches> {
    let id_of = |source: usize| sources[source].project.config.project_id;
    let mut subjects: Vec<Subject> = Vec::new();
    let mut questions = Vec::new();
    let mut pages = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let entities = source.project.catalog_entities(None)?;
        let place = |id: Uuid| {
            subjects
                .iter()
                .position(|subject| subject.pages.iter().any(|(_, page)| *page == id))
        };
        // An answer holds when the books change places. One that names a page of no chosen
        // book leaves the question open again.
        let mut claimed: HashMap<Uuid, HashSet<usize>> = HashMap::new();
        for (later, earlier) in answers {
            if let (Some(place), Some(id)) = (place(*later), earlier) {
                claimed.entry(*id).or_default().insert(place);
            }
        }
        let answered: Vec<Option<Option<usize>>> = entities
            .iter()
            .map(|entity| match answers.get(&entity.id) {
                Some(Some(earlier)) if place(*earlier).is_some() => Some(place(*earlier)),
                Some(None) => Some(None),
                _ => {
                    let mut places = claimed.get(&entity.id)?.iter();
                    let only = places.next().copied();
                    places.next().is_none().then_some(only)
                }
            })
            .collect();
        let taken: HashSet<usize> = answered.iter().flatten().flatten().copied().collect();
        if taken.len() != answered.iter().flatten().flatten().count() {
            return Err(MergeError::SameBook.into());
        }
        let choices: Vec<Vec<usize>> = entities
            .iter()
            .map(|entity| {
                let title = name_key(&entity.metadata.name);
                let kind = name_key(&entity.metadata.kind);
                let names: HashSet<_> = entity.metadata.all_names().map(name_key).collect();
                (0..subjects.len())
                    .filter(|place| {
                        let subject = &subjects[*place];
                        subject.kind == kind
                            && (subject.names.contains(&title) || names.contains(&subject.title))
                    })
                    .collect()
            })
            .collect();
        let mut wanted: HashMap<usize, usize> = HashMap::new();
        for (choices, answer) in choices.iter().zip(&answered) {
            if answer.is_none() {
                for place in choices.iter().filter(|place| !taken.contains(place)) {
                    *wanted.entry(*place).or_default() += 1;
                }
            }
        }
        for ((entity, mut choices), answer) in entities.into_iter().zip(choices).zip(answered) {
            let own = answer.flatten();
            choices.retain(|place| !taken.contains(place) || own == Some(*place));
            if let Some(place) = own.filter(|place| !choices.contains(place)) {
                choices.push(place);
            }
            // Someone the author told apart from the others is not taken for this one unasked.
            let is_apart = |place: usize| {
                let mut pages = subjects[place].pages.iter();
                pages.any(|(_, page)| answers.get(page) == Some(&None))
            };
            let (same, answer) = match (answer, choices.as_slice()) {
                (Some(Some(place)), _) => (Some(place), None),
                (Some(None), _) => (None, Some(PageAnswer::Different)),
                (None, [only]) if wanted[only] == 1 && !is_apart(*only) => (Some(*only), None),
                (None, _) => (None, Some(PageAnswer::Open)),
            };
            let first = |place: usize| subjects[place].pages[0].1;
            if !choices.is_empty() {
                questions.push(PageQuestion {
                    id: entity.id,
                    name: entity.metadata.name.clone(),
                    kind: entity.metadata.kind.clone(),
                    book: id_of(index),
                    answer: match (same, answer) {
                        (Some(place), _) => PageAnswer::Same { id: first(place) },
                        (None, answer) => answer.unwrap_or(PageAnswer::Open),
                    },
                    choices: choices
                        .iter()
                        .map(|place| {
                            let subject = &subjects[*place];
                            EarlierChoice {
                                id: first(*place),
                                name: subject.name.clone(),
                                books: subject.pages.iter().map(|(book, _)| id_of(*book)).collect(),
                            }
                        })
                        .collect(),
                });
            }
            pages.push(PlannedPage {
                id: entity.id,
                name: entity.metadata.name.clone(),
                kind: entity.metadata.kind.clone(),
                book: id_of(index),
            });
            let names = entity.metadata.all_names().map(name_key).collect();
            let title = name_key(&entity.metadata.name);
            match same {
                Some(place) => {
                    let subject = &mut subjects[place];
                    subject.names.extend::<HashSet<String>>(names);
                    subject.title = title;
                    subject.pages.push((index, entity.id));
                }
                None => subjects.push(Subject {
                    kind: name_key(&entity.metadata.kind),
                    names,
                    title,
                    name: entity.metadata.name,
                    pages: vec![(index, entity.id)],
                }),
            }
        }
    }
    Ok(Matches {
        pages,
        subjects,
        questions,
    })
}

impl MergeSource {
    /// Reads a project without changing anything in its folder.
    pub fn read(root: &Path) -> Result<Self> {
        let project = Project::read_config(root)?;
        Ok(Self {
            title: project.manuscript_settings().name,
            project,
        })
    }

    fn summary(&self) -> Result<MergedBook> {
        let project = &self.project;
        let manifest = project.manifest()?;
        Ok(MergedBook {
            id: project.config.project_id,
            title: self.title.clone(),
            chapters: manifest.chapters.len(),
            books: project
                .books()
                .iter()
                .map(|book| book.title.clone())
                .collect(),
            translated: holds_files(&project.path("translations")?)?,
            others: names_in(&project.root)?
                .into_iter()
                .filter(|name| !name.starts_with('.') && !KNOWN.contains(&name.as_str()))
                .collect(),
        })
    }

    /// Every ID that has to stay unique in the saga.
    fn ids(&self) -> Result<Vec<Uuid>> {
        let project = &self.project;
        let manifest = project.manifest()?;
        let mut ids = vec![project.config.project_id];
        ids.extend(project.books().iter().map(|book| book.id));
        ids.extend(
            manifest
                .chapters
                .iter()
                .chain(&manifest.archived_chapters)
                .map(|chapter| chapter.document_id),
        );
        ids.extend(project.catalog_ids()?);
        ids.extend(project.canon_ids()?);
        ids.extend(project.decisions(true)?.iter().map(|decision| decision.id));
        if let Some(saved) = project.load_knowledge()? {
            ids.extend(saved.records.properties.iter().map(|property| property.id));
            let assertions = saved.records.assertions.iter();
            ids.extend(assertions.map(|assertion| assertion.revision_id));
            ids.extend(saved.records.usages.iter().map(|usage| usage.id));
        }
        Ok(ids)
    }
}

/// Checks that the books can become one saga.
fn check(sources: &[MergeSource]) -> Result<()> {
    let mut seen = HashSet::new();
    for source in sources {
        let project = &source.project;
        let title = || source.title.clone();
        let first = &sources[0].project.config;
        if names_in(&project.path(".narrative")?)?
            .iter()
            .any(|name| name.starts_with("pending-"))
        {
            return Err(MergeError::Unfinished(title()).into());
        }
        let language = |locale: &narrative_core::Locale| {
            let locale = locale.as_str().to_ascii_lowercase();
            locale.split('-').next().unwrap_or_default().to_owned()
        };
        if language(&project.config.source_locale) != language(&first.source_locale) {
            return Err(MergeError::Language(title()).into());
        }
        if project.config.scene_separator != first.scene_separator {
            return Err(MergeError::Separator(title()).into());
        }
        if !source.ids()?.into_iter().all(|id| seen.insert(id)) {
            return Err(MergeError::Copy(title()).into());
        }
    }
    Ok(())
}

fn plan(sources: &[MergeSource], answers: &PageAnswers) -> Result<MergePlan> {
    check(sources)?;
    let found = compare(sources, answers)?;
    let mut books = sources
        .iter()
        .map(MergeSource::summary)
        .collect::<Result<Vec<_>>>()?;
    for name in RULES {
        // Only one text can apply. A project without rules takes the first it meets.
        let mut kept = None;
        for (source, book) in sources.iter().zip(&mut books) {
            let own = source.project.rules(name)?;
            if own.is_some() && kept.is_some() && own != kept {
                book.others.push(name.to_owned());
            }
            kept = kept.or(own);
        }
    }
    Ok(MergePlan {
        books,
        questions: found.questions,
        pages: found.pages,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    schema_version: u32,
    /// The folders of the new books.
    folders: Vec<String>,
    files: Vec<PendingFile>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PendingFile {
    path: String,
    sha256: ContentHash,
    replaces: bool,
}

impl Project {
    fn beside(&self, books: &[MergeSource]) -> Vec<MergeSource> {
        let host = MergeSource {
            title: self.manuscript_settings().name,
            project: self.whole(),
        };
        std::iter::once(host).chain(books.iter().cloned()).collect()
    }

    /// What the author is asked before these books come after the ones of this project.
    /// Changes nothing.
    pub fn plan_import(&self, books: &[MergeSource], answers: &PageAnswers) -> Result<MergePlan> {
        plan(&self.beside(books), answers)
    }

    /// Copies books into this project, after its own. Their folders stay as they are. A project
    /// that is a single book becomes a saga, and `first_title` names its book.
    pub fn import_books(
        &self,
        books: &[MergeSource],
        answers: &PageAnswers,
        first_title: &str,
    ) -> Result<()> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut host = self.whole().reopen()?;
        let mut sources = host.beside(books);
        let stamps = || {
            let stamps = books.iter().map(|source| source.project.bible_stamp());
            stamps.collect::<Result<Vec<_>>>()
        };
        let before = stamps()?;
        check(&sources)?;
        let found = compare(&sources, answers)?;
        let is_open = |question: &PageQuestion| question.answer == PageAnswer::Open;
        if found.questions.iter().any(is_open) {
            return Err(MergeError::OpenQuestions.into());
        }
        let mut expected = [0; COUNTS];
        for source in &sources {
            for (all, own) in expected.iter_mut().zip(source.project.counts()?) {
                *all += own;
            }
        }
        // The last one counts pages, and some of them become one.
        expected[COUNTS - 1] = found.subjects.len();
        if !host.is_saga() {
            host.divide(first_title)?;
            host = host.reopen()?;
            sources[0].project = host.clone();
        }
        let staging = host.path(STAGING)?;
        remove_tree(&staging)?;
        let done = host.stage_books(&sources, &found.subjects).and_then(|new| {
            for ((source, before), after) in books.iter().zip(&before).zip(stamps()?) {
                if *before != after {
                    return Err(MergeError::Changed(source.title.clone()).into());
                }
            }
            host.publish_import(&new, &expected)
        });
        // What is left when the import could not be taken back is needed to do so later.
        if storage::metadata(&host.path(JOURNAL)?)?.is_none() {
            let _ = remove_tree(&staging);
        }
        done
    }

    /// Writes all the files the import adds or replaces in a folder apart.
    fn stage_books(&self, sources: &[MergeSource], subjects: &[Subject]) -> Result<Vec<Book>> {
        let mut books = self.config.books.clone();
        let mut story: Vec<Uuid> = self.story_books().iter().map(|book| book.id).collect();
        // The new book of each manuscript, with the source and the folder it comes from.
        let mut copies = Vec::new();
        let mut own_places = Vec::new();
        for source in &sources[1..] {
            let own = source.project.books();
            let mut places = HashMap::new();
            for (old, title) in own
                .iter()
                .map(|book| (Some(book), book.title.as_str()))
                .chain(own.is_empty().then_some((None, source.title.as_str())))
            {
                let book = book::new_book(&books, title)?;
                places.insert(old.map(|book| book.id), book.id);
                copies.push((source, old, book.clone()));
                books.push(book);
            }
            if own.is_empty() {
                story.push(places[&None]);
            }
            let order = source.project.story_books();
            story.extend(order.iter().map(|book| places[&Some(book.id)]));
            own_places.push(places);
        }
        let config = self.config_with(&books, &story)?;
        let root = self.path(STAGING)?.join("new");
        for directory in ["manuscript", SNAPSHOTS] {
            let path = root.join(directory);
            at(&path, fs::create_dir_all(&path))?;
        }
        storage::write(&root.join(CONFIG), config.as_bytes(), false)?;
        let staged = Self::read_config(&root)?;
        for (source, old, book) in &copies {
            staged.copy_book(&source.project, *old, book)?;
        }

        let mut relabel = Relabel::default();
        for source in &sources[1..] {
            relabel
                .ids
                .insert(source.project.config.project_id, self.config.project_id);
        }
        for subject in subjects {
            let (_, kept) = subject.pages[0];
            for (_, page) in &subject.pages[1..] {
                relabel.ids.insert(*page, kept);
            }
        }
        staged.absorb_catalogs(sources, &mut relabel)?;
        staged.absorb_decisions(sources, &mut relabel)?;
        staged.absorb_canon(&sources[1..], &mut relabel)?;
        staged.absorb_knowledge(sources, &mut relabel)?;
        let names = subjects.iter().flat_map(|subject| &subject.names).collect();
        staged.absorb_analyses(sources, &names, &relabel)?;
        staged.absorb_images(sources, &relabel)?;
        staged.absorb_passage_locks(sources)?;
        for arranged in [crate::notebook::SHELVES, crate::bible_view::BIBLE_VIEW] {
            let path = self.checked_file_path(arranged)?;
            if storage::metadata(&path)?.is_some() {
                copy_file(&path, &staged.path(arranged)?)?;
            }
        }
        for (source, places) in sources[1..].iter().zip(&own_places) {
            for directory in [SUMMARIES, crate::checks::DISMISSALS] {
                staged.copy_records(&source.project, directory)?;
            }
            staged.absorb_scene_analyses(self, &source.project)?;
            staged.absorb_notes(&source.project, places, &relabel.ids)?;
            staged.absorb_bible_view(&source.project, &relabel.ids)?;
        }
        for name in RULES {
            self.adopt_rules(&staged, &sources[1..], name)?;
        }
        Ok(copies.into_iter().map(|(.., book)| book).collect())
    }

    /// Moves the staged files into place, or leaves the project as it was.
    fn publish_import(&self, new: &[Book], expected: &[usize; COUNTS]) -> Result<()> {
        let staging = self.path(STAGING)?;
        let mut files = Vec::new();
        for path in files_in(&staging.join("new"))? {
            let to = self.checked_file_path(&path)?;
            let is_there = storage::metadata(&to)?.is_some();
            let replaces = REPLACED.contains(&path.as_str());
            if is_there && !replaces {
                let folder = path.rsplit_once('/').map(|(folder, _)| folder);
                if folder.is_some_and(|folder| {
                    BY_CONTENT.contains(&folder) || [ARTICLES, IMAGES].contains(&folder)
                }) {
                    continue;
                }
                return Err(Error::InvalidBooks);
            }
            if is_there {
                copy_file(&to, &staging.join("old").join(&path))?;
            }
            files.push(PendingFile {
                sha256: hash_file(&staging.join("new").join(&path))?,
                path,
                replaces: is_there,
            });
        }
        // The new books are listed once all their files are in place.
        files.sort_by_key(|file| file.path == CONFIG);
        let journal = self.path(JOURNAL)?;
        let pending = Pending {
            schema_version: SCHEMA_VERSION,
            folders: new
                .iter()
                .map(|book| format!("manuscript/{}", book.folder))
                .collect(),
            files,
        };
        write_json(&journal, &pending, false)?;
        storage::sync_parent(&journal)?;
        let put = || -> Result<()> {
            for folder in &pending.folders {
                storage::mkdir(&self.path(folder)?)?;
            }
            for file in &pending.files {
                let to = self.checked_file_path(&file.path)?;
                let parent = to.parent().expect("project files have a parent directory");
                at(parent, fs::create_dir_all(parent))?;
                storage::rename(&staging.join("new").join(&file.path), &to)?;
            }
            let project = Self {
                importing: true,
                ..self.reopen()?
            };
            project.check_books()?;
            if project.counts()? != *expected {
                return Err(Error::InvalidBooks);
            }
            project.approved_facts()?;
            project.analysis_review()?;
            project.storyline()?;
            Ok(())
        };
        if let Err(error) = put() {
            self.take_back_import()?;
            return Err(error);
        }
        at(&journal, fs::remove_file(&journal))?;
        storage::sync_parent(&journal)?;
        // The import is done. What stays a file is read as one.
        let _ = self.gather_analyses_locked();
        Ok(())
    }

    pub(crate) fn has_pending_import(&self) -> Result<bool> {
        Ok(!self.importing && storage::metadata(&self.checked_file_path(JOURNAL)?)?.is_some())
    }

    /// Undoes an import that was interrupted. The caller holds the write lock.
    pub(crate) fn take_back_import(&self) -> Result<()> {
        let journal = self.checked_file_path(JOURNAL)?;
        if storage::metadata(&journal)?.is_none() {
            return Ok(());
        }
        let staging = self.path(STAGING)?;
        let pending: Pending =
            serde_json::from_slice(&storage::read(&journal, MAX_METADATA_BYTES)?)?;
        crate::check_version("import of books", pending.schema_version)?;
        for file in pending.files.iter().rev() {
            let to = self.checked_file_path(&file.path)?;
            if file.replaces {
                let old = staging.join("old").join(&file.path);
                storage::write(&to, &storage::read(&old, MAX_METADATA_BYTES)?, true)?;
            } else if storage::metadata(&to)?.is_some() && hash_file(&to)? == file.sha256 {
                at(&to, fs::remove_file(&to))?;
                let mut folder = Path::new(&file.path).parent();
                while let Some(path) = folder.filter(|path| {
                    path.components().count() > if path.starts_with("manuscript") { 1 } else { 2 }
                }) {
                    if fs::remove_dir(self.root.join(path)).is_err() {
                        break;
                    }
                    folder = path.parent();
                }
            }
        }
        for folder in &pending.folders {
            // One that holds something the author put there stays.
            let _ = fs::remove_dir(self.path(folder)?);
        }
        at(&journal, fs::remove_file(&journal))?;
        storage::sync_parent(&journal)?;
        let _ = remove_tree(&staging);
        Ok(())
    }

    /// Copies one manuscript with its history.
    fn copy_book(&self, source: &Self, old: Option<&Book>, book: &Book) -> Result<()> {
        self.prepare_book(book)?;
        let (folder, history) = match old {
            Some(old) => (
                format!("manuscript/{}", old.folder),
                format!(".narrative/books/{}/manifest.json", old.id),
            ),
            None => ("manuscript".into(), MANIFEST.into()),
        };
        let manifest = source.read_history(&source.path(&history)?)?.unpacked();
        copy_tree(
            &source.path(&folder)?,
            &self.path(&format!("manuscript/{}", book.folder))?,
        )?;
        let chapters = || manifest.chapters.iter().chain(&manifest.archived_chapters);
        for hash in chapters()
            .flat_map(|chapter: &Chapter| chapter.revisions.iter())
            .map(|revision| &revision.sha256)
            .collect::<HashSet<_>>()
        {
            let to = self.snapshot_path(hash)?;
            if storage::metadata(&to)?.is_none() {
                let from = source.snapshot_path(hash)?;
                let bytes = storage::read(&from, MAX_SOURCE_BYTES)?;
                if ContentHash::of(&bytes) != *hash {
                    return Err(Error::InvalidBooks);
                }
                storage::write(&to, &bytes, false)?;
            }
        }
        for chapter in &manifest.archived_chapters {
            let folder = format!(".narrative/archived-chapters/{}", chapter.document_id);
            let from = source.path(&folder)?;
            if storage::metadata(&from)?.is_some() {
                storage::mkdir(&self.path(".narrative/archived-chapters")?)?;
                copy_tree(&from, &self.path(&folder)?)?;
            }
        }
        let path = self.path(&format!(".narrative/books/{}/manifest.json", book.id))?;
        let bytes = self.history_bytes(&manifest)?;
        check_metadata_size(&path, &bytes)?;
        storage::write(&path, &bytes, true)
    }

    /// Copies records named after the text they belong to. The same text says the same.
    fn copy_records(&self, source: &Self, directory: &str) -> Result<()> {
        for name in names_in(&source.path(directory)?)? {
            let is_record = name.strip_suffix(".json").is_some_and(|name| {
                name.parse::<ContentHash>().is_ok() || name.parse::<Uuid>().is_ok()
            });
            if !is_record {
                continue;
            }
            storage::mkdir(&self.path(directory)?)?;
            let to = self.checked_file_path(&format!("{directory}/{name}"))?;
            if storage::metadata(&to)?.is_none() {
                let from = source.checked_file_path(&format!("{directory}/{name}"))?;
                storage::write(&to, &storage::read(&from, MAX_METADATA_BYTES)?, false)?;
            }
        }
        Ok(())
    }

    /// Takes the rules of a book when this project has none. Its own rules stay as they are.
    fn adopt_rules(&self, staged: &Self, books: &[MergeSource], name: &str) -> Result<()> {
        if self.rules(name)?.is_some() {
            return Ok(());
        }
        for book in books {
            if let Some(text) = book.project.rules(name)? {
                let to = self.checked_file_path(name)?;
                // An empty file is the author's too.
                if storage::metadata(&to)?.is_none() {
                    return storage::write(&staged.checked_file_path(name)?, &text, false);
                }
            }
        }
        Ok(())
    }

    fn rules(&self, name: &str) -> Result<Option<Vec<u8>>> {
        let path = self.checked_file_path(name)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
        Ok((!bytes.trim_ascii().is_empty()).then_some(bytes))
    }

    /// How many records the project holds, to see that none is lost on the way. Pages come last.
    fn counts(&self) -> Result<[usize; COUNTS]> {
        let manifest = self.manifest()?;
        let facts = self.load_knowledge()?;
        Ok([
            manifest.chapters.len(),
            manifest.archived_chapters.len(),
            self.canon_records()?.len(),
            self.active_canon()?.len(),
            self.decision_entries()?.len(),
            self.catalog_candidates()?.len(),
            self.knowledge_reviews()?.len(),
            self.note_count()?,
            facts.map_or(0, |saved| saved.records.assertions.len()),
            self.catalog_entities(None)?.len(),
        ])
    }
}

/// When the files behind a Story Bible last changed.
type Stamp = Vec<Option<(SystemTime, u64)>>;

impl Project {
    /// Changes whenever anything the Story Bible or its timeline is read from does.
    fn bible_stamp(&self) -> Result<Stamp> {
        let manifests = self.manifest_paths()?;
        [
            CONFIG,
            "bible/catalog.json",
            "bible/knowledge.json",
            "bible/knowledge-reviews.json",
            "bible/analysis-review.json",
            "bible/canon/records",
            "bible/decisions/index.json",
            ANALYSIS,
            READINGS,
        ]
        .into_iter()
        .map(|part| self.path(part))
        .chain(manifests.into_iter().map(Ok))
        .map(|path| {
            let path = path?;
            let Some(metadata) = storage::metadata(&path)? else {
                return Ok(None);
            };
            Ok(Some((at(&path, metadata.modified())?, metadata.len())))
        })
        .collect()
    }
}

/// Keeps the author's answers to the analyses of several books.
pub(crate) fn join_reviews(
    mut all: AnalysisReview,
    review: AnalysisReview,
    has_page: impl Fn(&str) -> bool,
) -> AnalysisReview {
    all.refused.extend(review.refused);
    // A name one book has no use for can have a page in another.
    let ignored: BTreeSet<_> = review.ignored_names.into_iter().collect();
    all.ignored_names
        .extend(ignored.into_iter().filter(|name| !has_page(name)));
    all.places.extend(review.places);
    all.confirmed.extend(review.confirmed);
    all.distinct.extend(review.distinct);
    all.refused_traits.extend(review.refused_traits);
    all.texts.extend(review.texts);
    for link in review.place_links {
        if all
            .place_links
            .iter()
            .all(|known| known.names != link.names)
        {
            all.place_links.push(link);
        }
    }
    all
}

pub(crate) fn names_in(directory: &Path) -> Result<Vec<String>> {
    if storage::metadata(directory)?.is_none() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in at(directory, fs::read_dir(directory))? {
        let name = at(directory, entry)?.file_name();
        names.push(name.to_string_lossy().into_owned());
    }
    names.sort_unstable();
    Ok(names)
}

fn holds_files(directory: &Path) -> Result<bool> {
    for name in names_in(directory)? {
        let path = directory.join(name);
        match storage::metadata(&path)? {
            Some(metadata) if metadata.is_dir() => {
                if holds_files(&path)? {
                    return Ok(true);
                }
            }
            Some(_) => return Ok(true),
            None => {}
        }
    }
    Ok(false)
}

/// Copies a folder with the images it may hold. Links are refused, as everywhere in a project.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    storage::mkdir(to)?;
    for name in names_in(from)? {
        let (from, to) = (from.join(&name), to.join(&name));
        match storage::metadata(&from)? {
            Some(metadata) if metadata.is_dir() => copy_tree(&from, &to)?,
            Some(_) => copy_file(&from, &to)?,
            None => {}
        }
    }
    Ok(())
}

/// Copies a file and waits until the disk has it.
pub(crate) fn copy_file(from: &Path, to: &Path) -> Result<()> {
    let parent = to.parent().expect("project files have a parent directory");
    at(parent, fs::create_dir_all(parent))?;
    at(from, fs::copy(from, to))?;
    // A copy keeps the read-only mark, which would refuse the next line.
    if !at(to, fs::metadata(to))?.permissions().readonly() {
        let file = at(to, fs::OpenOptions::new().write(true).open(to))?;
        at(to, file.sync_all())?;
    }
    Ok(())
}

pub(crate) fn hash_file(path: &Path) -> Result<ContentHash> {
    Ok(ContentHash::of(&at(path, fs::read(path))?))
}

/// The files below a folder, relative to it.
pub(crate) fn files_in(root: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for name in names_in(&root.join(&folder))? {
            let path = if folder.is_empty() {
                name
            } else {
                format!("{folder}/{name}")
            };
            match storage::metadata(&root.join(&path))? {
                Some(metadata) if metadata.is_dir() => folders.push(path),
                Some(_) => found.push(path),
                None => {}
            }
        }
    }
    found.sort_unstable();
    Ok(found)
}

fn remove_tree(path: &Path) -> Result<()> {
    match storage::metadata(path)? {
        Some(_) => at(path, fs::remove_dir_all(path)),
        None => Ok(()),
    }
}
