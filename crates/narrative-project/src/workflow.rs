use crate::{
    Error, MAX_METADATA_BYTES, PatchProposal, Project, Result, at, check_metadata_size, storage,
};
use narrative_core::ContentHash;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    path::PathBuf,
};
use uuid::Uuid;

const WORKFLOWS: &str = ".narrative/workflows";
const GENERATION: &str = ".narrative/authoring/generation";
const SESSIONS: &str = ".narrative/authoring/sessions";
const PASSAGE_RUNS: &str = ".narrative/authoring/passage-runs";
const REWRITE_RUNS: &str = ".narrative/authoring/rewrite-runs";
const EXTRACTION_BOOTSTRAPS: &str = ".narrative/extraction/bootstrap";
const SPECIALIST_RUNS: &str = ".narrative/specialist-runs";
const EDITORIAL_REVIEWS: &str = ".narrative/editorial-reviews";
const MODEL_TRIALS: &str = ".narrative/trials";
const ASSISTANT_CONVERSATIONS: &str = ".narrative/assistant";
const DIAGNOSTIC_PREFERENCES: &str = ".narrative/diagnostics";

/// Durable, checked storage shared by the workflow service and project writers.
pub struct WorkflowStorage<'a> {
    project: &'a Project,
    directory: &'static str,
}

impl Project {
    pub fn workflow_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: WORKFLOWS,
        }
    }

    pub fn generation_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: GENERATION,
        }
    }

    pub fn authoring_session_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: SESSIONS,
        }
    }

    pub fn passage_run_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: PASSAGE_RUNS,
        }
    }

    pub fn rewrite_run_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: REWRITE_RUNS,
        }
    }

    pub fn extraction_bootstrap_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: EXTRACTION_BOOTSTRAPS,
        }
    }

    pub fn specialist_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: SPECIALIST_RUNS,
        }
    }

    pub fn editorial_review_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: EDITORIAL_REVIEWS,
        }
    }

    pub fn model_trial_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: MODEL_TRIALS,
        }
    }

    pub fn assistant_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: ASSISTANT_CONVERSATIONS,
        }
    }

    pub fn diagnostic_storage(&self) -> WorkflowStorage<'_> {
        WorkflowStorage {
            project: self,
            directory: DIAGNOSTIC_PREFERENCES,
        }
    }
}

