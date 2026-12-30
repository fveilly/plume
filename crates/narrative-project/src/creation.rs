mod scene;

use crate::{
    Chapter, Error, Manifest, Project, Result, Revision, RevisionBinding,
    authoring::{EditScope, EditTarget, FormatVersion, Snapshot, StagedAuthoringText},
    manuscript::{PendingChapterCreation, Receipt, latest},
    markdown,
    organization::check_registered_name,
    storage, utf8,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

pub enum CreationPlacement {
    Chapter {
        file_name: String,
        after_document_id: Option<Uuid>,
    },
    Scene {
        base: RevisionBinding,
        after_scene_id: Option<Uuid>,
    },
}

#[derive(Debug, Serialize)]
pub struct CreationGrant {
    pub grant_sha256: ContentHash,
    pub scope: EditScope,
}

#[derive(Debug, Serialize)]
pub struct CreationReview {
    pub proposal_sha256: ContentHash,
    pub scope: EditScope,
    pub chapter: usize,
    pub scene: Option<usize>,
    pub file_name: String,
    pub insertion: ByteRange,
    pub inserted_text: String,
    pub result_sha256: ContentHash,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CreationApplied {
    pub proposal_sha256: ContentHash,
    pub document_id: Uuid,
    pub scene_id: Option<Uuid>,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredGrant {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    config_sha256: ContentHash,
    scope: EditScope,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCreation {
    schema_version: FormatVersion<1>,
    grant_sha256: ContentHash,
    markdown: String,
    result_sha256: ContentHash,
}

struct PreparedCreation {
    chapter_index: usize,
    scene_index: Option<usize>,
    file_name: String,
    insertion: ByteRange,
    text: String,
    revision: Revision,
}

impl Project {
    pub fn create_blank_chapter(&self, document_id: Uuid, file_name: &str) -> Result<()> {
        let file_name = &self.chapter_name(file_name)?;
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        self.require_creation_ready()?;
        let mut manifest = self.manifest()?;
        if let Some(chapter) = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
        {
            return if chapter.file_name == *file_name
                && chapter.revisions.first().is_some_and(|revision| {
                    revision.sha256 == ContentHash::of(b"") && revision.applied_patch_id.is_none()
                }) {
                Ok(())
            } else {
                Err(Error::InvalidCreationTarget)
            };
        }

        let after_document_id = manifest.chapters[self.book_span(&manifest, file_name)]
            .last()
            .map(|chapter| chapter.document_id);
        self.check_new_chapter(&manifest, document_id, file_name, after_document_id)?;
        let expected_manifest_sha256 = self.history_sha256(&manifest, file_name)?;
        let scenes = markdown::parse("", &self.config.scene_separator);
        let revision = self.new_revision("", None, scenes, Vec::new(), None)?;
        let receipt = Receipt {
            patch_id: None,
            document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
        };
        self.commit_chapter_creation_locked(
            &mut manifest,
            "",
            PendingChapterCreation {
                schema_version: SCHEMA_VERSION,
                receipt,
                expected_manifest_sha256,
                after_document_id,
                file_name: file_name.clone(),
                revision,
            },
        )?;
        Ok(())
    }

    pub fn validate_generated_unit(
        &self,
        markdown: &str,
        scene_count: Option<usize>,
    ) -> Result<()> {
        let scenes = markdown::parse(markdown, &self.config.scene_separator);
        if scenes.is_empty()
            || scene_count.is_some_and(|count| scenes.len() != count)
            || scenes.iter().any(|scene| scene.blocks.is_empty())
        {
            return Err(Error::InvalidCreatedScene);
        }
        Ok(())
    }

    pub fn authoring_creation_context(
        &self,
        grant_sha256: &ContentHash,
        candidate: Option<&ContentHash>,
    ) -> Result<(EditScope, Option<StagedAuthoringText>)> {
        self.require_creation_ready()?;
        let grant = self.read_creation_grant(grant_sha256)?;
        let manifest = self.manifest()?;
        self.check_creation_grant(&manifest, &grant)?;
        match &grant.scope.target {
            EditTarget::NewChapter {
                document_id,
                file_name,
                after_document_id,
                ..
            } => {
                self.check_new_chapter(&manifest, *document_id, file_name, *after_document_id)?;
            }
            EditTarget::NewScene {
                base,
                after_scene_id,
                ..
            } if base.working.is_none() => {
                let (_, revision, _) = self.creation_scene_base(&manifest, &base.saved)?;
                scene::position(revision, *after_scene_id)?;
            }
            _ => return Err(Error::InvalidCreationTarget),
        }
        let candidate = candidate
            .map(|id| -> Result<_> {
                let stored: StoredCreation = self.read_authoring_record("creation", id)?;
                if stored.grant_sha256 != *grant_sha256 {
                    return Err(Error::InvalidCreationTarget);
                }
                self.prepare_creation(&manifest, &grant, &stored.markdown)?
                    .check_result(&stored)?;
                let content_sha256 = ContentHash::of(stored.markdown.as_bytes());
                Ok(StagedAuthoringText {
                    text: stored.markdown,
                    content_sha256,
                })
            })
            .transpose()?;
        Ok((grant.scope, candidate))
    }

    pub fn reserve_creation(&self, placement: CreationPlacement) -> Result<CreationGrant> {
        let _lock = self.lock()?;
        self.require_creation_ready()?;
        let manifest = self.manifest()?;
        let target = match placement {
            CreationPlacement::Chapter {
                file_name,
                after_document_id,
            } => {
                let document_id = Uuid::new_v4();
                let file_name = self.chapter_name(&file_name)?;
                self.check_new_chapter(&manifest, document_id, &file_name, after_document_id)?;
                EditTarget::NewChapter {
                    document_id,
                    after_document_id,
                    expected_manifest_sha256: self.history_sha256(&manifest, &file_name)?,
                    file_name,
                }
            }
            CreationPlacement::Scene {
                base,
                after_scene_id,
            } => {
                let (_, revision, file_name) = self.creation_scene_base(&manifest, &base)?;
                scene::position(revision, after_scene_id)?;
                EditTarget::NewScene {
                    base: Snapshot {
                        saved: base,
                        working: None,
                    },
                    scene_id: Uuid::new_v4(),
                    after_scene_id,
                    expected_manifest_sha256: self.history_sha256(&manifest, file_name)?,
                }
            }
        };
        let scope = EditScope {
            id: Uuid::new_v4(),
            target,
        };
        let record = StoredGrant {
            schema_version: FormatVersion,
            project_id: self.config.project_id,
            config_sha256: self.creation_config_sha256()?,
            scope: scope.clone(),
        };
        self.prepare_authoring_storage()?;
        let grant_sha256 = self.write_authoring_record("creation-grant", &record)?;
        Ok(CreationGrant {
            grant_sha256,
            scope,
        })
    }

    pub fn propose_creation_from(
        &self,
        grant: &ContentHash,
        path: &Path,
    ) -> Result<CreationReview> {
        let bytes = storage::read(path, storage::MAX_SOURCE_BYTES)?;
        self.propose_creation(grant, utf8(path, &bytes)?)
    }

    pub fn propose_creation(
        &self,
        grant_sha256: &ContentHash,
        markdown: &str,
    ) -> Result<CreationReview> {
        let _lock = self.lock()?;
        self.require_creation_ready()?;
        let grant = self.read_creation_grant(grant_sha256)?;
        let manifest = self.manifest()?;
        let prepared = self.prepare_creation(&manifest, &grant, markdown)?;
        let record = StoredCreation {
            schema_version: FormatVersion,
            grant_sha256: grant_sha256.clone(),
            markdown: markdown.to_owned(),
            result_sha256: prepared.revision.sha256.clone(),
        };
        let id = self.write_authoring_record("creation", &record)?;
        let first = self.book_span(&manifest, &prepared.file_name).start;
        Ok(prepared.review(first, id, grant.scope))
    }

    pub fn inspect_creation(&self, id: &ContentHash) -> Result<CreationReview> {
        self.require_creation_ready()?;
        let (record, grant) = self.read_creation(id)?;
        let manifest = self.manifest()?;
        let prepared = self.prepare_creation(&manifest, &grant, &record.markdown)?;
        prepared.check_result(&record)?;
        let first = self.book_span(&manifest, &prepared.file_name).start;
        Ok(prepared.review(first, id.clone(), grant.scope))
    }

    pub fn apply_creation(&self, id: &ContentHash) -> Result<CreationApplied> {
        self.apply_creation_checked(id, || Ok(()))
    }

    pub fn apply_scene_creation(&self, id: &ContentHash) -> Result<CreationApplied> {
        let (_, grant) = self.read_creation(id)?;
        if !matches!(grant.scope.target, EditTarget::NewScene { .. }) {
            return Err(Error::InvalidCreationTarget);
        }
        self.apply_creation(id)
    }

    /// Validate additional workflow inputs under the write lock before a new commit.
    pub fn apply_creation_checked<E: From<Error>>(
        &self,
        id: &ContentHash,
        check: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<CreationApplied, E> {
        let _lock = self.lock()?;
        self.creation_config_sha256()?;
        let (record, grant) = self.read_creation(id)?;
        let (document_id, scene_id) = creation_ids(&grant.scope.target)?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        if let Some(revision) = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .and_then(|chapter| {
                chapter
                    .revisions
                    .iter()
                    .find(|revision| revision.applied_patch_id.as_ref() == Some(id))
            })
        {
            if revision.sha256 != record.result_sha256
                || scene_id.is_some_and(|id| !revision.scenes.iter().any(|scene| scene.id == id))
            {
                return Err(Error::InvalidCreationTarget.into());
            }
            return Ok(CreationApplied {
                proposal_sha256: id.clone(),
                document_id,
                scene_id,
                revision_id: revision.id,
                revision_sha256: revision.sha256.clone(),
            });
        }
        check()?;
        let mut prepared = self.prepare_creation(&manifest, &grant, &record.markdown)?;
        prepared.check_result(&record)?;
        prepared.revision.applied_patch_id = Some(id.clone());
        let receipt = match grant.scope.target {
            EditTarget::NewChapter {
                file_name,
                after_document_id,
                expected_manifest_sha256,
                ..
            } => {
                let receipt = Receipt {
                    patch_id: Some(id.clone()),
                    document_id,
                    revision_id: prepared.revision.id,
                    revision_sha256: prepared.revision.sha256.clone(),
                };
                self.commit_chapter_creation_locked(
                    &mut manifest,
                    &prepared.text,
                    PendingChapterCreation {
                        schema_version: SCHEMA_VERSION,
                        receipt,
                        expected_manifest_sha256,
                        after_document_id,
                        file_name,
                        revision: prepared.revision,
                    },
                )?
            }
            EditTarget::NewScene { .. } => self.commit_write_locked(
                &mut manifest,
                prepared.chapter_index,
                &prepared.text,
                prepared.revision,
                false,
                Some(id.clone()),
            )?,
            EditTarget::Ranges { .. } | EditTarget::TranslationRange { .. } => {
                return Err(Error::InvalidCreationTarget.into());
            }
        };
        Ok(CreationApplied {
            proposal_sha256: id.clone(),
            document_id,
            scene_id,
            revision_id: receipt.revision_id,
            revision_sha256: receipt.revision_sha256,
        })
    }

    fn prepare_creation(
        &self,
        manifest: &Manifest,
        grant: &StoredGrant,
        markdown: &str,
    ) -> Result<PreparedCreation> {
        self.check_creation_grant(manifest, grant)?;
        use EditTarget as Target;
        match &grant.scope.target {
            Target::NewChapter {
                document_id,
                after_document_id,
                file_name,
                ..
            } => {
                let chapter_index =
                    self.check_new_chapter(manifest, *document_id, file_name, *after_document_id)?;
                self.check_creation_size(file_name, markdown.len())?;
                let scenes = markdown::parse(markdown, &self.config.scene_separator);
                let revision = self.new_revision(markdown, None, scenes, Vec::new(), None)?;
                Ok(PreparedCreation {
                    chapter_index,
                    scene_index: None,
                    file_name: file_name.clone(),
                    insertion: (0..markdown.len()).into(),
                    text: markdown.to_owned(),
                    revision,
                })
            }
            Target::NewScene {
                base,
                scene_id,
                after_scene_id,
                ..
            } if base.working.is_none() => {
                let (chapter_index, revision, file_name) =
                    self.creation_scene_base(manifest, &base.saved)?;
                let source = self.load_snapshot(revision)?;
                let scene_index = scene::position(revision, *after_scene_id)?;
                self.check_creation_size(file_name, source.len().saturating_add(markdown.len()))?;
                let draft = scene::insert(&source, revision, scene_index, *scene_id, markdown)?;
                self.check_creation_size(file_name, draft.text.len())?;
                Self::verify_passage_locks(
                    &self.protected_blocks(base.saved.document_id, revision)?,
                    &draft.scenes,
                )?;
                let result = self.new_revision(
                    &draft.text,
                    Some(revision.id),
                    draft.scenes,
                    Vec::new(),
                    draft.manual_starts,
                )?;
                Ok(PreparedCreation {
                    chapter_index,
                    scene_index: Some(draft.index),
                    file_name: file_name.to_owned(),
                    insertion: draft.insertion,
                    text: draft.text,
                    revision: result,
                })
            }
            _ => Err(Error::InvalidCreationTarget),
        }
    }

    fn check_creation_grant(&self, manifest: &Manifest, grant: &StoredGrant) -> Result<()> {
        use EditTarget as Target;
        let (expected, file_name) = match &grant.scope.target {
            Target::NewChapter {
                expected_manifest_sha256,
                file_name,
                ..
            } => (expected_manifest_sha256, file_name.as_str()),
            Target::NewScene {
                expected_manifest_sha256,
                base,
                ..
            } => (
                expected_manifest_sha256,
                manifest
                    .chapters
                    .iter()
                    .find(|chapter| chapter.document_id == base.saved.document_id)
                    .map(|chapter| chapter.file_name.as_str())
                    .ok_or(Error::StaleCreation)?,
            ),
            Target::Ranges { .. } | Target::TranslationRange { .. } => {
                return Err(Error::InvalidCreationTarget);
            }
        };
        if !self.is_history(manifest, file_name, expected)?
            || self.creation_config_sha256()? != grant.config_sha256
        {
            return Err(Error::StaleCreation);
        }
        Ok(())
    }

    fn check_new_chapter(
        &self,
        manifest: &Manifest,
        id: Uuid,
        file_name: &str,
        after: Option<Uuid>,
    ) -> Result<usize> {
        if manifest
            .chapters
            .iter()
            .chain(&manifest.archived_chapters)
            .any(|chapter| chapter.document_id == id)
        {
            return Err(Error::InvalidCreationTarget);
        }
        check_registered_name(&manifest.chapters, id, file_name)?;
        self.creation_destination(file_name, false)?;
        self.chapter_position(manifest, file_name, after)
    }

    fn creation_scene_base<'a>(
        &self,
        manifest: &'a Manifest,
        base: &RevisionBinding,
    ) -> Result<(usize, &'a Revision, &'a str)> {
        let (index, chapter) = manifest
            .chapters
            .iter()
            .enumerate()
            .find(|(_, chapter)| chapter.document_id == base.document_id)
            .ok_or(Error::UnknownDocument(base.document_id))?;
        let revision = latest(chapter)?;
        if revision.id != base.revision_id || revision.sha256 != base.sha256 {
            return Err(Error::StaleRevision {
                requested: base.revision_id,
                current: revision.id,
            });
        }
        self.require_current(chapter, revision)?;
        if !revision.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(revision.id));
        }
        Ok((index, revision, &chapter.file_name))
    }

    fn require_creation_ready(&self) -> Result<()> {
        if self.pending_manuscript_path()?.is_some() || self.has_rename_journal()? {
            return Err(Error::CreationPendingWrite);
        }
        Ok(())
    }

    fn check_creation_size(&self, file_name: &str, length: usize) -> Result<()> {
        if length as u64 > storage::MAX_SOURCE_BYTES {
            return Err(Error::TooLarge {
                path: self.manuscript_path(file_name)?,
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
        Ok(())
    }

    fn creation_config_sha256(&self) -> Result<ContentHash> {
        let current = self.reopen()?;
        let bytes = serde_json::to_vec(&self.config)?;
        if serde_json::to_vec(&current.config)? != bytes {
            return Err(Error::StaleCreation);
        }
        Ok(ContentHash::of(&bytes))
    }

    fn read_creation_grant(&self, grant_sha256: &ContentHash) -> Result<StoredGrant> {
        let grant: StoredGrant = self.read_authoring_record("creation-grant", grant_sha256)?;
        if grant.project_id != self.config.project_id {
            return Err(Error::InvalidCreationTarget);
        }
        Ok(grant)
    }

    fn read_creation(&self, id: &ContentHash) -> Result<(StoredCreation, StoredGrant)> {
        let stored: StoredCreation = self.read_authoring_record("creation", id)?;
        let grant = self.read_creation_grant(&stored.grant_sha256)?;
        Ok((stored, grant))
    }
}

impl PreparedCreation {
    fn review(
        self,
        first: usize,
        proposal_sha256: ContentHash,
        scope: EditScope,
    ) -> CreationReview {
        CreationReview {
            proposal_sha256,
            scope,
            chapter: self.chapter_index - first + 1,
            scene: self.scene_index.map(|index| index + 1),
            file_name: self.file_name,
            insertion: self.insertion,
            inserted_text: self.text[self.insertion.start..self.insertion.end].to_owned(),
            result_sha256: self.revision.sha256,
        }
    }

    fn check_result(&self, record: &StoredCreation) -> Result<()> {
        if self.revision.sha256 != record.result_sha256 {
            return Err(Error::StaleCreation);
        }
        Ok(())
    }
}

fn creation_ids(target: &EditTarget) -> Result<(Uuid, Option<Uuid>)> {
    match target {
        EditTarget::NewChapter { document_id, .. } => Ok((*document_id, None)),
        EditTarget::NewScene { base, scene_id, .. } => {
            Ok((base.saved.document_id, Some(*scene_id)))
        }
        EditTarget::Ranges { .. } | EditTarget::TranslationRange { .. } => {
            Err(Error::InvalidCreationTarget)
        }
    }
}

impl Project {
    /// Where a new chapter goes: after another one of its book, or first in it.
    pub(super) fn chapter_position(
        &self,
        manifest: &Manifest,
        file_name: &str,
        after: Option<Uuid>,
    ) -> Result<usize> {
        let span = self.book_span(manifest, file_name);
        after.map_or(Ok(span.start), |id| {
            manifest.chapters[span.clone()]
                .iter()
                .position(|chapter| chapter.document_id == id)
                .map(|index| span.start + index + 1)
                .ok_or(Error::UnknownDocument(id))
        })
    }

    /// Identifies the history of the book a chapter belongs to. Changes in the
    /// other books of a saga leave it as it is.
    pub(super) fn history_sha256(
        &self,
        manifest: &Manifest,
        file_name: &str,
    ) -> Result<ContentHash> {
        self.own_history(manifest, file_name).sha256()
    }

    pub(super) fn is_history(
        &self,
        manifest: &Manifest,
        file_name: &str,
        sha256: &ContentHash,
    ) -> Result<bool> {
        self.own_history(manifest, file_name).is(sha256)
    }

    fn own_history(&self, manifest: &Manifest, file_name: &str) -> Manifest {
        match self.book_named(file_name) {
            None => manifest.clone(),
            Some(book) => {
                let own = |chapters: &[Chapter]| -> Vec<Chapter> {
                    chapters
                        .iter()
                        .filter(|chapter| {
                            self.book_named(&chapter.file_name)
                                .is_some_and(|other| other.id == book.id)
                        })
                        .cloned()
                        .collect()
                };
                Manifest {
                    schema_version: manifest.schema_version,
                    chapters: own(&manifest.chapters),
                    archived_chapters: own(&manifest.archived_chapters),
                }
            }
        }
    }
}
