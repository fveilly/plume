//! The search of the Story Bible: what the author wrote on its pages, what is known of them and
//! what happens, by their words. Each entry has the place in the manuscript that tells it. The
//! author and the model search the same entries.

use super::{
    Outcome, SagaBook, Search, failed, fit, paragraph_around, position,
    state::{Names, changed_scenes},
    telling_words,
};
use crate::analysis::{Articles, Passages};
use narrative_core::SourceRef;
use narrative_project::{
    Entity, Manifest, Project,
    analysis::TraitKind,
    articles::carried,
    folded_words,
    knowledge::{EpistemicStatus, Polarity, StoryScope, Value as Known},
};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Bookkeeping of a definition, which says nothing of the story.
const BOOKKEEPING: [&str; 4] = ["evidence", "dependencies", "schema_version", "revision"];

/// Characters of a paragraph of the author an entry shows.
const NOTE_CHARS: usize = 600;
/// More would not help an author choose.
const MAX_FOUND: usize = 40;

/// What an entry is, from what says most about a page to what says least.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Said {
    /// A paragraph the author wrote on the page.
    Note,
    Trait,
    /// A sentence of the text a model wrote for the page.
    Text,
    /// An event, or what it changes.
    Story,
}

/// An entry the author finds.
#[derive(Debug, Serialize)]
pub(crate) struct Found {
    pub said: Said,
    /// The page it is about, when it is about one.
    pub page: Option<Uuid>,
    pub name: Option<String>,
    /// What is said of the page.
    pub predicate: Option<String>,
    pub text: String,
    pub source: Option<SourceRef>,
    /// The words of the book that said it were rewritten. The model does not get it.
    pub outdated: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct Matches {
    pub entries: Vec<Found>,
    /// Entries left out of a long list.
    pub more: usize,
    /// Whether every entry has all the words.
    pub every_word: bool,
}

struct Entry {
    row: Map<String, Value>,
    shown: Found,
    /// Which of the wanted words it has.
    has: Vec<bool>,
    /// Where the manuscript tells it: document, block, and its rank in reading order.
    told: Option<(Uuid, Uuid)>,
    rank: (Said, usize, u64),
}

/// What the author finds with the words of a query, in every book.
pub(crate) fn find(project: &Project, query: &str) -> Result<Matches, String> {
    let project = &project.whole();
    let manifest = project.manifest().map_err(failed)?;
    let (mut entries, every_word) = matching(project, &manifest, query, false)?;
    let more = entries.len().saturating_sub(MAX_FOUND);
    entries.truncate(MAX_FOUND);
    point(project, &mut entries)?;
    Ok(Matches {
        entries: entries.into_iter().map(|entry| entry.shown).collect(),
        more,
        every_word,
    })
}

/// Leads the sentences of pages to the paragraphs that tell them, as the pages do.
fn point(project: &Project, entries: &mut [Entry]) -> Result<(), String> {
    let mut entries: Vec<_> = entries
        .iter_mut()
        .filter(|entry| matches!(entry.shown.said, Said::Text))
        .collect();
    let noted = entries
        .iter()
        .filter_map(|entry| entry.shown.source.as_ref());
    let passages = Passages::new(project, noted).map_err(failed)?;
    for entry in &mut entries {
        let noted = entry.shown.source.as_slice();
        let source = passages.behind(&entry.shown.text, noted).into_iter().next();
        entry.told = source.as_ref().map(|at| (at.document_id, at.block_id));
        entry.shown.source = source;
    }
    Ok(())
}

/// Entries that have every word of the query or, when there are none, those that share its most
/// telling words, the best first. Says whether they have every word. `project` holds every book
/// of a saga. The model gets neither what rests on rewritten words nor the text it wrote itself,
/// which only says again what the facts say.
fn matching(
    project: &Project,
    manifest: &Manifest,
    query: &str,
    for_model: bool,
) -> Result<(Vec<Entry>, bool), String> {
    let wanted = wanted_words(query);
    if wanted.is_empty() {
        return Err("The query has no words.".into());
    }
    let order: HashMap<_, _> = manifest
        .chapters
        .iter()
        .enumerate()
        .map(|(index, chapter)| (chapter.document_id, index))
        .collect();
    let pages = project.catalog_entities(None).map_err(failed)?;
    let subjects: HashMap<_, _> = pages
        .iter()
        .map(|subject| (subject.id, &subject.metadata))
        .collect();
    let retired = project.retired_pages().map_err(failed)?;
    let name = |id: Uuid| {
        let known = retired.now(id).and_then(|now| subjects.get(&now));
        let removed = || retired.get(id).map(|page| page.name.as_str());
        known
            .map(|known| known.name.as_str())
            .or_else(removed)
            .unwrap_or("unnamed")
    };

    let has = |mut text: String, named: &[Uuid]| -> Vec<bool> {
        // A character is found by any name, whichever the entry shows.
        for known in named
            .iter()
            .filter_map(|id| subjects.get(&retired.now(*id)?))
        {
            for name in known.all_names() {
                text.push(' ');
                text.push_str(name);
            }
        }
        let words: HashSet<_> = folded_words(&text)
            .into_iter()
            .map(|word| word.key)
            .collect();
        wanted
            .iter()
            .map(|wanted| is_among(&words, wanted))
            .collect()
    };
    let rank = |said, source: Option<&SourceRef>| {
        let place = source.map(|source| {
            let document = order.get(&source.document_id).copied();
            let start = source.byte_range.start as u64;
            (document.unwrap_or(usize::MAX), start)
        });
        let (document, start) = place.unwrap_or((usize::MAX, 0));
        (said, document, start)
    };

    let mut entries = notes(&pages, &wanted, &has).map_err(failed)?;
    let mut titles = HashMap::new();
    let mut evidence = HashMap::new();
    for event in project.storyline().map_err(failed)?.events {
        evidence.extend(event.evidence.into_iter().next().map(|at| (event.id, at)));
        titles.insert(event.id, event.title);
    }
    let names = Names(
        pages
            .iter()
            .map(|page| (page.id, page.metadata.name.clone()))
            .collect(),
    );
    let facts = project.approved_facts().map_err(failed)?;
    for fact in facts.all_active() {
        let Some((page, property)) = facts
            .property(fact.property_id)
            .and_then(|property| Some((retired.now(property.subject_id)?, property)))
        else {
            continue;
        };
        let mut named = vec![page];
        let value = match &fact.value {
            Known::Entity { entity } => {
                let Some(now) = retired.now(entity.entity_id) else {
                    continue;
                };
                named.push(now);
                names.of(now).to_owned()
            }
            // What ends says nothing a search could look for.
            Known::Unknown | Known::NotYetObserved => continue,
            value => names.value(value),
        };
        let what = match &property.argument_key {
            Some(argument) if *argument != value => {
                format!("{} ({argument})", property.predicate)
            }
            _ => property.predicate.clone(),
        };
        let mut row = Map::from_iter([
            ("page".to_owned(), json!(names.of(page))),
            ("what".to_owned(), json!(what)),
            ("value".to_owned(), json!(value)),
        ]);
        if let EpistemicStatus::Belief { holder } = &fact.epistemic_status {
            let holder = holder.as_ref().and_then(|one| retired.now(one.entity_id));
            row.insert(
                "only_believed_by".into(),
                json!(holder.map_or("someone", |holder| names.of(holder))),
            );
        }
        if fact.polarity == Polarity::Negative {
            row.insert("no_longer".into(), json!(true));
        }
        if let StoryScope::Since { event_id } = fact.story_scope {
            // Without its event, nothing says when it holds.
            let Some(title) = titles.get(&event_id) else {
                continue;
            };
            row.insert("since".into(), json!(title));
        }
        let said = match TraitKind::from_predicate(&property.predicate) {
            Some(_) if fact.story_scope == StoryScope::Timeless => Said::Trait,
            _ => Said::Story,
        };
        let source = facts.passage(fact).map(|(source, _)| source);
        let text = [Some(value.as_str()), property.argument_key.as_deref()];
        let text = text.into_iter().flatten().collect::<Vec<_>>().join(" ");
        entries.push(Entry {
            row,
            has: has(text, &named),
            told: source.as_ref().map(|at| (at.document_id, at.block_id)),
            rank: rank(said, source.as_ref()),
            shown: Found {
                said,
                page: Some(page),
                name: Some(names.of(page).to_owned()),
                predicate: Some(property.predicate.clone()),
                text: value,
                source,
                outdated: facts.lost_its_passage(fact),
            },
        });
    }
    let articles = Articles::open(project).map_err(failed)?;
    for page in &pages {
        let article = articles.read(page.id).map_err(failed)?;
        let parts = article.iter().flat_map(|article| &article.parts);
        for part in parts.filter(|part| part.written || !for_model) {
            let mut named = vec![page.id];
            named.extend(part.about);
            for sentence in &part.sentences {
                let source = sentence.sources.first();
                // Words without a passage are those of the author.
                let is_note = part.written && source.is_none();
                let said = if is_note { Said::Note } else { Said::Text };
                let mut row = Map::from_iter([
                    ("page".to_owned(), json!(page.metadata.name)),
                    ("author_wrote".to_owned(), json!(sentence.text)),
                ]);
                if let Some(title) = &part.title {
                    row.insert("under".into(), json!(title));
                }
                entries.push(Entry {
                    row,
                    has: has(sentence.text.clone(), &named),
                    told: source.map(|at| (at.document_id, at.block_id)),
                    rank: rank(said, source),
                    shown: Found {
                        said,
                        page: Some(page.id),
                        name: Some(page.metadata.name.clone()),
                        predicate: None,
                        text: sentence.text.clone(),
                        source: source.cloned(),
                        outdated: false,
                    },
                });
            }
        }
    }
    for record in project.approved_canon().map_err(failed)? {
        let definition: Value = serde_json::from_str(&record.json).map_err(failed)?;
        let mut named = Vec::new();
        let Some(Value::Object(mut row)) = readable(&definition, &name, &mut named) else {
            continue;
        };
        // What the entry says comes first, beside what qualifies it.
        if let Some(Value::Object(said)) = row.remove("entry") {
            row.extend(said);
        }
        let mut text = String::new();
        words_of(&row, &mut text);
        let has = has(text, &named);
        let title = row.get("title").and_then(Value::as_str);
        let shown = Found {
            said: Said::Story,
            page: None,
            name: None,
            predicate: None,
            text: title.map_or_else(|| said_of(&row), str::to_owned),
            source: evidence.get(&record.id).cloned(),
            outdated: lost_its_passage(manifest, &definition),
        };
        let source = &definition["evidence"][0];
        let id = |key: &str| Uuid::parse_str(source[key].as_str()?).ok();
        let told = id("document_id").zip(id("block_id"));
        entries.push(Entry {
            row,
            shown,
            has,
            rank: (
                Said::Story,
                told.and_then(|(document, _)| order.get(&document).copied())
                    .unwrap_or(usize::MAX),
                source["byte_range"]["start"].as_u64().unwrap_or(0),
            ),
            told,
        });
    }

    if for_model {
        entries.retain(|entry| !entry.shown.outdated);
    }
    let count = entries.len() as f64;
    // A word that few entries have tells more than the name of the hero.
    let weights: Vec<_> = (0..wanted.len())
        .map(|at| {
            let having = entries.iter().filter(|entry| entry.has[at]).count() as f64;
            (1.0 + (count - having + 0.5) / (having + 0.5)).ln()
        })
        .collect();
    let score = |entry: &Entry| -> f64 {
        let shared = entry.has.iter().zip(&weights).filter(|(has, _)| **has);
        shared.map(|(_, weight)| weight).sum()
    };
    let every = |entry: &Entry| entry.has.iter().all(|has| *has);
    let every_word = entries.iter().any(every);
    if every_word {
        entries.retain(every);
    } else {
        let best = entries.iter().map(score).fold(0.0, f64::max);
        entries.retain(|entry| best > 0.0 && score(entry) >= best / 2.0);
    }
    entries.sort_by(|left, right| {
        score(right)
            .total_cmp(&score(left))
            .then_with(|| left.rank.cmp(&right.rank))
    });
    Ok((entries, every_word))
}

/// The words an entry has to share with a query.
fn wanted_words(query: &str) -> Vec<String> {
    let wanted = telling_words(query);
    if !wanted.is_empty() {
        return wanted;
    }
    let words = folded_words(query).into_iter();
    words.map(|word| word.key).collect()
}

fn is_among(words: &HashSet<String>, wanted: &str) -> bool {
    match wanted.chars().count() {
        // A short word is a word of its own, never the beginning of another.
        ..=3 => words.contains(wanted),
        _ => words.iter().any(|word| word.starts_with(wanted)),
    }
}

/// Whether every passage a record cites was rewritten since.
fn lost_its_passage(manifest: &Manifest, definition: &Value) -> bool {
    let cited = definition["evidence"].as_array().into_iter().flatten();
    let sources: Vec<SourceRef> = cited
        .filter_map(|source| serde_json::from_value(source.clone()).ok())
        .collect();
    !sources.is_empty()
        && sources
            .iter()
            .all(|source| carried(manifest, source).is_none())
}

/// The paragraphs the author wrote on the pages, each under its heading.
fn notes(
    pages: &[Entity],
    wanted: &[String],
    has: &impl Fn(String, &[Uuid]) -> Vec<bool>,
) -> narrative_project::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for page in pages {
        let body = page.body()?.replace("\r\n", "\n");
        let mut heading = None;
        for (index, paragraph) in body.split("\n\n").enumerate() {
            let mut text = paragraph.trim();
            if text.starts_with('#') {
                let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
                heading = Some(first.trim_matches(['#', ' ']).to_owned());
                text = rest.trim();
            }
            if text.is_empty() {
                continue;
            }
            // A long paragraph is cut around what was looked for.
            let at = wanted.iter().find_map(|word| position(text, word));
            let mut row = Map::from_iter([
                ("page".to_owned(), json!(page.metadata.name)),
                ("author_wrote".to_owned(), json!(paragraph_around(text, at))),
            ]);
            if let Some(heading) = &heading {
                row.insert("under".into(), json!(heading));
            }
            let words = format!("{} {text}", heading.as_deref().unwrap_or_default());
            entries.push(Entry {
                row,
                has: has(words, &[page.id]),
                told: None,
                rank: (Said::Note, 0, index as u64),
                shown: Found {
                    said: Said::Note,
                    page: Some(page.id),
                    name: Some(page.metadata.name.clone()),
                    predicate: None,
                    text: text.chars().take(NOTE_CHARS).collect(),
                    source: None,
                    outdated: false,
                },
            });
        }
    }
    Ok(entries)
}

