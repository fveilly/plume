use crate::{
    MAX_METADATA_BYTES, Project, Result, at, check_version, json_bytes, storage, write_json,
};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};
use uuid::Uuid;

const ISSUES: &str = ".narrative/issues";
pub const ISSUE_TITLE_BYTES: usize = 200;
pub const ISSUE_DESCRIPTION_BYTES: usize = 8192;

#[derive(Debug, thiserror::Error)]
pub enum IssueError {
    #[error("an issue needs a single-line title and a description within the byte limits")]
    InvalidText,
    #[error(
        "the issue reference must be an exact UTF-8 span in a block of the current authorized scene"
    )]
    InvalidReference,
    #[error("issue {0} does not exist")]
    Unknown(ContentHash),
    #[error("issue {0} has a corrupt record")]
    Corrupt(ContentHash),
    #[error("issue {0} already has a different author decision")]
    Resolved(ContentHash),
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IssueDraft {
    pub title: String,
    pub description: String,
    pub source_ref: SourceRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueStatus {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Debug, Serialize)]
pub struct IssueReport {
    pub id: ContentHash,
    pub status: IssueStatus,
    pub scene_id: Uuid,
    pub draft: IssueDraft,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct IssueBody {
    schema_version: u32,
    project_id: Uuid,
    scene_id: Uuid,
    draft: IssueDraft,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredIssue {
    body: IssueBody,
    status: IssueStatus,
}

impl StoredIssue {
    fn report(self, id: ContentHash) -> IssueReport {
        IssueReport {
            id,
            status: self.status,
            scene_id: self.body.scene_id,
            draft: self.body.draft,
        }
    }
}

impl Project {
    pub fn propose_issue(&self, scene_id: Uuid, draft: IssueDraft) -> Result<IssueReport> {
        if draft.title.trim() != draft.title
            || draft.title.is_empty()
            || draft.title.chars().any(char::is_control)
            || draft.title.len() > ISSUE_TITLE_BYTES
            || draft.description.trim().is_empty()
            || draft.description.len() > ISSUE_DESCRIPTION_BYTES
        {
            return Err(IssueError::InvalidText.into());
        }
        let _lock = self.lock()?;
        self.check_issue_reference(scene_id, &draft.source_ref)?;
        let issue = StoredIssue {
            status: IssueStatus::Pending,
            body: IssueBody {
                schema_version: SCHEMA_VERSION,
                project_id: self.config().project_id,
                scene_id,
                draft,
            },
        };
        let id = ContentHash::of(&json_bytes(&issue.body)?);
        storage::mkdir(&self.path(ISSUES)?)?;
        let path = self.issue_path(&id)?;
        if storage::metadata(&path)?.is_some() {
            return self.issue(&id);
        }
        write_json(&path, &issue, false)?;
        storage::sync_parent(&path)?;
        Ok(issue.report(id))
    }

    pub fn issue(&self, id: &ContentHash) -> Result<IssueReport> {
        Ok(self.read_issue(id)?.report(id.clone()))
    }

    pub fn issues(&self) -> Result<Vec<IssueReport>> {
        let path = self.path(ISSUES)?;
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
                .and_then(|name| name.parse::<ContentHash>().ok())
            {
                ids.push(id);
            }
        }
        ids.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
        ids.iter().map(|id| self.issue(id)).collect()
    }

    pub fn review_issue(&self, id: &ContentHash, accept: bool) -> Result<IssueReport> {
        let _lock = self.lock()?;
        let mut issue = self.read_issue(id)?;
        let status = if accept {
            IssueStatus::Accepted
        } else {
            IssueStatus::Rejected
        };
        if issue.status == status {
            return Ok(issue.report(id.clone()));
        }
        if issue.status != IssueStatus::Pending {
            return Err(IssueError::Resolved(id.clone()).into());
        }
        if accept {
            self.check_issue_reference(issue.body.scene_id, &issue.body.draft.source_ref)?;
        }
        issue.status = status;
        let path = self.issue_path(id)?;
        write_json(&path, &issue, true)?;
        storage::sync_parent(&path)?;
        Ok(issue.report(id.clone()))
    }

    fn check_issue_reference(&self, scene_id: Uuid, reference: &SourceRef) -> Result<()> {
        let frozen = self.chapter_by_id(reference.document_id)?;
        let revision = frozen.revision();
        let range = reference.byte_range;
        let valid = revision.id == reference.revision_id
            && revision.sha256 == reference.revision_sha256
            && range.start < range.end
            && range.slice(frozen.source()).is_some()
            && revision
                .scenes
                .iter()
                .filter(|scene| scene.id == scene_id)
                .flat_map(|scene| &scene.blocks)
                .any(|block| {
                    block.id == reference.block_id
                        && block.byte_range.start <= range.start
                        && block.byte_range.end >= range.end
                });
        if !valid {
            return Err(IssueError::InvalidReference.into());
        }
        Ok(())
    }

    fn issue_path(&self, id: &ContentHash) -> Result<PathBuf> {
        self.checked_file_path(&format!("{ISSUES}/{id}.json"))
    }

    fn read_issue(&self, id: &ContentHash) -> Result<StoredIssue> {
        let path = self.issue_path(id)?;
        if storage::metadata(&path)?.is_none() {
            return Err(IssueError::Unknown(id.clone()).into());
        }
        let issue: StoredIssue =
            serde_json::from_slice(&storage::read(&path, MAX_METADATA_BYTES)?)?;
        check_version("issue", issue.body.schema_version)?;
        if issue.body.project_id != self.config().project_id
            || ContentHash::of(&json_bytes(&issue.body)?) != *id
        {
            return Err(IssueError::Corrupt(id.clone()).into());
        }
        Ok(issue)
    }
}
