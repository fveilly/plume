pub(crate) mod drafts;
pub(crate) mod glossary;
pub(crate) mod target_edit;

use crate::{
    Error, FrozenChapter, Project, Result, check_metadata_size, check_version, json_bytes,
    storage::{self, MAX_METADATA_BYTES, MAX_SOURCE_BYTES},
    utf8, windows_device_name,
};
use narrative_core::{ContentHash, Locale, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const APPROVALS: &str = ".narrative/source-approvals";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(try_from = "String")]
pub struct TrackName(String);

impl TryFrom<String> for TrackName {
    type Error = &'static str;

    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        value.parse()
    }
}

impl FromStr for TrackName {
    type Err = &'static str;

    fn from_str(name: &str) -> std::result::Result<Self, Self::Err> {
        if name.is_empty()
            || name.len() > 64
            || name.starts_with('-')
            || name.ends_with('-')
            || name
                .bytes()
                .any(|byte| !matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            || windows_device_name(name)
        {
            return Err(
                "expected a portable track name, such as revised-edition (up to 64 lowercase letters, digits or hyphens)",
            );
        }
        Ok(Self(name.to_owned()))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TranslationTrack {
    pub target: Locale,
    #[serde(rename = "edition")]
    pub name: Option<TrackName>,
}

impl From<Locale> for TranslationTrack {
    fn from(target: Locale) -> Self {
        Self { target, name: None }
    }
}

impl TranslationTrack {
    pub fn reference_path(&self, kind: TranslationReference) -> String {
        format!("{}/{}", self.directory(), kind.file_name())
    }

    fn locale_directory(&self) -> String {
        format!("translations/{}", self.target)
    }

    fn directory(&self) -> String {
        let locale = self.locale_directory();
        match &self.name {
            Some(name) => format!("{locale}/editions/{}", name.0),
            None => locale,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationReference {
    TrackRules,
    Policy,
    Style,
    Glossary,
    LegacyGlossary,
    Decisions,
}

impl TranslationReference {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::TrackRules => "track.json",
            Self::Policy => "POLICY.md",
            Self::Style => "STYLE.md",
            Self::Glossary => "glossary.json",
            Self::LegacyGlossary => "glossary.tsv",
            Self::Decisions => "decisions.md",
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceApproval {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub source_locale: Locale,
    pub approved_by: String,
    pub approved_at_unix_ms: u64,
    #[serde(skip)]
    locale_specific_path: bool,
}

impl SourceApproval {
    pub fn relative_path(&self) -> String {
        approval_path(
            self.document_id,
            self.revision_id,
            self.locale_specific_path.then_some(&self.source_locale),
        )
    }
}

impl Project {
    pub fn approve_translation_source(
        &self,
        document_id: Uuid,
        revision_id: Uuid,
        revision_sha256: &ContentHash,
        actor: &str,
    ) -> Result<SourceApproval> {
        let actor = actor.trim();
        if actor.is_empty() {
            return Err(Error::MissingSourceApprover);
        }
        let _lock = self.lock()?;
        let project = self.reopen()?;
        if project.pending_manuscript_path()?.is_some() || project.has_rename_journal()? {
            return Err(Error::SourceApprovalPendingWrite);
        }
        let chapter = project
            .manifest()?
            .chapters
            .into_iter()
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        let frozen = project.freeze_chapter(chapter)?;
        let revision = frozen.revision();
        if revision.id != revision_id {
            return Err(Error::StaleRevision {
                requested: revision_id,
                current: revision.id,
            });
        }
        if revision.sha256 != *revision_sha256 {
            return Err(Error::SourceApprovalHashMismatch(revision_id));
        }
        if let Some((approval, _)) = project.translation_source_approval(&frozen)? {
            return Ok(approval);
        }

        let approval = SourceApproval {
            schema_version: SCHEMA_VERSION,
            project_id: project.config.project_id,
            document_id,
            revision_id,
            revision_sha256: revision_sha256.clone(),
            source_locale: project.config.source_locale.clone(),
            approved_by: actor.to_owned(),
            approved_at_unix_ms: approval_time(),
            locale_specific_path: storage::metadata(&project.path(&approval_path(
                document_id,
                revision_id,
                None,
            ))?)?
            .is_some(),
        };
        for directory in [APPROVALS.to_owned(), format!("{APPROVALS}/{document_id}")] {
            storage::mkdir(&project.path(&directory)?)?;
        }
        super::write_json(&project.path(&approval.relative_path())?, &approval, false)?;
        Ok(approval)
    }

    pub fn translation_source_approval(
        &self,
        frozen: &FrozenChapter,
    ) -> Result<Option<(SourceApproval, ContentHash)>> {
        self.source_approval_for(frozen.chapter().document_id, frozen.revision())
    }

    pub(super) fn source_approval_for(
        &self,
        document_id: Uuid,
        revision: &crate::Revision,
    ) -> Result<Option<(SourceApproval, ContentHash)>> {
        for locale in [None, Some(&self.config.source_locale)] {
            let path = self.path(&approval_path(document_id, revision.id, locale))?;
            if storage::metadata(&path)?.is_none() {
                continue;
            }
            let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
            let mut approval: SourceApproval = serde_json::from_slice(&bytes)?;
            check_version("source approval", approval.schema_version)?;
            if approval.project_id != self.config.project_id
                || approval.document_id != document_id
                || approval.revision_id != revision.id
                || approval.revision_sha256 != revision.sha256
                || approval.approved_by.trim().is_empty()
                || locale.is_some_and(|locale| approval.source_locale != *locale)
            {
                return Err(Error::InvalidSourceApproval(path));
            }
            if approval.source_locale == self.config.source_locale {
                approval.locale_specific_path = locale.is_some();
                return Ok(Some((approval, ContentHash::of(&bytes))));
            }
        }
        Ok(None)
    }

    pub fn read_translation_reference(
        &self,
        track: &TranslationTrack,
        kind: TranslationReference,
    ) -> Result<Option<String>> {
        let path = self.path(&track.reference_path(kind))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
        Ok(Some(utf8(&path, &bytes)?.to_owned()))
    }

    pub fn save_translation_packet(
        &self,
        track: &TranslationTrack,
        packet: &impl Serialize,
    ) -> Result<PathBuf> {
        self.store_translation_json(track, "packets", packet)
            .map(|(path, _)| path)
    }

    fn ensure_track_directory(&self, track: &TranslationTrack) -> Result<()> {
        let locale = track.locale_directory();
        storage::mkdir(&self.path("translations")?)?;
        storage::mkdir(&self.path(&locale)?)?;
        if track.name.is_some() {
            storage::mkdir(&self.path(&format!("{locale}/editions"))?)?;
            storage::mkdir(&self.path(&track.directory())?)?;
        }
        Ok(())
    }

    fn store_translation_json(
        &self,
        track: &TranslationTrack,
        folder: &str,
        value: &impl Serialize,
    ) -> Result<(PathBuf, ContentHash)> {
        let _lock = self.lock()?;
        self.write_translation_json(track, folder, value)
    }

    fn write_translation_json(
        &self,
        track: &TranslationTrack,
        folder: &str,
        value: &impl Serialize,
    ) -> Result<(PathBuf, ContentHash)> {
        self.ensure_track_directory(track)?;
        let directory = format!("{}/{folder}", track.directory());
        storage::mkdir(&self.path(&directory)?)?;
        let bytes = json_bytes(value)?;
        let hash = ContentHash::of(&bytes);
        let relative = format!("{directory}/{hash}.json");
        let path = self.path(&relative)?;
        check_metadata_size(&path, &bytes)?;
        if storage::metadata(&path)?.is_none() {
            storage::write(&path, &bytes, false)?;
        } else if storage::read(&path, MAX_METADATA_BYTES)? != bytes {
            return Err(Error::CorruptSnapshot(hash));
        }
        storage::sync_parent(&path)?;
        Ok((PathBuf::from(relative), hash))
    }
}

fn approval_path(document_id: Uuid, revision_id: Uuid, locale: Option<&Locale>) -> String {
    match locale {
        Some(locale) => format!("{APPROVALS}/{document_id}/{revision_id}.{locale}.json"),
        None => format!("{APPROVALS}/{document_id}/{revision_id}.json"),
    }
}
fn approval_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}
