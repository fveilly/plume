//! Where the text of the book names the pages of the Story Bible.
//!
//! A mention says that the words of a name are there, and nothing more: someone can be named while
//! they are away. Two names over the same words count once. A name that several pages have belongs
//! to none of them here, because nothing says whose it is.

use narrative_core::ByteRange;
use narrative_project::{Entity, FrozenChapter, folded_words};
use std::{
    collections::{BTreeSet, HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::Arc,
};
use uuid::Uuid;

/// The words that make a longer name speak of the person it holds, as in "the brother of Nora".
const LINKS: [&str; 9] = ["d", "da", "de", "del", "della", "des", "di", "du", "of"];

struct Known {
    words: Vec<String>,
    /// The places of the pages that have it, in the list they came from.
    pages: Vec<usize>,
    /// Someone has it.
    is_person: bool,
    /// One capitalized word for a person, which can also be a common word: "Rose", "Pierre".
    is_word: bool,
}

/// Every name of every page, found by its first word.
pub(crate) struct Names {
    known: Vec<Known>,
    first: HashMap<String, Vec<usize>>,
    digest: u64,
}

/// One place where the text has a name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Mention {
    /// The place of the page in the list, or none when several pages have the name.
    pub page: Option<usize>,
    pub name: usize,
    pub block: Uuid,
    pub at: ByteRange,
    /// Written as a common word, without the capital of the name.
    is_low: bool,
}

/// What one state of a chapter names.
#[derive(Debug, Default)]
pub(crate) struct Named {
    pub mentions: Vec<Mention>,
    /// The names of one word that stand with their capital inside a sentence.
    capitals: BTreeSet<usize>,
}

/// What was read of each revision of a chapter, kept while the names do not change.
#[derive(Default)]
pub(crate) struct Kept {
    digest: u64,
    chapters: HashMap<Uuid, Arc<Named>>,
}

pub(crate) fn words_of(name: &str) -> Vec<String> {
    folded_words(name)
        .into_iter()
        .map(|word| word.key)
        .collect()
}

impl Names {
    pub(crate) fn of(entities: &[Entity]) -> Self {
        let pages = entities.iter().map(|entity| {
            let names = entity.metadata.all_names().map(str::to_owned).collect();
            (entity.metadata.kind == "character", names)
        });
        Self::new(pages.collect())
    }

    fn new(pages: Vec<(bool, Vec<String>)>) -> Self {
        let mut known: Vec<Known> = Vec::new();
        let mut places: HashMap<Vec<String>, usize> = HashMap::new();
        let mut hasher = DefaultHasher::new();
        for (page, (is_person, names)) in pages.iter().enumerate() {
            (is_person, names).hash(&mut hasher);
            for name in names {
                let words = words_of(name);
                if words.is_empty() {
                    continue;
                }
                let is_word = *is_person
                    && words.len() == 1
                    && name
                        .chars()
                        .find(|ch| ch.is_alphabetic())
                        .is_some_and(char::is_uppercase);
                let place = *places.entry(words.clone()).or_insert_with(|| {
                    known.push(Known {
                        words,
                        pages: Vec::new(),
                        is_person: false,
                        is_word,
                    });
                    known.len() - 1
                });
                let name = &mut known[place];
                name.is_person |= is_person;
                name.is_word &= is_word;
                if !name.pages.contains(&page) {
                    name.pages.push(page);
                }
            }
        }
        let mut first: HashMap<String, Vec<usize>> = HashMap::new();
        for (place, name) in known.iter().enumerate() {
            first.entry(name.words[0].clone()).or_default().push(place);
        }
        Self {
            known,
            first,
            digest: hasher.finish(),
        }
    }

    /// The names of a page that other pages have too, each with these pages.
    pub(crate) fn shared(&self, page: usize) -> impl Iterator<Item = &[usize]> {
        let has = move |name: &&Known| name.pages.len() > 1 && name.pages.contains(&page);
        self.known
            .iter()
            .filter(has)
            .map(|name| name.pages.as_slice())
    }

    /// The place of a name among those that are known.
    pub(crate) fn place(&self, name: &str) -> Option<usize> {
        let words = words_of(name);
        let places = self.first.get(words.first()?)?;
        places
            .iter()
            .copied()
            .find(|place| self.known[*place].words == words)
    }

    /// The places of the names a short text has, whoever they belong to.
    pub(crate) fn within(&self, text: &str) -> Vec<usize> {
        let words = folded_words(text);
        let keys: Vec<_> = words.iter().map(|word| word.key.as_str()).collect();
        (0..keys.len())
            .flat_map(|at| self.starting(&keys, at))
            .collect()
    }

