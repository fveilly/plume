//! Writes the manuscript as one file that the author can send.

mod docx;
mod zip;

use crate::{
    Editor, Error, Result, book_file::clean_name, chapter_file_error,
    editorial_review::chapter_name, latest,
};
use uuid::Uuid;

/// The manuscript in one file.
pub struct ExportedBook {
    pub title: String,
    /// The name that the file can take.
    pub file_name: String,
    pub bytes: Vec<u8>,
    pub chapters: usize,
    /// Pictures stay out of the file.
    pub images: usize,
}

struct Volume {
    /// None when the file holds only this one.
    title: Option<String>,
    chapters: Vec<Chapter>,
}

struct Chapter {
    /// What the chapter list shows, for a text that opens with no title.
    name: String,
    text: String,
}

impl Editor {
    /// Writes one book as a Word document, or the whole project without a choice.
    pub fn export_docx(&self, book: Option<Uuid>) -> Result<ExportedBook> {
        let project = self.view(book)?;
        let settings = project.manuscript_settings();
        let title = book
            .and_then(|id| project.books().iter().find(|book| book.id == id))
            .map_or(settings.name, |book| book.title.clone());
        let mut volumes: Vec<(Option<Uuid>, Volume)> = Vec::new();
        for chapter in project.manifest()?.chapters {
            // The chapter list hides them too.
            if project.chapter_file_missing(&chapter.file_name) {
                continue;
            }
            let revision = latest(&chapter)?;
            project
                .require_current(&chapter, revision)
                .map_err(|error| chapter_file_error(&project, chapter.document_id, error))?;
            let volume = project.book_named(&chapter.file_name);
            let id = volume.map(|it| it.id);
            if volumes.last().is_none_or(|(last, _)| *last != id) {
                let title = volume.filter(|_| book.is_none()).map(|it| it.title.clone());
                volumes.push((
                    id,
                    Volume {
                        title,
                        chapters: Vec::new(),
                    },
                ));
            }
            let (_, volume) = volumes.last_mut().expect("one was just added");
            volume.chapters.push(Chapter {
                name: chapter_name(&chapter.file_name),
                text: project.load_snapshot(revision)?,
            });
        }
        if volumes.is_empty() {
            return Err(Error::NothingToExport);
        }
        let volumes: Vec<_> = volumes.into_iter().map(|(_, volume)| volume).collect();
        let (bytes, images) = docx::write(&title, settings.source_locale.as_str(), &volumes);
        let name = match clean_name(&title) {
            name if name.is_empty() => "Plume".to_owned(),
            name => name,
        };
        Ok(ExportedBook {
            title,
            file_name: format!("{name}.docx"),
            bytes,
            chapters: volumes.iter().map(|it| it.chapters.len()).sum(),
            images,
        })
    }
}