/// What the model finds, with the chapter, scene and paragraph that tell each entry.
pub(super) fn search(project: &Project, books: &[SagaBook], args: Search) -> Outcome {
    let limit = args.checked()?;
    let manifest = project.manifest().map_err(failed)?;
    let order: HashMap<_, _> = manifest
        .chapters
        .iter()
        .enumerate()
        .map(|(index, chapter)| (chapter.document_id, index))
        .collect();
    let (mut entries, every_word) = matching(project, &manifest, &args.query, true)?;
    let mut base = json!({"query": args.query});
    if !every_word && !entries.is_empty() {
        base["note"] = json!("No entry has every word. These share the most telling ones.");
    }
    let wanted = wanted_words(&args.query);
    let has_them = |text: &str| {
        let words = folded_words(text).into_iter().map(|word| word.key);
        let words: HashSet<_> = words.collect();
        wanted.iter().all(|wanted| is_among(&words, wanted))
    };
    if let Some(changed) = changed_scenes(project, books, &HashSet::new(), None, &has_them)? {
        base["changed_scenes"] = json!({
            "scenes": changed.scenes,
            "omitted": changed.omitted,
            "note": "They have these words and changed after the story bible last read them, so what they now say is missing here.",
        });
    }
    let left_out = entries.len().saturating_sub(limit);
    let mut rows = Vec::new();
    entries.truncate(limit);
    point(project, &mut entries)?;
    for mut entry in entries {
        if let Some((document, block)) = entry.told
            && let Some(at) = order.get(&document)
        {
            let chapter = &manifest.chapters[*at];
            let book = project.book_named(&chapter.file_name);
            let place = book.map(|book| books.iter().position(|known| known.id == book.id));
            // A book the model cannot open has no number to give.
            if place != Some(None) {
                let start = match book {
                    Some(book) => {
                        project
                            .book(book.id)
                            .map_err(failed)?
                            .span_in(&manifest)
                            .start
                    }
                    None => 0,
                };
                if let Some(place) = place.flatten() {
                    entry.row.insert("book".into(), json!(place + 1));
                }
                entry.row.insert("chapter".into(), json!(at - start + 1));
                let scenes = chapter.latest().into_iter().flat_map(|last| &last.scenes);
                let told = scenes.enumerate().find_map(|(scene, found)| {
                    let paragraph = found.blocks.iter().position(|known| known.id == block)?;
                    Some((scene + 1, paragraph + 1))
                });
                if let Some((scene, paragraph)) = told {
                    entry.row.insert("scene".into(), json!(scene));
                    entry.row.insert("paragraph".into(), json!(paragraph));
                }
            }
        }
        rows.push(Value::Object(entry.row));
    }
    let mut value = fit("entries", rows, base)?;
    value["omitted"] = json!(value["omitted"].as_u64().unwrap_or(0) + left_out as u64);
    Ok(value)
}

