//! Finds notes by their words, and keeps what was read of files that did not change.

use super::{Note, NotebookError, StoredNote};
use crate::{
    Project, Result,
    memory::{Stamp, is_settled, stamp},
    storage,
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    fs,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::SystemTime,
};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;

/// A text as the search reads it: without accents or capitals.
pub(crate) fn folded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        fold(character, &mut out);
    }
    out
}

fn fold(character: char, out: &mut String) {
    for part in character
        .nfd()
        .filter(|part| !is_combining_mark(*part))
        .flat_map(char::to_lowercase)
    {
        match part {
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            part => out.push(part),
        }
    }
}

pub(crate) struct Kept {
    pub(crate) stored: StoredNote,
    words: OnceLock<String>,
}

impl Kept {
    pub(super) fn new(stored: StoredNote) -> Self {
        Self {
            stored,
            words: OnceLock::new(),
        }
    }

    /// The title, the text and the passage of the note.
    fn words(&self) -> &str {
        self.words.get_or_init(|| said(&self.stored.note))
    }
}

fn said(note: &Note) -> String {
    let quote = match &note.scope {
        super::NoteScope::Passage { anchor } => anchor.quote.as_str(),
        _ => "",
    };
    let title = note.title.as_deref().unwrap_or_default();
    folded(&format!("{title}\n{}\n{quote}", note.body))
}

/// The notes as they were last read, by the date and the size of their files. Every view of one
/// open project shares them. A request to a model reads the file of a note again all the same.
#[derive(Clone, Default)]
pub(crate) struct NoteMemory(Arc<Mutex<Remembered>>);

type Remembered = HashMap<Uuid, (Stamp, Arc<Kept>)>;

#[derive(Debug, Serialize)]
pub struct FoundNote {
    pub id: Uuid,
    /// The words found in the text, with a few around them. None when they are in the title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
}

/// The memory holds this much text. The files of the notes beyond it are read each time.
const MOST_KEPT_BYTES: usize = 48 * 1024 * 1024;
const AROUND: usize = 60;
/// More results are found, but without their excerpt.
const MOST_EXCERPTS: usize = 200;

/// The text around the first of the words, from the original.
fn excerpt(body: &str, words: &[String]) -> Option<String> {
    let mut read = String::new();
    let mut starts = Vec::new();
    for (at, character) in body.char_indices() {
        let before = read.len();
        fold(character, &mut read);
        starts.extend(std::iter::repeat_n(at, read.len() - before));
    }
    let found = words.iter().filter_map(|word| read.find(word.as_str()));
    let at = *starts.get(found.min()?)?;
    let start = body[..at]
        .char_indices()
        .rev()
        .take(AROUND)
        .last()
        .map_or(at, |(start, _)| start);
    let end = body[at..]
        .char_indices()
        .nth(AROUND * 2)
        .map_or(body.len(), |(end, _)| at + end);
    let words: Vec<_> = body[start..end].split_whitespace().collect();
    let open = if start > 0 { "…" } else { "" };
    let close = if end < body.len() { "…" } else { "" };
    Some(format!("{open}{}{close}", words.join(" ")))
}

impl Project {
    /// The readable notes of a folder and the names of the other files. Only the files that
    /// changed are read.
    pub(super) fn kept_notes(&self, directory: &str) -> Result<(Vec<Arc<Kept>>, Vec<String>)> {
        let folder = self.path(directory)?;
        if storage::metadata(&folder)?.is_none() {
            return Ok((Vec::new(), Vec::new()));
        }
        let now = SystemTime::now();
        let is_notebook = directory == super::NOTEBOOK;
        let mut memory = self.notes.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut notes = Vec::new();
        let mut unreadable = Vec::new();
        let mut present = HashSet::new();
        let mut held: usize = memory
            .values()
            .map(|(_, kept)| kept.stored.note.body.len())
            .sum();
        for entry in crate::at(&folder, fs::read_dir(&folder))? {
            let entry = crate::at(&folder, entry)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".json") else {
                continue;
            };
            let Ok(id) = stem.parse::<Uuid>() else {
                unreadable.push(name);
                continue;
            };
            let mark = entry.metadata().ok().as_ref().and_then(stamp);
            if is_notebook
                && let Some((known, kept)) = memory.get(&id)
                && Some(*known) == mark
            {
                present.insert(id);
                notes.push(kept.clone());
                continue;
            }
            let path = self.checked_file_path(&format!("{directory}/{id}.json"));
            match path.and_then(|path| self.read_note(id, &path)) {
                Ok(stored) => {
                    let kept = Arc::new(Kept::new(stored));
                    if is_notebook
                        && let Some(mark) = mark
                        && is_settled(mark, now)
                        && held + kept.stored.note.body.len() <= MOST_KEPT_BYTES
                    {
                        held += kept.stored.note.body.len();
                        present.insert(id);
                        memory.insert(id, (mark, kept.clone()));
                    }
                    notes.push(kept);
                }
                Err(_) => unreadable.push(name),
            }
        }
        if is_notebook {
            memory.retain(|id, _| present.contains(id));
        }
        drop(memory);
        unreadable.sort_unstable();
        notes.sort_by_key(|kept| {
            let note = &kept.stored.note;
            (std::cmp::Reverse(note.modified_at_unix_ms), note.id)
        });
        Ok((notes, unreadable))
    }

    /// The notes that have every word of the question in their title, their text, their passage or
    /// their tags, whatever the accents and the capitals.
    pub fn find_notes(&self, question: &str) -> Result<Vec<FoundNote>> {
        let question = folded(question);
        let words: Vec<String> = question.split_whitespace().map(str::to_owned).collect();
        if words.is_empty() {
            return Err(NotebookError::Empty.into());
        }
        let tags: HashMap<Uuid, String> = self
            .shelves()
            .map(|shelves| shelves.notes)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, shelf)| !shelf.tags.is_empty())
            .map(|(id, shelf)| (id, folded(&shelf.tags.join("\n"))))
            .collect();
        let (notes, _) = self.kept_notes(super::NOTEBOOK)?;
        let mut found = Vec::new();
        for kept in notes {
            let note = &kept.stored.note;
            let tagged = tags.get(&note.id);
            let is_said = |word: &String| {
                kept.words().contains(word.as_str())
                    || tagged.is_some_and(|tags| tags.contains(word.as_str()))
            };
            if words.iter().all(is_said) {
                let excerpt = (found.len() < MOST_EXCERPTS)
                    .then(|| excerpt(&note.body, &words))
                    .flatten();
                found.push(FoundNote {
                    id: note.id,
                    excerpt,
                });
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_folded_and_quoted_from_the_original() {
        assert_eq!(folded("Œuvre ÉTÉ — Ça"), "oeuvre ete — ca");
        let body = "Début.\n\nL’ÉCHÉANCE du marché 🗝️ approche.";
        let said = excerpt(body, &["echeance".into()]).unwrap();
        assert_eq!(said, "Début. L’ÉCHÉANCE du marché 🗝️ approche.");
        let long = format!("{}échéance{}", "a ".repeat(200), " b".repeat(200));
        let said = excerpt(&long, &["echeance".into()]).unwrap();
        assert!(said.starts_with('…') && said.ends_with('…') && said.contains("échéance"));
        assert!(said.chars().count() <= AROUND * 3 + 2);
        assert_eq!(excerpt("rien", &["echeance".into()]), None);
    }
}
