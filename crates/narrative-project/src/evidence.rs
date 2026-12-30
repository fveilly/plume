use crate::{Error, Manifest, Project, Result};
use narrative_core::SourceRef;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, hash_map::Entry},
    io,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceState {
    Current,
    Stale,
    Unresolved,
}

pub(super) struct Evidence<'a> {
    project: &'a Project,
    manifest: Manifest,
    snapshots: HashMap<(Uuid, Uuid), Option<String>>,
    current: HashMap<Uuid, bool>,
}

impl<'a> Evidence<'a> {
    pub fn new(project: &'a Project) -> Result<Self> {
        Ok(Self::at_manifest(project, project.manifest()?))
    }

    pub(crate) fn at_manifest(project: &'a Project, manifest: Manifest) -> Self {
        Self {
            project,
            manifest,
            snapshots: HashMap::new(),
            current: HashMap::new(),
        }
    }

    pub(crate) fn with_staged_documents(
        mut self,
        documents: impl IntoIterator<Item = Uuid>,
    ) -> Self {
        self.current
            .extend(documents.into_iter().map(|id| (id, true)));
        self
    }

    pub fn state(&mut self, reference: &SourceRef) -> Result<ReferenceState> {
        self.check_span(reference, None)
    }

    /// The passage as it stands now. A passage whose whole paragraph reads the same in the
    /// current revision still says what it said, so an edit elsewhere in the chapter does not
    /// touch it.
    pub(crate) fn carried(&mut self, reference: &SourceRef) -> Result<Option<SourceRef>> {
        match self.state(reference)? {
            ReferenceState::Current => return Ok(Some(reference.clone())),
            ReferenceState::Unresolved => return Ok(None),
            ReferenceState::Stale => {}
        }
        let carried = self
            .manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == reference.document_id)
            .and_then(|chapter| {
                let before = chapter.revision(reference.revision_id)?;
                crate::knowledge::carry_span(before, chapter.latest()?, reference)
            });
        match carried {
            Some(source) if self.state(&source)? == ReferenceState::Current => Ok(Some(source)),
            _ => Ok(None),
        }
    }

    pub(crate) fn state_with_quote(
        &mut self,
        reference: &SourceRef,
        quote: &str,
    ) -> Result<ReferenceState> {
        self.check_span(reference, Some(quote))
    }

    fn check_span(&mut self, reference: &SourceRef, quote: Option<&str>) -> Result<ReferenceState> {
        let active = self
            .manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == reference.document_id);
        let Some(chapter) = active.or_else(|| {
            self.manifest
                .archived_chapters
                .iter()
                .find(|chapter| chapter.document_id == reference.document_id)
        }) else {
            return Ok(ReferenceState::Unresolved);
        };
        let Some(revision) = chapter
            .revision(reference.revision_id)
            .filter(|revision| revision.sha256 == reference.revision_sha256)
        else {
            return Ok(ReferenceState::Unresolved);
        };
        let Some(block) = revision
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .find(|block| block.id == reference.block_id)
        else {
            return Ok(ReferenceState::Unresolved);
        };
        let range = reference.byte_range;
        if range.start < block.byte_range.start
            || range.end > block.byte_range.end
            || range.start >= range.end
        {
            return Ok(ReferenceState::Unresolved);
        }
        let snapshot = match self.snapshots.entry((chapter.document_id, revision.id)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(match self.project.load_snapshot(revision) {
                Ok(text) => Some(text),
                Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            }),
        };
        if snapshot
            .as_deref()
            .and_then(|text| range.slice(text))
            .is_none_or(|span| quote.is_some_and(|expected| span != expected))
        {
            return Ok(ReferenceState::Unresolved);
        }
        if active.is_none()
            || !chapter
                .latest()
                .is_some_and(|latest| latest.id == revision.id)
        {
            return Ok(ReferenceState::Stale);
        }
        let current = match self.current.entry(chapter.document_id) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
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
            ReferenceState::Current
        } else {
            ReferenceState::Stale
        })
    }
}