/// A definition as a reader would write it: names in place of references, and nothing for what is
/// absent, unknown or the usual case. Collects the subjects it names.
fn readable<'a>(
    value: &Value,
    name: &impl Fn(Uuid) -> &'a str,
    named: &mut Vec<Uuid>,
) -> Option<Value> {
    match value {
        Value::Null => None,
        Value::Object(object) => {
            let id = object.get("entity_id").and_then(Value::as_str);
            if let Some(id) = id.and_then(|id| Uuid::parse_str(id).ok()) {
                named.push(id);
                return Some(json!(name(id)));
            }
            let kind = object.get("kind").and_then(Value::as_str);
            if matches!(kind, Some("unknown" | "author_only")) && object.len() == 1 {
                return None;
            }
            let kept: Map<_, _> = object
                .iter()
                .filter(|(key, value)| {
                    !BOOKKEEPING.contains(&key.as_str())
                        && !(key.as_str() == "state" && *value == "occurred")
                        && !(key.as_str() == "authority" && *value == "manuscript")
                })
                .filter_map(|(key, value)| Some((key.clone(), readable(value, name, named)?)))
                .collect();
            (!kept.is_empty()).then_some(Value::Object(kept))
        }
        Value::Array(items) => {
            let kept: Vec<_> = items
                .iter()
                .filter_map(|item| readable(item, name, named))
                .collect();
            (!kept.is_empty()).then_some(Value::Array(kept))
        }
        other => Some(other.clone()),
    }
}

fn said_of(row: &Map<String, Value>) -> String {
    let mut text = String::new();
    words_of(row, &mut text);
    text.trim().to_owned()
}

/// The words of an entry, without the names of its fields.
fn words_of(row: &Map<String, Value>, text: &mut String) {
    fn collect(value: &Value, text: &mut String) {
        match value {
            Value::String(words) => {
                text.push(' ');
                text.push_str(words);
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, text)),
            Value::Object(object) => object.values().for_each(|value| collect(value, text)),
            _ => {}
        }
    }
    row.values().for_each(|value| collect(value, text));
}