    fn starting<'a>(&'a self, keys: &'a [&str], at: usize) -> impl Iterator<Item = usize> + 'a {
        let places = self.first.get(keys[at]).into_iter().flatten().copied();
        places.filter(move |place| {
            let words = &self.known[*place].words;
            at + words.len() <= keys.len()
                && words.iter().zip(&keys[at..]).all(|(word, key)| word == key)
        })
    }

    /// Whether a longer name of someone else has this one, and does not speak of its owner.
    fn is_inside(&self, keys: &[&str], name: (usize, usize), longer: (usize, usize)) -> bool {
        let (at, place) = name;
        let (from, around) = longer;
        let (own, other) = (&self.known[place], &self.known[around]);
        let (end, until) = (at + own.words.len(), from + other.words.len());
        if !own.is_person || !other.is_person || own.words.len() >= other.words.len() {
            return false;
        }
        from <= at
            && end <= until
            && !own.pages.iter().any(|page| other.pages.contains(page))
            && !(from < at && LINKS.contains(&keys[at - 1]))
            && !(end < until && keys[end] == "s")
    }

    fn read_block(&self, text: &str, block: Uuid, from: usize, named: &mut Named) {
        let words = folded_words(text);
        let keys: Vec<_> = words.iter().map(|word| word.key.as_str()).collect();
        let found: Vec<(usize, usize)> = (0..keys.len())
            .flat_map(|at| self.starting(&keys, at).map(move |place| (at, place)))
            .collect();
        let mut kept: Vec<Mention> = Vec::new();
        for &(at, place) in &found {
            if found
                .iter()
                .any(|other| self.is_inside(&keys, (at, place), *other))
            {
                continue;
            }
            let name = &self.known[place];
            let range = words[at].range.start..words[at + name.words.len() - 1].range.end;
            let is_capital = text[range.clone()]
                .chars()
                .next()
                .is_some_and(char::is_uppercase);
            if name.is_word && is_capital && !opens_sentence(&text[..range.start]) {
                named.capitals.insert(place);
            }
            let mention = Mention {
                page: (name.pages.len() == 1).then(|| name.pages[0]),
                name: place,
                block,
                at: ByteRange {
                    start: from + range.start,
                    end: from + range.end,
                },
                is_low: name.is_word && !is_capital,
            };
            // The same words under two names of one page are one mention, as long as the longer.
            let same = kept.iter_mut().find(|known| {
                known.page.is_some()
                    && known.page == mention.page
                    && known.at.start < mention.at.end
                    && mention.at.start < known.at.end
            });
            match same {
                Some(known) => {
                    let length = |at: &ByteRange| at.end - at.start;
                    if length(&mention.at) > length(&known.at) {
                        *known = mention;
                    }
                }
                None => kept.push(mention),
            }
        }
        named.mentions.extend(kept);
    }

    fn read(&self, chapter: &FrozenChapter) -> Named {
        let mut named = Named::default();
        for block in chapter
            .revision()
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
        {
            if let Some(text) = block.byte_range.slice(chapter.source()) {
                self.read_block(text, block.id, block.byte_range.start, &mut named);
            }
        }
        named
    }
}

fn opens_sentence(before: &str) -> bool {
    let before = before.trim_end_matches([' ', '\u{a0}', '\u{202f}', '\n', '\r', '\t', '*', '_']);
    before.is_empty()
        || before.ends_with([
            '.', '!', '?', '…', ':', '—', '–', '-', '«', '»', '"', '“', '”', '(',
        ])
}

impl Kept {
    /// What a chapter names, read again only when its text or a name changed.
    pub(crate) fn chapter(&mut self, names: &Names, chapter: &FrozenChapter) -> Arc<Named> {
        if self.digest != names.digest {
            self.digest = names.digest;
            self.chapters.clear();
        }
        let named = self.chapters.entry(chapter.revision().id);
        named
            .or_insert_with(|| Arc::new(names.read(chapter)))
            .clone()
    }

    /// Forgets the earlier states of the chapters.
    pub(crate) fn keep(&mut self, current: &HashSet<Uuid>) {
        self.chapters.retain(|key, _| current.contains(key));
    }
}

