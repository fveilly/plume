use narrative_context::extraction::{Limits, bootstrap};
use narrative_project::{
    Project, RevisionBinding,
    change_impact::{SourceEdit, SourceEditReview},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Extraction(#[from] bootstrap::Error),
    #[error("accept a manuscript result before reviewing its consequences")]
    NotAccepted,
    #[error("scoped extraction requires the current accepted revision and a resolved scene layout")]
    StaleOrUnresolved,
    #[error("the edit has no changed current scenes to extract")]
    NoScenes,
}

pub struct AcceptedEdit {
    pub(crate) before: Option<RevisionBinding>,
    pub(crate) after: RevisionBinding,
}

impl AcceptedEdit {
    pub fn summary(&self, project: &Project) -> Result<SourceEdit, Error> {
        Ok(project.source_edit(self.before.as_ref(), &self.after)?)
    }

    pub fn review(&self, project: &Project) -> Result<SourceEditReview, Error> {
        Ok(project.review_source_edit(self.before.as_ref(), &self.after)?)
    }

    pub fn prepare_extraction(
        &self,
        project: &Project,
        limits: Limits,
    ) -> Result<bootstrap::View, Error> {
        let edit = self.summary(project)?;
        if !edit.current || !edit.scene_layout_resolved {
            return Err(Error::StaleOrUnresolved);
        }
        if edit.changed_scenes.is_empty() {
            return Err(Error::NoScenes);
        }
        Ok(bootstrap::prepare_scenes(
            project,
            edit.changed_scenes,
            limits,
        )?)
    }
}