impl WorkflowStorage<'_> {
    pub fn ids(&self) -> Result<Vec<Uuid>> {
        let path = self.project.path(self.directory)?;
        if storage::metadata(&path)?.is_none() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        for entry in at(&path, fs::read_dir(&path))? {
            let entry = at(&path, entry)?;
            if let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse().ok())
            {
                ids.push(id);
            }
        }
        ids.sort_unstable();
        Ok(ids)
    }

    pub fn create(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        if self.directory == REWRITE_RUNS {
            let _lock = self.project.lock()?;
            self.project.prepare_authoring_storage()?;
        }
        self.create_record(id, bytes)
    }

    /// Publish a new record once, after checking its dependencies under the project lock.
    pub fn create_checked(
        &self,
        id: Uuid,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let _lock = self.project.lock()?;
        if storage::metadata(&self.record_path(id)?)?.is_some() {
            return Ok(false);
        }
        verify()?;
        if self.directory == REWRITE_RUNS {
            self.project.prepare_authoring_storage()?;
        }
        self.create_record(id, bytes)?;
        Ok(true)
    }

    fn create_record(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        self.prepare_directory()?;
        let path = self.record_path(id)?;
        check_metadata_size(&path, bytes)?;
        storage::write(&path, bytes, false)?;
        storage::sync_parent(&path)
    }

    pub fn read(&self, id: Uuid) -> Result<Vec<u8>> {
        let path = self.record_path(id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(Error::UnknownWorkflow(id));
        }
        storage::read(&path, MAX_METADATA_BYTES)
    }

    pub fn replace(&self, id: Uuid, expected: &ContentHash, bytes: &[u8]) -> Result<bool> {
        self.replace_checked(id, expected, bytes, || Ok(()))
    }

    pub fn replace_checked(
        &self,
        id: Uuid,
        expected: &ContentHash,
        bytes: &[u8],
        verify: impl FnOnce() -> Result<()>,
    ) -> Result<bool> {
        let _lock = self.project.lock()?;
        if ContentHash::of(&self.read(id)?) != *expected {
            return Ok(false);
        }
        verify()?;
        self.replace_record(id, bytes)?;
        Ok(true)
    }

    /// Validate and publish a proposal and its review while cancellation is excluded by the
    /// project write lock. Only the record replacement makes the result visible to the workflow.
    pub fn complete_scene_patch(
        &self,
        id: Uuid,
        expected: &ContentHash,
        document_id: Uuid,
        scene_id: Uuid,
        proposal: PatchProposal,
        complete: impl FnOnce(ContentHash) -> serde_json::Result<Vec<u8>>,
    ) -> Result<bool> {
        let _lock = self.project.lock()?;
        if ContentHash::of(&self.read(id)?) != *expected {
            return Ok(false);
        }
        let review = self
            .project
            .store_scene_patch_locked(document_id, scene_id, proposal)?;
        let review_hash = self.put_artifact_locked(&serde_json::to_vec(&review)?)?;
        self.replace_record(id, &complete(review_hash)?)?;
        Ok(true)
    }

    fn replace_record(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        let path = self.record_path(id)?;
        check_metadata_size(&path, bytes)?;
        storage::write(&path, bytes, true)?;
        storage::sync_parent(&path)
    }

    pub fn put_artifact(&self, bytes: &[u8]) -> Result<ContentHash> {
        let _lock = self.project.lock()?;
        self.put_artifact_locked(bytes)
    }

    fn put_artifact_locked(&self, bytes: &[u8]) -> Result<ContentHash> {
        if self.directory == EXTRACTION_BOOTSTRAPS {
            self.project.init_extraction_storage()?;
        }
        if self.directory == SESSIONS {
            self.project.prepare_authoring_storage()?;
        }
        self.prepare_directory()?;
        storage::mkdir(
            &self
                .project
                .path(&format!("{}/artifacts", self.directory))?,
        )?;
        let hash = ContentHash::of(bytes);
        let path = self.artifact_path(&hash)?;
        check_metadata_size(&path, bytes)?;
        if storage::metadata(&path)?.is_none() {
            storage::write(&path, bytes, false)?;
            storage::sync_parent(&path)?;
        } else if storage::read(&path, MAX_METADATA_BYTES)? != bytes {
            return Err(Error::CorruptWorkflowArtifact(hash));
        }
        Ok(hash)
    }

    pub fn artifact(&self, hash: &ContentHash) -> Result<Vec<u8>> {
        let bytes = storage::read(&self.artifact_path(hash)?, MAX_METADATA_BYTES)?;
        if ContentHash::of(&bytes) != *hash {
            return Err(Error::CorruptWorkflowArtifact(hash.clone()));
        }
        Ok(bytes)
    }

    pub fn lock_execution(&self, id: Uuid) -> Result<File> {
        if storage::metadata(&self.record_path(id)?)?.is_none() {
            return Err(Error::UnknownWorkflow(id));
        }
        let path = self
            .project
            .checked_file_path(&format!("{}/{id}.lock", self.directory))?;
        let file = at(
            &path,
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path),
        )?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(TryLockError::WouldBlock) => Err(Error::WorkflowBusy(id)),
            Err(TryLockError::Error(error)) => at(&path, Err(error)),
        }
    }

    fn record_path(&self, id: Uuid) -> Result<PathBuf> {
        self.project
            .checked_file_path(&format!("{}/{id}.json", self.directory))
    }

    fn prepare_directory(&self) -> Result<()> {
        storage::mkdir(&self.project.path(self.directory)?)?;
        if matches!(
            self.directory,
            SPECIALIST_RUNS
                | DIAGNOSTIC_PREFERENCES
                | EDITORIAL_REVIEWS
                | MODEL_TRIALS
                | ASSISTANT_CONVERSATIONS
        ) {
            let ignore = self
                .project
                .checked_file_path(&format!("{}/.gitignore", self.directory))?;
            if storage::metadata(&ignore)?.is_none() {
                storage::write(&ignore, b"*\n!.gitignore\n", false)?;
            }
        }
        Ok(())
    }

    fn artifact_path(&self, hash: &ContentHash) -> Result<PathBuf> {
        self.project
            .checked_file_path(&format!("{}/artifacts/{hash}.json", self.directory))
    }
}
