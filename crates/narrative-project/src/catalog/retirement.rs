//! Pages the author took out of the Story Bible: joined to another one, or removed.
//!
//! A retired page keeps its records and its history, and what names it stays as recorded.
//! Readers follow it to the page it joined, so bringing it back undoes everything.

use super::{
    Catalog, CatalogError, CatalogRevision, ENTITIES, EntityHead, MAX_SOURCE_BYTES, entity_body,
    join_pages, name_key, parse_record,
};
use crate::{Project, ReferenceState, Result, evidence::Evidence};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Retired {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) joined: Option<Joined>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Joined {
    pub(super) page: Uuid,
    /// What joining changed in the text of that page, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<JoinedText>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct JoinedText {
    before: CatalogRevision,
    after: CatalogRevision,
}

#[derive(Debug, Serialize)]
pub struct RetiredPage {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    /// The page that took it over. None when it was removed.
    pub joined: Option<Uuid>,
    #[serde(skip)]
    names: Vec<String>,
}

/// The pages taken out of the Story Bible, and where each one leads.
#[derive(Debug, Default)]
pub struct RetiredPages {
    pages: BTreeMap<Uuid, RetiredPage>,
}

impl RetiredPages {
    /// The page that stands for this one now. None once it was removed.
    pub fn now(&self, id: Uuid) -> Option<Uuid> {
        let mut now = id;
        // A page joins one that is in use, so a chain never comes back to its start.
        for _ in 0..=self.pages.len() {
            match self.pages.get(&now) {
                None => return Some(now),
                Some(page) => now = page.joined?,
            }
        }
        None
    }

    /// A page with every page that joined it.
    pub fn all_of(&self, id: Uuid) -> HashSet<Uuid> {
        let joined = self.pages.keys().copied();
        joined
            .filter(|page| self.now(*page) == Some(id))
            .chain([id])
            .collect()
    }

    pub fn get(&self, id: Uuid) -> Option<&RetiredPage> {
        self.pages.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &RetiredPage> {
        self.pages.values()
    }

    /// Every name of the pages that no other one took over.
    pub fn removed_names(&self) -> impl Iterator<Item = (Uuid, &str)> {
        self.iter()
            .filter(|page| self.now(page.id).is_none())
            .flat_map(|page| page.names.iter().map(|name| (page.id, name.as_str())))
    }
}

impl Project {
    pub fn retired_pages(&self) -> Result<RetiredPages> {
        let mut pages = BTreeMap::new();
        let mut heads = self.read_catalog()?.entities;
        heads.retain(|_, head| head.retired.is_some());
        let mut copies = self.copies("retired", heads.len());
        for (id, head) in heads {
            let Some(retired) = head.retired else {
                continue;
            };
            let (_, metadata) = self.read_copied(ENTITIES, id, &head.active, &mut copies)?;
            pages.insert(
                id,
                RetiredPage {
                    id,
                    joined: retired.joined.map(|joined| joined.page),
                    names: metadata.all_names().map(str::to_owned).collect(),
                    name: metadata.name,
                    kind: metadata.kind,
                },
            );
        }
        copies.finish();
        Ok(RetiredPages { pages })
    }

    /// Takes a page out of the Story Bible. Joined to another one, it gives it its names, its
    /// text and everything recorded about it. `expected` is the page as the author saw it.
    pub fn retire_entity(
        &self,
        id: Uuid,
        expected: &CatalogRevision,
        into: Option<Uuid>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        catalog.require_base(id, Some(expected))?;
        let joined = match into {
            None => None,
            Some(page) => {
                let kept = catalog
                    .entities
                    .get(&page)
                    .filter(|head| page != id && head.retired.is_none())
                    .ok_or(CatalogError::UnknownEntity(page))?;
                let before = kept.active.clone();
                let text = match self.joined_text(id, expected, page, &before)? {
                    None => None,
                    Some(markdown) => {
                        let after = self.revise(&mut catalog, page, &markdown)?;
                        Some(JoinedText { before, after })
                    }
                };
                Some(Joined { page, text })
            }
        };
        let head = catalog.head(id)?;
        head.retired = Some(Retired { joined });
        self.write_catalog(&catalog)
    }

