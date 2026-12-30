use super::{
    TranslationTrack,
    target_edit::{TargetRangeChange, render_target_range},
};
use crate::{Error, Project, Result, Revision, check_version, storage, write_json};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum TranslationDraftError {
    #[error("the target locale must differ from the source locale")]
    SameLocale,
    #[error("source revision {0} does not match the reviewed SHA-256")]
    WrongSourceHash(Uuid),
    #[error(
        "source revision {0} is no longer current; prepare a new intake before importing a draft"
    )]
    StaleSource(Uuid),
    #[error("a manuscript operation is pending; run plume index before importing a draft")]
    PendingSourceWrite,
    #[error("no target draft exists for source document {0} in this track")]
    MissingDraft(Uuid),
    #[error(
        "the target draft changed; inspect it and supply its exact current base UUID and SHA-256"
    )]
    StaleBase,
    #[error("invalid target draft manifest at {0}")]
    InvalidDraft(String),
    #[error("publication destination already contains different bytes: {0}")]
    PublicationConflict(PathBuf),
    #[error("the selected target blocks must be contiguous and in one target scene")]
    InvalidGroupScope,
    #[error("draft response would change Markdown structure outside its selected passage")]
    ChangesOutsideGroup,
    #[error("a scoped response must contain Markdown within a single scene")]
    InvalidFragment,
    #[error("the resulting draft exceeds the {0}-byte manuscript limit")]
    ResponseTooLarge(u64),
    #[error("the target range no longer renders the reviewed result")]
    ChangedRangeResult,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionBinding {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub sha256: ContentHash,
}

