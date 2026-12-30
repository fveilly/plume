//! Where a text names a page, and not someone else whose longer name has the same words:
//! "James Forster" says nothing of another man called Forster.

use crate::storyline::spaced;
use narrative_project::Entity;
use std::{cell::OnceCell, collections::HashSet};
use uuid::Uuid;

/// The words that make a longer name speak of the person it holds, as in "the brother of Nora".
const LINKS: [&str; 9] = ["d", "da", "de", "del", "della", "des", "di", "du", "of"];

/// A name as the book writes it, and as `spaced` gives it.
struct Name {
    written: String,
    spaced: String,
}

struct Page {
    id: Uuid,
    is_person: bool,
    names: Vec<Name>,
}

/// The names of all pages.
pub(crate) struct PageNames(Vec<Page>);

/// The names of one page.
pub(crate) struct Naming<'a> {
    page: Option<&'a Page>,
    all: &'a [Page],
    fuller: OnceCell<Vec<&'a Name>>,
}

impl PageNames {
    pub(crate) fn of(entities: &[Entity]) -> Self {
        let name = |written: &str| Name {
            written: written.to_owned(),
            spaced: spaced(written),
        };
        let pages = entities.iter().map(|entity| Page {
            id: entity.id,
            is_person: entity.metadata.kind == "character",
            names: entity.metadata.all_names().map(name).collect(),
        });
        Self(pages.collect())
    }

    pub(crate) fn page(&self, id: Uuid) -> Naming<'_> {
        Naming {
            page: self.0.iter().find(|page| page.id == id),
            all: &self.0,
            fuller: OnceCell::new(),
        }
    }

    /// Whether someone else has a word of a name of this page.
    pub(crate) fn has_namesake(&self, id: Uuid) -> bool {
        let words = |page: &'_ Page| -> HashSet<String> {
            let names = page.names.iter().flat_map(|name| name.spaced.split(' '));
            let telling = names.filter(|word| word.chars().count() > 2);
            telling.map(str::to_owned).collect()
        };
        let is_person = |page: &&Page| page.is_person;
        let Some(page) = self.0.iter().filter(is_person).find(|page| page.id == id) else {
            return false;
        };
        let own = words(page);
        let mut others = self
            .0
            .iter()
            .filter(is_person)
            .filter(|other| other.id != id);
        others.any(|other| {
            let mut names = other.names.iter().flat_map(|name| name.spaced.split(' '));
            names.any(|word| own.contains(word))
        })
    }

    /// The pages that a text, as `spaced` gives it, names, with how often each name is there.
    pub(crate) fn counts<'a>(
        &'a self,
        text: &'a str,
    ) -> impl Iterator<Item = (Uuid, Vec<usize>)> + 'a {
        self.0.iter().map(|page| {
            let naming = Naming {
                page: Some(page),
                all: &self.0,
                fuller: OnceCell::new(),
            };
            (page.id, naming.counts(text))
        })
    }
}

/// Whether a longer name of someone else has this one, and does not speak of its owner.
fn is_part(name: &Name, longer: &Name) -> bool {
    if name.spaced.trim().is_empty() {
        return false;
    }
    longer.spaced.find(&name.spaced).is_some_and(|at| {
        let before = longer.spaced[..at].split(' ').next_back();
        let after = longer.spaced[at + name.spaced.len()..].split(' ').next();
        !before.is_some_and(|word| LINKS.contains(&word)) && after != Some("s")
    })
}

impl<'a> Naming<'a> {
    fn names(&self) -> &'a [Name] {
        self.page.map_or(&[], |page| &page.names)
    }

    /// Those of other people that have one of these names inside.
    fn fuller(&self) -> &[&'a Name] {
        self.fuller.get_or_init(|| {
            let Some(page) = self.page.filter(|page| page.is_person) else {
                return Vec::new();
            };
            let is_own = |other: &Name| page.names.iter().any(|name| name.spaced == other.spaced);
            let others = self.all.iter();
            others
                .filter(|other| other.is_person && other.id != page.id)
                .flat_map(|other| &other.names)
                .filter(|other| page.names.iter().any(|name| is_part(name, other)))
                .filter(|other| !is_own(other))
                .collect()
        })
    }

    /// The names of the page, as the book writes them.
    pub(crate) fn written(&self) -> impl Iterator<Item = &'a str> {
        self.names().iter().map(|name| name.written.as_str())
    }

    /// The longer names of the other people this page could be taken for.
    pub(crate) fn others(&self) -> impl Iterator<Item = &'a str> {
        self.fuller().iter().map(|name| name.written.as_str())
    }

    /// How often a text, as `spaced` gives it, has each name of the page.
    pub(crate) fn counts(&self, text: &str) -> Vec<usize> {
        let ranges = |name: &Name| -> Vec<(usize, usize)> {
            let found = text.match_indices(name.spaced.as_str());
            found.map(|(at, words)| (at, at + words.len())).collect()
        };
        let names = self.names().iter();
        let names = names.filter(|name| !name.spaced.trim().is_empty());
        let found: Vec<_> = names.map(ranges).collect();
        if found.iter().all(Vec::is_empty) {
            return vec![0; found.len()];
        }
        let taken: Vec<_> = self.fuller().iter().flat_map(|name| ranges(name)).collect();
        let is_free = |(start, end): &&(usize, usize)| {
            let mut taken = taken.iter();
            !taken.any(|(from, to)| from <= start && end <= to)
        };
        let count = |ranges: &Vec<_>| ranges.iter().filter(is_free).count();
        found.iter().map(count).collect()
    }

    pub(crate) fn is_in(&self, text: &str) -> bool {
        self.counts(text).iter().any(|count| *count > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(pages: &[(&str, &[&str])]) -> PageNames {
        let pages = pages.iter().enumerate().map(|(index, (kind, names))| Page {
            id: Uuid::from_u128(index as u128),
            is_person: *kind == "character",
            names: names
                .iter()
                .map(|name| Name {
                    written: (*name).into(),
                    spaced: spaced(name),
                })
                .collect(),
        });
        PageNames(pages.collect())
    }

    fn count(names: &PageNames, page: u128, text: &str) -> usize {
        let counts = names.page(Uuid::from_u128(page)).counts(&spaced(text));
        counts.into_iter().max().unwrap_or(0)
    }

    #[test]
    fn a_longer_name_does_not_name_someone_with_a_part_of_it() {
        let known = names(&[
            ("character", &["Forster"]),
            ("character", &["James Forster"]),
        ]);
        let text = "James Forster sortit. Forster resta, et James Forster revint.";
        assert_eq!(count(&known, 0, text), 1);
        assert_eq!(count(&known, 1, text), 2);
        let page = known.page(Uuid::from_u128(0));
        assert_eq!(page.others().collect::<Vec<_>>(), ["James Forster"]);
        assert!(!page.is_in(&spaced("James Forster sortit.")));
    }

    #[test]
    fn a_name_counts_inside_one_that_speaks_of_its_owner_or_of_a_place() {
        let known = names(&[
            ("character", &["Nora"]),
            ("character", &["le frère de Nora", "Nora's brother"]),
            ("location", &["Pension Nora"]),
            ("character", &["Nora Vale", "Nora"]),
        ]);
        let text = "Le frère de Nora attend à la pension Nora. And Nora's brother waits.";
        assert_eq!(count(&known, 0, text), 3);
        // A page that goes by the longer name too is found by both.
        assert_eq!(count(&known, 3, "Nora Vale entre."), 1);
    }
}
