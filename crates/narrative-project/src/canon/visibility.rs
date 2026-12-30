use super::{
    Authority, CanonError, CanonRevision, EntityRef, Entry, SceneRef, StoryTime, Visibility,
    store::validate_references,
};
use crate::{Error, Manifest, Project, Result, RevisionBinding, evidence::Evidence};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, hash_map::Entry as MapEntry},
    io,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Audience {
    Reader,
    Narrator,
    Character { entity_id: Uuid },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimeWindow {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CanonQuery {
    pub audience: Audience,
    pub at: SceneRef,
    pub during: Option<TimeWindow>,
    pub limit: usize,
}

#[derive(Debug, Serialize)]
pub struct QueryResult {
    pub query: CanonQuery,
    pub records: Vec<VisibleRecord>,
    pub truncated: bool,
    pub unresolved_visible_references: bool,
}

#[derive(Debug, Serialize)]
pub struct VisibleRecord {
    pub id: Uuid,
    pub revision: CanonRevision,
    pub authority: Authority,
    pub story_time: StoryTime,
    pub entry: Entry,
    pub evidence: Vec<SourceRef>,
}

pub(super) fn require_entity(project: &Project, reference: &EntityRef) -> Result<()> {
    match project.catalog_entity(reference.entity_id, None) {
        Ok(entity) if entity.revision == reference.revision => Ok(()),
        Ok(_) | Err(Error::Catalog(crate::CatalogError::UnknownEntity(_))) => {
            Err(CanonError::StaleReference.into())
        }
        Err(error) => Err(error),
    }
}

impl Project {
    pub fn canon_scene(&self, chapter: usize, scene: usize) -> Result<SceneRef> {
        let frozen = self.chapter(chapter)?;
        let revision = frozen.revision();
        let scene = scene
            .checked_sub(1)
            .and_then(|index| revision.scenes.get(index))
            .ok_or(crate::PatchError::UnknownScene(scene))?;
        Ok(SceneRef {
            source: RevisionBinding::new(frozen.chapter().document_id, revision),
            scene_id: scene.id,
        })
    }

    pub fn query_canon(&self, query: CanonQuery) -> Result<QueryResult> {
        self.query_canon_scoped(query, None)
    }

    pub fn query_canon_revisions(
        &self,
        query: CanonQuery,
        revisions: &[CanonRevision],
    ) -> Result<QueryResult> {
        self.query_canon_scoped(query, Some(revisions))
    }

    fn query_canon_scoped(
        &self,
        query: CanonQuery,
        revisions: Option<&[CanonRevision]>,
    ) -> Result<QueryResult> {
        if !(1..=100).contains(&query.limit) {
            return Err(CanonError::InvalidLimit.into());
        }
        if query.during.is_some_and(|time| time.start > time.end) {
            return Err(CanonError::InvalidTime.into());
        }
        if matches!(query.audience, Audience::Character { .. }) && query.during.is_none() {
            return Err(CanonError::CharacterTimeRequired.into());
        }
        let mut positions = ScenePositions::new(self)?;
        let cutoff = positions.require(&query.at)?;
        let active = self.active_canon().map_err(|_| CanonError::Unavailable)?;
        let mut evidence = Evidence::new(self).map_err(|_| CanonError::Unavailable)?;
        let mut visible = Vec::new();
        let mut unresolved_visible_references = false;
        for record in &active {
            if revisions.is_some_and(|grant| !grant.contains(&record.revision)) {
                continue;
            }
            let definition = &record.definition;
            if !definition.established() {
                continue;
            }
            let Some(revealed_at) = disclosure(&definition.visibility, &query) else {
                continue;
            };
            let Some(position) = positions
                .scene(revealed_at)
                .map_err(|_| CanonError::Unavailable)?
            else {
                continue;
            };
            if position > cutoff
                || query.during.is_some_and(|during| {
                    definition
                        .story_time
                        .bounds()
                        .is_none_or(|(start, end)| start > during.end || end < during.start)
                })
            {
                continue;
            }
            match validate_references(
                self,
                record.id,
                definition,
                None,
                &active,
                &mut evidence,
                &mut positions,
            ) {
                Ok(()) => visible.push(record.id),
                Err(Error::Canon(CanonError::StaleReference | CanonError::InvalidEvidence)) => {
                    unresolved_visible_references = true
                }
                Err(_) => return Err(CanonError::Unavailable.into()),
            }
        }
        let visible: std::collections::HashSet<_> = visible.into_iter().collect();
        let mut records: Vec<_> = active
            .into_iter()
            .filter(|record| visible.contains(&record.id))
            .collect();
        records.sort_by_key(|record| (std::cmp::Reverse(record.definition.authority), record.id));
        let truncated = records.len() > query.limit;
        records.truncate(query.limit);
        let records = records
            .into_iter()
            .map(|record| {
                let mut evidence = Vec::new();
                for source in record.definition.evidence {
                    if positions
                        .evidence_scene(&source)
                        .map_err(|_| CanonError::Unavailable)?
                        .is_some_and(|position| position <= cutoff)
                    {
                        evidence.push(source);
                    }
                }
                Ok(VisibleRecord {
                    id: record.id,
                    revision: record.revision,
                    authority: record.definition.authority,
                    story_time: record.definition.story_time,
                    entry: record.definition.entry,
                    evidence,
                })
            })
            .collect::<Result<_>>()?;
        self.require_no_repair_transaction()?;
        Ok(QueryResult {
            query,
            records,
            truncated,
            unresolved_visible_references,
        })
    }
}

fn disclosure<'a>(visibility: &'a Visibility, query: &CanonQuery) -> Option<&'a SceneRef> {
    let Visibility::Disclosed {
        reader_from,
        narrator_from,
        characters,
    } = visibility
    else {
        return None;
    };
    match query.audience {
        Audience::Reader => reader_from.as_ref(),
        Audience::Narrator => narrator_from.as_ref(),
        Audience::Character { entity_id } => {
            let during = query.during?;
            characters
                .iter()
                .find(|disclosure| {
                    disclosure.character.entity_id == entity_id
                        && disclosure
                            .learned_at
                            .is_some_and(|when| when <= during.start)
                })
                .map(|disclosure| &disclosure.from)
        }
    }
}