    /// Brings a page back. The page it had joined loses what it took from it. If the author has
    /// edited that page since, only the names and the text that came with it go.
    pub fn restore_entity(&self, id: Uuid) -> Result<()> {
        let _lock = self.lock()?;
        let mut catalog = self.read_catalog()?;
        let Some(retired) = catalog.head(id)?.retired.take() else {
            return Ok(());
        };
        if let Some(Joined { page, text }) = retired.joined {
            let active = {
                let kept = catalog.head(page)?;
                if kept.retired.is_some() {
                    return Err(CatalogError::RetiredTarget.into());
                }
                kept.active.clone()
            };
            if let Some(text) = text {
                let (before, _) = self.read_record(ENTITIES, page, &text.before)?;
                let markdown = if active == text.after {
                    Some(before)
                } else {
                    self.without(&catalog, id, page, &before)?
                };
                if let Some(markdown) = markdown {
                    self.revise(&mut catalog, page, &markdown)?;
                }
            }
        }
        self.write_catalog(&catalog)
    }

    /// The text of a page once another one joined it. None when that adds nothing.
    fn joined_text(
        &self,
        id: Uuid,
        revision: &CatalogRevision,
        page: Uuid,
        active: &CatalogRevision,
    ) -> Result<Option<String>> {
        let (markdown, mut metadata) = self.read_record(ENTITIES, id, revision)?;
        let (kept_markdown, kept) = self.read_record(ENTITIES, page, active)?;
        // A reference to a rewritten passage would keep the author from editing the page.
        let mut evidence = Evidence::new(self)?;
        let mut current = Vec::new();
        for source in metadata.evidence {
            if evidence.state(&source)? == ReferenceState::Current {
                current.push(source);
            }
        }
        metadata.evidence = current;
        let name = metadata.name.clone();
        let text = join_pages(vec![
            (&kept.name.clone(), kept_markdown, kept),
            (&name, markdown, metadata),
        ])?;
        if text
            .as_ref()
            .is_some_and(|text| text.len() as u64 > MAX_SOURCE_BYTES)
        {
            return Err(crate::Error::TooLarge {
                path: self.root.join(ENTITIES),
                max_bytes: MAX_SOURCE_BYTES,
            });
        }
        Ok(text)
    }

    /// A page the author edited since, without the names and the text of the one that leaves it.
    fn without(
        &self,
        catalog: &Catalog,
        id: Uuid,
        page: Uuid,
        before: &str,
    ) -> Result<Option<String>> {
        let own: HashSet<_> = parse_record(before)?.source_names().map(name_key).collect();
        let (leaving_text, leaving) =
            self.read_record(ENTITIES, id, &catalog.entities[&id].active)?;
        // Another page that joined may have brought the same name.
        let mut shared = HashSet::new();
        for (&other, head) in &catalog.entities {
            let joined = head.retired.as_ref().and_then(|item| item.joined.as_ref());
            if joined.is_some_and(|joined| joined.page == page) {
                let (_, metadata) = self.read_record(ENTITIES, other, &head.active)?;
                shared.extend(metadata.source_names().map(name_key));
            }
        }
        let goes: HashSet<_> = leaving
            .source_names()
            .map(name_key)
            .filter(|name| !own.contains(name) && !shared.contains(name))
            .collect();
        let (markdown, mut metadata) =
            self.read_record(ENTITIES, page, &catalog.entities[&page].active)?;
        metadata
            .aliases
            .retain(|name| !goes.contains(&name_key(name)));
        let mut body = entity_body(&markdown)?.to_owned();
        let text = entity_body(&leaving_text)?.trim();
        let section = format!("## {}\n\n{text}", leaving.name);
        if !text.is_empty() && !before.contains(&section) {
            body = body.replacen(&section, "", 1);
        }
        let header = toml::to_string(&metadata).map_err(CatalogError::SerializeMetadata)?;
        let page = format!("+++\n{header}+++\n{body}");
        parse_record(&page)?;
        Ok((page != markdown).then_some(page))
    }

    fn revise(&self, catalog: &mut Catalog, id: Uuid, markdown: &str) -> Result<CatalogRevision> {
        let revision = self.write_record(ENTITIES, id, markdown.as_bytes())?;
        let head = catalog.head(id)?;
        head.active = revision.clone();
        head.history.push(revision.clone());
        Ok(revision)
    }
}

impl Catalog {
    fn head(&mut self, id: Uuid) -> Result<&mut EntityHead> {
        Ok(self
            .entities
            .get_mut(&id)
            .ok_or(CatalogError::UnknownEntity(id))?)
    }
}