impl RevisionBinding {
    pub fn new(document_id: Uuid, revision: &Revision) -> Self {
        Self {
            document_id,
            revision_id: revision.id,
            sha256: revision.sha256.clone(),
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DraftRevision {
    pub source: RevisionBinding,
    pub target: RevisionBinding,
    pub revision: Revision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_sha256: Option<ContentHash>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_acceptance_sha256: Option<ContentHash>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DraftHistory {
    schema_version: u32,
    project_id: Uuid,
    track: String,
    source_document_id: Uuid,
    target_document_id: Uuid,
    revisions: Vec<DraftRevision>,
}

#[derive(Clone, Copy)]
pub enum TranslationArtifact {
    Alignment,
    Calibration,
    Audit,
    Repair,
    DraftProposal,
    DraftAcceptance,
    Candidate,
    Approval,
    Publication,
    FactLink,
    FactLinkWithdrawal,
}

impl TranslationArtifact {
    fn folder(self) -> &'static str {
        match self {
            Self::Alignment => "alignments",
            Self::Calibration => "calibration",
            Self::Audit => "audits",
            Self::Repair => "repairs",
            Self::DraftProposal => "draft-proposals",
            Self::DraftAcceptance => "draft-acceptances",
            Self::Candidate => "candidates",
            Self::Approval => "approvals",
            Self::Publication => "publications",
            Self::FactLink => "fact-links",
            Self::FactLinkWithdrawal => "fact-link-withdrawals",
        }
    }
}

struct NewDraft<'a> {
    origin: &'a Path,
    text: DraftText<'a>,
    repair_sha256: Option<ContentHash>,
    draft_acceptance_sha256: Option<ContentHash>,
}

enum DraftText<'a> {
    Bytes(&'a [u8]),
    Range(TargetRangeChange<'a>),
}

impl Project {
    pub fn import_translation_draft(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        base: Option<(Uuid, ContentHash)>,
        file: &Path,
    ) -> Result<DraftRevision> {
        let bytes = storage::read(file, storage::MAX_SOURCE_BYTES)?;
        self.save_translation_draft(
            track,
            source,
            base,
            NewDraft {
                origin: file,
                text: DraftText::Bytes(&bytes),
                repair_sha256: None,
                draft_acceptance_sha256: None,
            },
        )
    }

    pub fn save_repaired_translation_draft(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        base: (Uuid, ContentHash),
        text: &str,
        repair_sha256: ContentHash,
    ) -> Result<DraftRevision> {
        let origin = PathBuf::from(format!(
            "{}/repairs/{repair_sha256}.json",
            track.directory()
        ));
        self.save_translation_draft(
            track,
            source,
            Some(base),
            NewDraft {
                origin: &origin,
                text: DraftText::Bytes(text.as_bytes()),
                repair_sha256: Some(repair_sha256),
                draft_acceptance_sha256: None,
            },
        )
    }

    pub fn save_manual_translation_draft(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        base: Option<(Uuid, ContentHash)>,
        text: &str,
    ) -> Result<DraftRevision> {
        let origin = self.path(&draft_manifest(track, source.document_id))?;
        self.save_translation_draft(
            track,
            source,
            base,
            NewDraft {
                origin: &origin,
                text: DraftText::Bytes(text.as_bytes()),
                repair_sha256: None,
                draft_acceptance_sha256: None,
            },
        )
    }

    pub fn save_accepted_translation_draft(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        base: (Uuid, ContentHash),
        text: &str,
        acceptance_sha256: ContentHash,
    ) -> Result<DraftRevision> {
        let origin = PathBuf::from(format!(
            "{}/draft-acceptances/{acceptance_sha256}.json",
            track.directory()
        ));
        self.save_translation_draft(
            track,
            source,
            Some(base),
            NewDraft {
                origin: &origin,
                text: DraftText::Bytes(text.as_bytes()),
                repair_sha256: None,
                draft_acceptance_sha256: Some(acceptance_sha256),
            },
        )
    }

    pub fn save_accepted_translation_range(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        change: TargetRangeChange<'_>,
        acceptance_sha256: ContentHash,
    ) -> Result<DraftRevision> {
        let origin = PathBuf::from(format!(
            "{}/draft-acceptances/{acceptance_sha256}.json",
            track.directory()
        ));
        self.save_translation_draft(
            track,
            source,
            Some((change.target.revision_id, change.target.sha256.clone())),
            NewDraft {
                origin: &origin,
                text: DraftText::Range(change),
                repair_sha256: None,
                draft_acceptance_sha256: Some(acceptance_sha256),
            },
        )
    }

    pub fn applied_translation_draft(
        &self,
        track: &TranslationTrack,
        source_document: Uuid,
        acceptance_sha256: &ContentHash,
    ) -> Result<Option<DraftRevision>> {
        let Some(history) = self.read_draft_history(track, source_document)? else {
            return Ok(None);
        };
        let recorded = history
            .revisions
            .into_iter()
            .find(|draft| draft.draft_acceptance_sha256.as_ref() == Some(acceptance_sha256));
        if let Some(recorded) = &recorded {
            self.load_snapshot(&recorded.revision)?;
        }
        Ok(recorded)
    }

    fn save_translation_draft(
        &self,
        track: &TranslationTrack,
        source: RevisionBinding,
        base: Option<(Uuid, ContentHash)>,
        input: NewDraft<'_>,
    ) -> Result<DraftRevision> {
        if track.target == self.config().source_locale {
            return Err(TranslationDraftError::SameLocale.into());
        }
        if matches!(&input.text, DraftText::Bytes(bytes) if bytes.len() as u64 > storage::MAX_SOURCE_BYTES)
        {
            return Err(Error::TooLarge {
                path: input.origin.to_owned(),
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
        let _lock = self.lock()?;
        if self.pending_manuscript_path()?.is_some() || self.has_rename_journal()? {
            return Err(TranslationDraftError::PendingSourceWrite.into());
        }
        let (source_revision, current) = self.translation_source_revision(&source)?;
        if !current {
            return Err(TranslationDraftError::StaleSource(source.revision_id).into());
        }
        self.load_snapshot(&source_revision)?;

        let document = source.document_id;
        let relative = draft_manifest(track, document);
        let mut history = self
            .read_draft_history(track, document)?
            .unwrap_or_else(|| DraftHistory {
                schema_version: SCHEMA_VERSION,
                project_id: self.config().project_id,
                track: track.directory(),
                source_document_id: document,
                target_document_id: Uuid::new_v4(),
                revisions: Vec::new(),
            });
        let previous = history.revisions.last();
        if previous.map(|draft| (draft.target.revision_id, &draft.target.sha256))
            != base.as_ref().map(|(id, hash)| (*id, hash))
        {
            return Err(TranslationDraftError::StaleBase.into());
        }
        let revision = match input.text {
            DraftText::Bytes(bytes) => {
                if let Some(previous) = previous
                    && previous.source == source
                    && previous.revision.scene_separator == self.config().scene_separator
                    && previous.target.sha256 == ContentHash::of(bytes)
                {
                    self.load_snapshot(&previous.revision)?;
                    return Ok(history.revisions.pop().expect("draft exists"));
                }
                self.record_revision(input.origin, bytes, previous.map(|draft| &draft.revision))?
            }
            DraftText::Range(change) => {
                let previous = previous
                    .filter(|draft| {
                        draft.source == source
                            && &draft.target == change.target
                            && draft.revision.scene_separator == self.config().scene_separator
                    })
                    .ok_or(TranslationDraftError::StaleBase)?;
                let text = self.load_snapshot(&previous.revision)?;
                let rendered = render_target_range(
                    previous.target.document_id,
                    &previous.revision,
                    &text,
                    change.scene_id,
                    change.range,
                    change.replacement,
                )?;
                if &ContentHash::of(rendered.text.as_bytes()) != change.result_sha256 {
                    return Err(TranslationDraftError::ChangedRangeResult.into());
                }
                let revision = self.new_revision(
                    &rendered.text,
                    Some(previous.revision.id),
                    rendered.scenes,
                    rendered.diagnostics,
                    rendered.manual_scene_starts,
                )?;
                self.store_snapshot(&revision, rendered.text.as_bytes())?;
                revision
            }
        };
        let target = RevisionBinding::new(history.target_document_id, &revision);
        let draft = DraftRevision {
            source,
            target,
            revision,
            repair_sha256: input.repair_sha256,
            draft_acceptance_sha256: input.draft_acceptance_sha256,
        };
        self.ensure_track_directory(track)?;
        for directory in [
            format!("{}/drafts", track.directory()),
            draft_directory(track, document),
        ] {
            storage::mkdir(&self.path(&directory)?)?;
        }
        let path = self.path(&relative)?;
        let replace = previous.is_some();
        history.revisions.push(draft);
        write_json(&path, &history, replace)?;
        storage::sync_parent(&path)?;
        Ok(history.revisions.pop().expect("draft was recorded"))
    }

    pub fn translation_draft(
        &self,
        track: &TranslationTrack,
        source_document: Uuid,
        revision: Option<Uuid>,
    ) -> Result<(DraftRevision, bool, String)> {
        let mut history = self
            .read_draft_history(track, source_document)?
            .ok_or(TranslationDraftError::MissingDraft(source_document))?;
        let head = history.revisions.len() - 1;
        let index = match revision {
            Some(id) => history
                .revisions
                .iter()
                .position(|draft| draft.target.revision_id == id)
                .ok_or(Error::UnknownRevision(id))?,
            None => head,
        };
        let draft = history.revisions.swap_remove(index);
        let text = self.load_snapshot(&draft.revision)?;
        Ok((draft, index == head, text))
    }

    /// The source documents that have a target draft in this track.
    pub fn translated_documents(&self, track: &TranslationTrack) -> Result<Vec<Uuid>> {
        let mut documents: Vec<Uuid> = self
            .folder_names(&format!("{}/drafts", track.directory()))?
            .iter()
            .filter_map(|name| name.parse().ok())
            .collect();
        documents.sort_unstable();
        Ok(documents)
    }

    /// The tracks that have a target draft, by locale and then edition.
    pub fn translation_tracks(&self) -> Result<Vec<TranslationTrack>> {
        let mut tracks = Vec::new();
        for locale in self.folder_names("translations")? {
            let Ok(target) = locale.parse::<Locale>() else {
                continue;
            };
            tracks.push(TranslationTrack {
                target: target.clone(),
                name: None,
            });
            for edition in self.folder_names(&format!("translations/{locale}/editions"))? {
                if let Ok(name) = edition.parse() {
                    tracks.push(TranslationTrack {
                        target: target.clone(),
                        name: Some(name),
                    });
                }
            }
        }
        let mut drafted = Vec::new();
        for track in tracks {
            if !self.translated_documents(&track)?.is_empty() {
                drafted.push(track);
            }
        }
        Ok(drafted)
    }

    fn folder_names(&self, relative: &str) -> Result<Vec<String>> {
        let path = self.path(relative)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in storage::at(&path, fs::read_dir(&path))? {
            let entry = storage::at(&path, entry)?;
            if storage::at(&path, entry.file_type())?.is_dir()
                && let Ok(name) = entry.file_name().into_string()
            {
                names.push(name);
            }
        }
        names.sort_unstable();
        Ok(names)
    }

    pub fn translation_source_revision(
        &self,
        source: &RevisionBinding,
    ) -> Result<(Revision, bool)> {
        let chapter = self
            .manifest()?
            .chapters
            .into_iter()
            .find(|chapter| chapter.document_id == source.document_id)
            .ok_or(Error::UnknownDocument(source.document_id))?;
        let index = chapter
            .revisions
            .iter()
            .position(|revision| revision.id == source.revision_id)
            .ok_or(Error::UnknownRevision(source.revision_id))?;
        let revision = &chapter.revisions[index];
        if revision.sha256 != source.sha256 {
            return Err(TranslationDraftError::WrongSourceHash(source.revision_id).into());
        }
        if !revision.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(revision.id));
        }
        let current = if index + 1 == chapter.revisions.len() {
            match self.require_current(&chapter, revision) {
                Ok(()) => true,
                Err(Error::UnindexedChapter(_)) => false,
                Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => false,
                Err(error) => return Err(error),
            }
        } else {
            false
        };
        Ok((Revision::clone(&chapter.revisions[index]), current))
    }

    pub fn store_translation_artifact(
        &self,
        track: &TranslationTrack,
        kind: TranslationArtifact,
        value: &impl Serialize,
    ) -> Result<(PathBuf, ContentHash)> {
        self.store_translation_json(track, kind.folder(), value)
    }

    /// Build and record a release artifact while the source, canon and audit heads are stable.
    pub fn store_translation_release<T: Serialize, E: From<Error>>(
        &self,
        track: &TranslationTrack,
        kind: TranslationArtifact,
        build: impl FnOnce() -> std::result::Result<T, E>,
    ) -> std::result::Result<(PathBuf, ContentHash, T), E> {
        let _lock = self.lock()?;
        let artifact = build()?;
        let (path, sha256) = self.write_translation_json(track, kind.folder(), &artifact)?;
        Ok((path, sha256, artifact))
    }

    pub fn translation_artifact_hash(value: &impl Serialize) -> Result<ContentHash> {
        Ok(ContentHash::of(&crate::json_bytes(value)?))
    }

    pub fn load_translation_artifact<T: DeserializeOwned>(
        &self,
        track: &TranslationTrack,
        kind: TranslationArtifact,
        hash: &ContentHash,
    ) -> Result<T> {
        let path = self.path(&format!(
            "{}/{}/{hash}.json",
            track.directory(),
            kind.folder()
        ))?;
        let bytes = storage::read(&path, storage::MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *hash {
            return Err(Error::CorruptSnapshot(hash.clone()));
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn translation_artifact_ids(
        &self,
        track: &TranslationTrack,
        kind: TranslationArtifact,
    ) -> Result<Vec<ContentHash>> {
        let path = self.path(&format!("{}/{}", track.directory(), kind.folder()))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in storage::at(&path, fs::read_dir(&path))? {
            let entry = storage::at(&path, entry)?;
            if let Some(hash) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse::<ContentHash>().ok())
            {
                ids.push(hash);
            }
        }
        ids.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
        Ok(ids)
    }

    pub fn write_translation_output(&self, path: &Path, text: &str) -> Result<PathBuf> {
        let path = storage::at(path, std::path::absolute(path))?;
        match storage::metadata(&path)? {
            Some(_) if storage::read(&path, storage::MAX_SOURCE_BYTES)? != text.as_bytes() => {
                return Err(TranslationDraftError::PublicationConflict(path).into());
            }
            Some(_) => {}
            None => {
                storage::write(&path, text.as_bytes(), false)?;
            }
        }
        storage::sync_parent(&path)?;
        storage::at(&path, path.canonicalize())
    }

    fn read_draft_history(
        &self,
        track: &TranslationTrack,
        document: Uuid,
    ) -> Result<Option<DraftHistory>> {
        let relative = draft_manifest(track, document);
        let path = self.path(&relative)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let history: DraftHistory =
            serde_json::from_slice(&storage::read(&path, storage::MAX_METADATA_BYTES)?)?;
        check_version("target draft manifest", history.schema_version)?;
        let mut seen = std::collections::HashSet::new();
        let mut parent = None;
        if history.project_id != self.config().project_id
            || history.track != track.directory()
            || history.source_document_id != document
            || history.revisions.is_empty()
            || history.revisions.iter().any(|draft| {
                let expected_parent = parent.replace(draft.revision.id);
                draft.source.document_id != document
                    || draft.target
                        != RevisionBinding::new(history.target_document_id, &draft.revision)
                    || !seen.insert(draft.revision.id)
                    || draft.revision.parent_revision_id != expected_parent
                    || (draft.repair_sha256.is_some() && draft.draft_acceptance_sha256.is_some())
            })
        {
            return Err(TranslationDraftError::InvalidDraft(relative).into());
        }
        Ok(Some(history))
    }
}

fn draft_directory(track: &TranslationTrack, document: Uuid) -> String {
    format!("{}/drafts/{document}", track.directory())
}

fn draft_manifest(track: &TranslationTrack, document: Uuid) -> String {
    format!("{}/manifest.json", draft_directory(track, document))
}
