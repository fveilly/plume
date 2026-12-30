use crate::{
    Chapter, Error, Manifest, Project, Result, RevisionBinding, Scene, json_bytes, markdown,
    portable_file_name, storage, utf8,
};
use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION};
use serde::Serialize;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct ImportPreview {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub source_locale: Locale,
    pub scene_separator: String,
    pub chapters: Vec<ImportChapter>,
    pub preview_sha256: ContentHash,
}

#[derive(Debug, Serialize)]
pub struct ImportChapter {
    pub chapter: usize,
    pub file_name: String,
    pub source_sha256: ContentHash,
    pub disposition: ImportDisposition,
    pub existing_revision: Option<RevisionBinding>,
    pub source_status: ImportSourceStatus,
    pub source_approval_sha256: Option<ContentHash>,
    pub layout_resolved: bool,
    pub scenes: Vec<ImportScene>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportDisposition {
    Copy,
    RegisterExistingFile,
    AlreadyImported,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceStatus {
    Unknown,
    Verified,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ImportScene {
    pub byte_range: ByteRange,
    pub block_count: usize,
}

struct ImportInput {
    file_name: String,
    bytes: Vec<u8>,
    sha256: ContentHash,
}

impl ImportInput {
    fn read(project: &Project, path: &Path) -> Result<Self> {
        let file_name = path
            .file_name()
            .ok_or_else(|| Error::InvalidFileName(path.to_owned()))?;
        let file_name = portable_file_name(Path::new(file_name))?;
        let file_name = project.chapter_name(file_name)?;
        let bytes = storage::read(path, storage::MAX_SOURCE_BYTES)?;
        utf8(path, &bytes)?;
        let sha256 = ContentHash::of(&bytes);
        Ok(Self {
            file_name,
            bytes,
            sha256,
        })
    }
}

struct Destination {
    path: PathBuf,
    disposition: ImportDisposition,
    existing_index: Option<usize>,
}

impl Project {
    pub fn import(&self, source: &Path) -> Result<usize> {
        let input = ImportInput::read(self, source)?;
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let destination = self.import_destination(&manifest, &input)?;
        if let Some(index) = destination.existing_index {
            return Ok(index + 1);
        }
        self.append_import(&mut manifest, input, &destination)?;
        self.write_manifest(&manifest)?;
        Ok(manifest.chapters.len())
    }

    pub fn preview_import(&self, sources: &[PathBuf]) -> Result<ImportPreview> {
        self.require_import_ready()?;
        let manifest = self.manifest()?;
        self.prepare_import(&manifest, sources, false)
            .map(|(preview, _)| preview)
    }

    pub fn import_reviewed(
        &self,
        sources: &[PathBuf],
        expected_preview: &ContentHash,
    ) -> Result<Vec<usize>> {
        let _lock = self.lock()?;
        let current = self.reopen()?;
        current.require_import_ready()?;
        let mut manifest = current.manifest()?;
        let (preview, inputs) = current.prepare_import(&manifest, sources, true)?;
        if &preview.preview_sha256 != expected_preview {
            return Err(Error::StaleImportPreview);
        }
        if !inputs.is_empty() {
            for (input, destination) in inputs {
                current.append_import(&mut manifest, input, &destination)?;
            }
            current.write_manifest(&manifest)?;
        }
        Ok(preview
            .chapters
            .into_iter()
            .map(|chapter| chapter.chapter)
            .collect())
    }

    fn require_import_ready(&self) -> Result<()> {
        if self.pending_manuscript_path()?.is_some() || self.has_rename_journal()? {
            return Err(Error::ImportPendingWrite);
        }
        Ok(())
    }

    fn import_destination(&self, manifest: &Manifest, input: &ImportInput) -> Result<Destination> {
        let normalized_name = input.file_name.to_lowercase();
        let existing_index = manifest
            .chapters
            .iter()
            .position(|chapter| chapter.file_name.to_lowercase() == normalized_name);
        let existing = existing_index.map(|index| &manifest.chapters[index]);
        let name = existing.map_or(input.file_name.as_str(), |chapter| &chapter.file_name);
        let path = self.manuscript_path(name)?;
        let present = storage::metadata(&path)?.is_some();
        if present && storage::read(&path, storage::MAX_SOURCE_BYTES)? != input.bytes {
            return Err(Error::ImportConflict(path));
        }
        let disposition = if let Some(chapter) = existing {
            let revision = chapter
                .latest()
                .ok_or_else(|| Error::MissingRevision(name.to_owned()))?;
            if !present || revision.sha256 != input.sha256 {
                return Err(Error::UnindexedChapter(name.to_owned()));
            }
            ImportDisposition::AlreadyImported
        } else if present {
            ImportDisposition::RegisterExistingFile
        } else {
            ImportDisposition::Copy
        };
        Ok(Destination {
            path,
            disposition,
            existing_index,
        })
    }

    fn append_import(
        &self,
        manifest: &mut Manifest,
        input: ImportInput,
        destination: &Destination,
    ) -> Result<()> {
        match destination.disposition {
            ImportDisposition::Copy => storage::write(&destination.path, &input.bytes, false)?,
            ImportDisposition::RegisterExistingFile => {
                if storage::read(&destination.path, storage::MAX_SOURCE_BYTES)? != input.bytes {
                    return Err(Error::ImportConflict(destination.path.clone()));
                }
            }
            ImportDisposition::AlreadyImported => unreachable!("recorded imports are not appended"),
        }
        self.append_chapter(manifest, input.file_name, &destination.path, &input.bytes)
    }

    pub(super) fn append_chapter(
        &self,
        manifest: &mut Manifest,
        file_name: String,
        path: &Path,
        bytes: &[u8],
    ) -> Result<()> {
        let revision = self.record_revision(path, bytes, None)?;
        let end = self.book_span(manifest, &file_name).end;
        manifest.chapters.insert(
            end,
            Chapter {
                document_id: Uuid::new_v4(),
                file_name,
                revisions: vec![revision].into(),
                scene_titles: Default::default(),
            },
        );
        Ok(())
    }

    fn prepare_import(
        &self,
        manifest: &Manifest,
        sources: &[PathBuf],
        keep_inputs: bool,
    ) -> Result<(ImportPreview, Vec<(ImportInput, Destination)>)> {
        let mut names = HashSet::new();
        let mut chapters = Vec::with_capacity(sources.len());
        let mut inputs = Vec::new();
        let mut last_chapter = manifest.chapters.len();
        for path in sources {
            let input = ImportInput::read(self, path)?;
            if !names.insert(input.file_name.to_lowercase()) {
                return Err(Error::DuplicateImportName(input.file_name));
            }
            let destination = self.import_destination(manifest, &input)?;
            let summary = if let Some(index) = destination.existing_index {
                self.preview_recorded_chapter(&manifest.chapters[index], index + 1)?
            } else {
                last_chapter += 1;
                let scenes =
                    markdown::parse(utf8(path, &input.bytes)?, &self.config.scene_separator);
                ImportChapter {
                    chapter: last_chapter,
                    file_name: input.file_name.clone(),
                    source_sha256: input.sha256.clone(),
                    disposition: destination.disposition,
                    existing_revision: None,
                    source_status: ImportSourceStatus::Unknown,
                    source_approval_sha256: None,
                    layout_resolved: true,
                    scenes: scene_summary(&scenes),
                }
            };
            chapters.push(summary);
            if keep_inputs && destination.existing_index.is_none() {
                inputs.push((input, destination));
            }
        }
        let preview_sha256 =
            ContentHash::of(&json_bytes(&(SCHEMA_VERSION, &self.config, &chapters))?);
        Ok((
            ImportPreview {
                schema_version: SCHEMA_VERSION,
                project_id: self.config.project_id,
                source_locale: self.config.source_locale.clone(),
                scene_separator: self.config.scene_separator.clone(),
                chapters,
                preview_sha256,
            },
            inputs,
        ))
    }

    fn preview_recorded_chapter(&self, chapter: &Chapter, ordinal: usize) -> Result<ImportChapter> {
        let revision = chapter
            .latest()
            .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))?;
        let approval = self.source_approval_for(chapter.document_id, revision)?;
        Ok(ImportChapter {
            chapter: ordinal,
            file_name: chapter.file_name.clone(),
            source_sha256: revision.sha256.clone(),
            disposition: ImportDisposition::AlreadyImported,
            existing_revision: Some(RevisionBinding::new(chapter.document_id, revision)),
            source_status: if approval.is_some() {
                ImportSourceStatus::Verified
            } else {
                ImportSourceStatus::Unknown
            },
            source_approval_sha256: approval.map(|(_, sha256)| sha256),
            layout_resolved: revision.scene_layout_resolved(),
            scenes: scene_summary(&revision.scenes),
        })
    }
}

fn scene_summary(scenes: &[Scene]) -> Vec<ImportScene> {
    scenes
        .iter()
        .map(|scene| ImportScene {
            byte_range: scene.byte_range,
            block_count: scene.blocks.len(),
        })
        .collect()
}