/// Leaves out the common words that only look like a name the book writes with a capital.
pub(crate) fn settle(chapters: &[Option<Arc<Named>>]) -> Vec<Vec<Mention>> {
    let read = || chapters.iter().flatten();
    let proper: HashSet<_> = read().flat_map(|named| &named.capitals).collect();
    let is_name = |mention: &&Mention| !mention.is_low || !proper.contains(&mention.name);
    let settled = chapters.iter().map(|named| {
        let mentions = named.iter().flat_map(|named| &named.mentions);
        mentions.filter(is_name).cloned().collect()
    });
    settled.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(pages: &[(bool, &[&str])]) -> Names {
        let pages = pages.iter().map(|(is_person, names)| {
            (
                *is_person,
                names.iter().map(|name| (*name).to_owned()).collect(),
            )
        });
        Names::new(pages.collect())
    }

    fn read(names: &Names, text: &str) -> Vec<(Option<usize>, String)> {
        let mut named = Named::default();
        names.read_block(text, Uuid::nil(), 0, &mut named);
        let settled = settle(&[Some(Arc::new(named))]).remove(0);
        let words = settled.iter().map(|mention| {
            (
                mention.page,
                text[mention.at.start..mention.at.end].to_owned(),
            )
        });
        words.collect()
    }

    fn count(names: &Names, page: usize, text: &str) -> usize {
        read(names, text)
            .iter()
            .filter(|(of, _)| *of == Some(page))
            .count()
    }

    #[test]
    fn an_alias_counts_for_its_page_and_says_nothing_of_presence() {
        let known = names(&[
            (true, &["Alix Lorne", "La greffière du port"]),
            (true, &["Basile Fer", "Le facteur"]),
        ]);
        let text = "Alix Lorne parle de Basile Fer. Le facteur est absent. Alix Lorne ferme.";
        assert_eq!(count(&known, 1, text), 2);
        assert_eq!(count(&known, 0, text), 2);
        assert_eq!(count(&known, 1, "Il vit le facteur."), 1);
    }

    #[test]
    fn two_names_over_the_same_words_count_once() {
        let known = names(&[(true, &["Phileas Fogg", "Fogg", "Mr. Fogg"])]);
        let found = read(&known, "Phileas Fogg sourit. Mr. Fogg sortit. Fogg revint.");
        let words: Vec<_> = found.iter().map(|(_, words)| words.as_str()).collect();
        assert_eq!(words, ["Phileas Fogg", "Mr. Fogg", "Fogg"]);
    }

    #[test]
    fn a_name_that_two_pages_have_belongs_to_neither() {
        let known = names(&[(true, &["Lou", "L. M."]), (true, &["Lou Martin", "L. M."])]);
        assert_eq!(
            read(&known, "Un mot signé L. M. ici."),
            [(None, "L. M".to_owned())]
        );
        assert_eq!(known.shared(0).collect::<Vec<_>>(), [[0, 1]]);
        // A longer name of someone else is not a mention of the shorter one.
        assert_eq!(count(&known, 0, "Lou rencontre Lou Martin."), 1);
        assert_eq!(count(&known, 1, "Lou rencontre Lou Martin."), 1);
    }

    #[test]
    fn a_name_counts_inside_one_that_speaks_of_its_owner_or_of_a_place() {
        let known = names(&[
            (true, &["Nora"]),
            (true, &["le frère de Nora", "Nora's brother"]),
            (false, &["Pension Nora"]),
        ]);
        let text = "Le frère de Nora attend à la pension Nora. And Nora's brother waits.";
        assert_eq!(count(&known, 0, text), 3);
        assert_eq!(count(&known, 1, text), 2);
    }

    #[test]
    fn a_common_word_is_not_the_name_it_looks_like() {
        let known = names(&[
            (true, &["Rose"]),
            (true, &["Domestique"]),
            (false, &["Sac"]),
        ]);
        assert_eq!(
            count(&known, 0, "Il vit Rose. Une rose tomba. Rose la prit."),
            2
        );
        // The book never writes this one with a capital: the common word is the name.
        assert_eq!(
            count(&known, 1, "Le domestique sortit. Un domestique revint."),
            2
        );
        assert_eq!(count(&known, 2, "Le sac était lourd."), 1);
    }

    #[test]
    fn accents_and_marks_do_not_hide_a_name() {
        let known = names(&[(true, &["Éloi"]), (false, &["Port de Brume"])]);
        assert_eq!(count(&known, 0, "Alors _Eloi_ et Éloi partirent."), 2);
        assert_eq!(count(&known, 1, "Au Port-de-Brume, rien."), 1);
    }
}
