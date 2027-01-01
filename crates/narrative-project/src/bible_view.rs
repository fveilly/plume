//! How the author arranges the Story Bible: what stands first, favourites and their own categories.
//!
//! None of it is a fact of the story. It is in one file of its own, which Git leaves out, so that
//! arranging the pages changes no page, no record and no request to a model. An earlier version of
//! Plume does not read this file.

use crate::{Error, Project, Result, SCHEMA_VERSION, json_bytes, storage};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error as ThisError;
use uuid::Uuid;

pub(crate) const BIBLE_VIEW: &str = ".narrative/bible-view.json";
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MOST_PINS: usize = 200;
const MOST_CATEGORIES: usize = 60;
const NAME_BYTES: usize = 120;

#[derive(Debug, ThisError)]
pub enum BibleViewError {
    #[error("the arrangement of the Story Bible cannot be read; its file was left as it is")]
    Unreadable,
    #[error("this page is not in the Story Bible any more")]
    UnknownPage,
    #[error("this category does not exist any more")]
    UnknownCategory,
    #[error("the name of a category is a single line of up to 120 bytes")]
    Name,
    #[error("another category has this name")]
    NameTaken,
    #[error("choose where the pages of this category go first")]
    HasPages,
    #[error("there is no room for more in the arrangement of the Story Bible")]
    Full,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BibleView {
    pub schema_version: u32,
    pub project_id: Uuid,
    /// The pages the author puts first, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<Uuid>,
    /// Suggestions the author does not want first.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden: BTreeSet<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorites: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<BibleCategory>,
    /// The category the author shows a page under. What the page is for the story does not change.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub members: BTreeMap<Uuid, Uuid>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BibleCategory {
    pub id: Uuid,
    pub name: String,
}

/// One thing the author does. Each can be asked twice without harm.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum BibleViewChange {
    /// Puts a page first, at this place or after the others.
    Pin {
        page: Uuid,
        #[serde(default)]
        at: Option<usize>,
    },
    Unpin {
        page: Uuid,
    },
    Hide {
        page: Uuid,
    },
    /// Takes back every choice about what stands first.
    ResetFeatured,
    Favorite {
        page: Uuid,
        favorite: bool,
    },
    AddCategory {
        id: Uuid,
        name: String,
    },
    RenameCategory {
        id: Uuid,
        name: String,
    },
    /// Its pages go to `into`, or back under what they are when `apart` says so.
    RemoveCategory {
        id: Uuid,
        #[serde(default)]
        into: Option<Uuid>,
        #[serde(default)]
        apart: bool,
    },
    /// Shows a page under a category, or under what it is.
    Classify {
        page: Uuid,
        #[serde(default)]
        category: Option<Uuid>,
    },
}