pub(crate) struct ScenePositions<'a> {
    project: &'a Project,
    manifest: Manifest,
    current: HashMap<Uuid, bool>,
}

impl<'a> ScenePositions<'a> {
    pub(crate) fn new(project: &'a Project) -> Result<Self> {
        Ok(Self::at_manifest(project, project.manifest()?, []))
    }

    pub(crate) fn at_manifest(
        project: &'a Project,
        manifest: Manifest,
        staged: impl IntoIterator<Item = Uuid>,
    ) -> Self {
        Self {
            project,
            manifest,
            current: staged.into_iter().map(|id| (id, true)).collect(),
        }
    }

    pub(super) fn require(&mut self, scene: &SceneRef) -> Result<(usize, usize)> {
        self.scene(scene)?
            .ok_or_else(|| CanonError::StaleReference.into())
    }

    pub(crate) fn scene(&mut self, anchor: &SceneRef) -> Result<Option<(usize, usize)>> {
        self.locate(&anchor.source, |scene| scene.id == anchor.scene_id)
    }

    pub(crate) fn evidence_scene(
        &mut self,
        reference: &SourceRef,
    ) -> Result<Option<(usize, usize)>> {
        self.locate(
            &RevisionBinding {
                document_id: reference.document_id,
                revision_id: reference.revision_id,
                sha256: reference.revision_sha256.clone(),
            },
            |scene| {
                scene
                    .blocks
                    .iter()
                    .any(|block| block.id == reference.block_id)
            },
        )
    }

    fn locate(
        &mut self,
        source: &RevisionBinding,
        in_scene: impl FnMut(&crate::Scene) -> bool,
    ) -> Result<Option<(usize, usize)>> {
        let Some((index, chapter)) = self
            .manifest
            .chapters
            .iter()
            .enumerate()
            .find(|(_, chapter)| chapter.document_id == source.document_id)
        else {
            return Ok(None);
        };
        let Some(revision) = chapter.latest().filter(|revision| {
            revision.id == source.revision_id
                && revision.sha256 == source.sha256
                && revision.scene_layout_resolved()
        }) else {
            return Ok(None);
        };
        let current = match self.current.entry(chapter.document_id) {
            MapEntry::Occupied(entry) => *entry.get(),
            MapEntry::Vacant(entry) => {
                *entry.insert(match self.project.require_current(chapter, revision) {
                    Ok(()) => true,
                    Err(Error::UnindexedChapter(_)) => false,
                    Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                        false
                    }
                    Err(error) => return Err(error),
                })
            }
        };
        Ok(if current {
            revision
                .scenes
                .iter()
                .position(in_scene)
                .map(|scene| (index, scene))
        } else {
            None
        })
    }
}
