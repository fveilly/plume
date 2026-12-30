//! Taking books the author already has into the open project. Their folders are read, never
//! written.

use crate::{Editor, Result, Workspace};
use narrative_project::merge::MergeSource;
pub use narrative_project::{
    Error as ProjectError,
    merge::{MergeError, MergePlan, PageAnswer, PageAnswers},
};
use std::path::PathBuf;

fn read(folders: &[PathBuf]) -> Result<Vec<MergeSource>> {
    let sources = folders.iter().map(|folder| MergeSource::read(folder));
    Ok(sources.collect::<std::result::Result<_, _>>()?)
}

impl Editor {
    /// What taking in the books of these folders, in this order, asks the author.
    pub fn plan_books(&self, folders: &[PathBuf], answers: &PageAnswers) -> Result<MergePlan> {
        let project = self.project().reopen()?;
        Ok(project.plan_import(&read(folders)?, answers)?)
    }

    /// Copies the books after those of the project. `first_title` names the book it had when it
    /// was a single one.
    pub fn import_books(
        &self,
        folders: &[PathBuf],
        answers: &PageAnswers,
        first_title: &str,
    ) -> Result<Workspace> {
        let project = self.project();
        project.import_books(&read(folders)?, answers, first_title)?;
        self.workspace()
    }
}