impl BibleView {
    fn empty(project_id: Uuid) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            project_id,
            pins: Vec::new(),
            hidden: BTreeSet::new(),
            favorites: Vec::new(),
            categories: Vec::new(),
            members: BTreeMap::new(),
        }
    }

    /// The arrangement with the pages in use. One that joined another gives it its place, unless
    /// that one has its own. The file keeps the page that went, so that bringing it back is enough.
    pub fn in_use(mut self, now: &dyn Fn(Uuid) -> Option<Uuid>) -> Self {
        let once = |pages: Vec<Uuid>| {
            let mut met = BTreeSet::new();
            let pages = pages.into_iter().filter_map(now);
            pages.filter(|page| met.insert(*page)).collect::<Vec<_>>()
        };
        self.pins = once(self.pins);
        self.favorites = once(self.favorites);
        let hidden = self.hidden.into_iter();
        // Only the page itself can be held back: the one that joined it says nothing of it.
        self.hidden = hidden.filter(|page| now(*page) == Some(*page)).collect();
        self.hidden.retain(|page| !self.pins.contains(page));
        let (own, joined): (Vec<_>, Vec<_>) = self
            .members
            .into_iter()
            .partition(|(page, _)| now(*page) == Some(*page));
        self.members = own.into_iter().collect();
        for (page, category) in joined {
            if let Some(page) = now(page) {
                self.members.entry(page).or_insert(category);
            }
        }
        self
    }

    fn category(&mut self, id: Uuid) -> Result<&mut BibleCategory> {
        let mut categories = self.categories.iter_mut();
        categories
            .find(|category| category.id == id)
            .ok_or_else(|| BibleViewError::UnknownCategory.into())
    }

    fn free_name(&self, name: &str, but: Uuid) -> Result<String> {
        let name = name.trim();
        if name.is_empty() || name.len() > NAME_BYTES || name.chars().any(char::is_control) {
            return Err(BibleViewError::Name.into());
        }
        let key = crate::normalize_catalog_name(name);
        let mut others = self.categories.iter().filter(|other| other.id != but);
        if others.any(|other| crate::normalize_catalog_name(&other.name) == key) {
            return Err(BibleViewError::NameTaken.into());
        }
        Ok(name.to_owned())
    }

    /// `now` gives the page in use that stands for one, or nothing when it is gone.
    fn apply(&mut self, change: BibleViewChange, now: &dyn Fn(Uuid) -> Option<Uuid>) -> Result<()> {
        let known = |page| match now(page) == Some(page) {
            true => Ok(page),
            false => Err(Error::from(BibleViewError::UnknownPage)),
        };
        let is_other = |kept: Uuid, page| kept != page && now(kept) != Some(page);
        match change {
            BibleViewChange::Pin { page, at } => {
                let page = known(page)?;
                self.pins.retain(|pinned| is_other(*pinned, page));
                if self.pins.len() >= MOST_PINS {
                    return Err(BibleViewError::Full.into());
                }
                // The place is among the pages the author sees: those that are gone keep theirs.
                let mut shown = (0..self.pins.len()).filter(|pin| now(self.pins[*pin]).is_some());
                let at = at.and_then(|at| shown.nth(at)).unwrap_or(self.pins.len());
                self.pins.insert(at, page);
                self.hidden.remove(&page);
            }
            BibleViewChange::Unpin { page } => self.pins.retain(|pinned| is_other(*pinned, page)),
            BibleViewChange::Hide { page } => {
                let page = known(page)?;
                self.pins.retain(|pinned| is_other(*pinned, page));
                self.hidden.insert(page);
            }
            BibleViewChange::ResetFeatured => {
                self.pins.clear();
                self.hidden.clear();
            }
            BibleViewChange::Favorite { page, favorite } => {
                if !favorite {
                    self.favorites.retain(|kept| is_other(*kept, page));
                } else if !self.favorites.contains(&known(page)?) {
                    if self.favorites.len() >= MOST_PINS {
                        return Err(BibleViewError::Full.into());
                    }
                    self.favorites.push(page);
                }
            }
            BibleViewChange::AddCategory { id, name } => {
                if self.categories.iter().any(|category| category.id == id) {
                    return Ok(());
                }
                let name = self.free_name(&name, id)?;
                if self.categories.len() >= MOST_CATEGORIES {
                    return Err(BibleViewError::Full.into());
                }
                self.categories.push(BibleCategory { id, name });
            }
            BibleViewChange::RenameCategory { id, name } => {
                let name = self.free_name(&name, id)?;
                self.category(id)?.name = name;
            }
            BibleViewChange::RemoveCategory { id, into, apart } => {
                if !self.categories.iter().any(|category| category.id == id) {
                    return Ok(());
                }
                if let Some(into) = into {
                    self.category(into)?;
                }
                let has_pages = self.members.values().any(|category| *category == id);
                if has_pages && !apart && into.is_none_or(|into| into == id) {
                    return Err(BibleViewError::HasPages.into());
                }
                match into.filter(|_| !apart) {
                    Some(into) => {
                        let mut members = self.members.values_mut();
                        for category in members.by_ref().filter(|category| **category == id) {
                            *category = into;
                        }
                    }
                    None => self.members.retain(|_, category| *category != id),
                }
                self.categories.retain(|category| category.id != id);
            }
            BibleViewChange::Classify { page, category } => match category {
                Some(category) => {
                    self.category(category)?;
                    self.members.insert(known(page)?, category);
                }
                None => self.members.retain(|kept, _| is_other(*kept, page)),
            },
        }
        Ok(())
    }
}

impl Project {
    /// A file that cannot be read, or that a later version wrote, is an error and stays as it is.
    /// It keeps the pages that are gone, for the day they are back.
    pub fn bible_view(&self) -> Result<BibleView> {
        let path = self.checked_file_path(BIBLE_VIEW)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(BibleView::empty(self.config.project_id));
        }
        let bytes = storage::read(&path, MAX_BYTES)?;
        serde_json::from_slice::<BibleView>(&bytes)
            .ok()
            .filter(|view| {
                view.schema_version == SCHEMA_VERSION && view.project_id == self.config.project_id
            })
            .ok_or_else(|| BibleViewError::Unreadable.into())
    }

    /// Arranges the Story Bible. No page is written.
    pub fn arrange_bible(&self, changes: Vec<BibleViewChange>) -> Result<BibleView> {
        let _lock = self.lock()?;
        let before = self.bible_view()?;
        let pages = self.catalog_entities(None)?;
        let pages: BTreeSet<_> = pages.iter().map(|page| page.id).collect();
        let retired = self.retired_pages()?;
        let now = |id| retired.now(id).filter(|page| pages.contains(page));
        let mut view = before.clone();
        for change in changes {
            view.apply(change, &now)?;
        }
        if view != before {
            self.update_gitignore()?;
            self.write_bible_view(&view)?;
        }
        Ok(view)
    }

    fn write_bible_view(&self, view: &BibleView) -> Result<()> {
        let path = self.checked_file_path(BIBLE_VIEW)?;
        let bytes = json_bytes(view)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(BibleViewError::Full.into());
        }
        let exists = storage::metadata(&path)?.is_some();
        storage::write(&path, &bytes, exists)?;
        storage::sync_parent(&path)
    }

    /// Adds the arrangement of an imported book after the one of the staged project, which comes
    /// first. `pages` gives the pages that two books share.
    pub(crate) fn absorb_bible_view(
        &self,
        source: &Self,
        pages: &HashMap<Uuid, Uuid>,
    ) -> Result<()> {
        // What only arranges the pages never stops an import.
        let (Ok(added), Ok(mut view)) = (source.bible_view(), self.bible_view()) else {
            return Ok(());
        };
        let before = view.clone();
        let now = |id: Uuid| pages.get(&id).copied().unwrap_or(id);
        for page in added.pins.into_iter().map(now) {
            if !view.pins.contains(&page) && view.pins.len() < MOST_PINS {
                view.pins.push(page);
            }
        }
        for page in added.favorites.into_iter().map(now) {
            if !view.favorites.contains(&page) && view.favorites.len() < MOST_PINS {
                view.favorites.push(page);
            }
        }
        view.hidden.extend(added.hidden.into_iter().map(now));
        let BibleView { pins, hidden, .. } = &mut view;
        hidden.retain(|page| !pins.contains(page));
        let mut places = HashMap::new();
        for category in added.categories {
            let key = crate::normalize_catalog_name(&category.name);
            let mut known = view.categories.iter();
            let same = known.find(|known| {
                known.id == category.id || crate::normalize_catalog_name(&known.name) == key
            });
            match same.map(|known| known.id) {
                Some(id) => {
                    places.insert(category.id, id);
                }
                None if view.categories.len() < MOST_CATEGORIES => {
                    places.insert(category.id, category.id);
                    view.categories.push(category);
                }
                None => {}
            }
        }
        for (page, category) in added.members {
            if let Some(category) = places.get(&category) {
                view.members.entry(now(page)).or_insert(*category);
            }
        }
        if view == before {
            return Ok(());
        }
        let parent = self.path(".narrative")?;
        crate::at(&parent, std::fs::create_dir_all(&parent))?;
        self.write_bible_view(&view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u128) -> Uuid {
        Uuid::from_u128(value)
    }

    /// Page 50 joined page 5, and those from 100 on are gone.
    fn in_use(page: Uuid) -> Option<Uuid> {
        match page.as_u128() {
            50 => Some(id(5)),
            other => (other < 100).then_some(page),
        }
    }

    fn arranged(view: &mut BibleView, changes: Vec<BibleViewChange>) -> Result<()> {
        let mut changes = changes.into_iter();
        changes.try_for_each(|change| view.apply(change, &in_use))
    }

    #[test]
    fn pins_keep_the_order_of_the_author() {
        let mut view = BibleView::empty(id(1));
        let pin = |page, at| BibleViewChange::Pin { page: id(page), at };
        arranged(
            &mut view,
            vec![
                pin(1, None),
                pin(2, None),
                pin(3, None),
                pin(3, Some(0)),
                pin(1, Some(9)),
            ],
        )
        .unwrap();
        assert_eq!(view.pins, [id(3), id(2), id(1)]);
        arranged(
            &mut view,
            vec![
                BibleViewChange::Hide { page: id(2) },
                BibleViewChange::Unpin { page: id(1) },
            ],
        )
        .unwrap();
        assert_eq!(view.pins, [id(3)]);
        assert!(view.hidden.contains(&id(2)));
        assert!(arranged(&mut view, vec![pin(200, None)]).is_err());
        arranged(&mut view, vec![BibleViewChange::ResetFeatured]).unwrap();
        assert_eq!(view, BibleView::empty(id(1)));
    }

    #[test]
    fn a_page_that_joined_another_gives_it_its_place() {
        let category = id(500);
        let mut view = BibleView {
            pins: vec![id(200), id(50), id(1), id(2)],
            favorites: vec![id(5), id(50)],
            hidden: BTreeSet::from([id(50), id(3)]),
            members: BTreeMap::from([(id(50), category), (id(200), category)]),
            ..BibleView::empty(id(1))
        };
        let now = view.clone().in_use(&in_use);
        assert_eq!(now.pins, [id(5), id(1), id(2)]);
        assert_eq!(now.favorites, [id(5)]);
        assert_eq!(now.hidden, BTreeSet::from([id(3)]));
        assert_eq!(now.members, BTreeMap::from([(id(5), category)]));
        // Second among those the author sees, and the page that is gone keeps its place.
        let pin = BibleViewChange::Pin {
            page: id(2),
            at: Some(1),
        };
        arranged(&mut view, vec![pin]).unwrap();
        assert_eq!(view.pins, [id(200), id(50), id(2), id(1)]);
        arranged(
            &mut view,
            vec![
                BibleViewChange::Unpin { page: id(5) },
                BibleViewChange::Favorite {
                    page: id(5),
                    favorite: false,
                },
                BibleViewChange::Classify {
                    page: id(5),
                    category: None,
                },
            ],
        )
        .unwrap();
        assert_eq!(view.pins, [id(200), id(2), id(1)]);
        assert!(view.favorites.is_empty());
        assert_eq!(view.members, BTreeMap::from([(id(200), category)]));
    }

    #[test]
    fn a_category_goes_only_once_its_pages_have_a_place() {
        let mut view = BibleView::empty(id(1));
        let add = |category: u128, name: &str| BibleViewChange::AddCategory {
            id: id(category),
            name: name.into(),
        };
        let classify = |page, category| BibleViewChange::Classify {
            page: id(page),
            category: Some(id(category)),
        };
        arranged(
            &mut view,
            vec![
                add(500, "Créatures"),
                add(501, "Navires"),
                classify(4, 500),
                classify(5, 500),
            ],
        )
        .unwrap();
        assert!(arranged(&mut view, vec![add(502, "creatures ")]).is_ok());
        assert!(arranged(&mut view, vec![add(503, "CRÉATURES")]).is_err());
        let remove = |into: Option<u128>, apart| BibleViewChange::RemoveCategory {
            id: id(500),
            into: into.map(id),
            apart,
        };
        let before = view.clone();
        assert!(arranged(&mut view, vec![remove(None, false)]).is_err());
        assert!(arranged(&mut view, vec![remove(Some(500), false)]).is_err());
        assert!(arranged(&mut view, vec![remove(Some(900), false)]).is_err());
        assert_eq!(view, before);
        arranged(&mut view, vec![remove(Some(501), false)]).unwrap();
        assert_eq!(view.members[&id(4)], id(501));
        // The way back: the same category, and its pages.
        arranged(
            &mut view,
            vec![add(500, "Créatures"), classify(4, 500), classify(5, 500)],
        )
        .unwrap();
        assert_eq!(view.members, before.members);
        arranged(&mut view, vec![remove(None, true)]).unwrap();
        assert!(view.members.is_empty());
    }
}
