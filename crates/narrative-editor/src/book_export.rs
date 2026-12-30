//! Writes the manuscript as one file that the author can send.

#[cfg(feature = "export-docx")]
mod docx;
#[cfg(feature = "export-epub")]
mod epub;
mod markdown;
mod zip;

use crate::{
    Editor, Error, Result, book_file::clean_name, chapter_file_error,
    editorial_review::chapter_name, latest,
};
use serde::Deserialize;
use uuid::Uuid;

/// What the author wants in the file beside the text.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct ExportOptions {
    pub chapter_titles: bool,
    /// The marks between two scenes. Without them, a blank space stands there.
    pub scene_marks: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            chapter_titles: true,
            scene_marks: true,
        }
    }
}

/// The manuscript in one file.
pub struct ExportedBook {
    pub title: String,
    /// The name that the file can take.
    pub file_name: String,
    pub bytes: Vec<u8>,
    pub chapters: usize,
    /// The pictures that stay out of the file.
    pub images: usize,
}

struct Manuscript {
    title: String,
    language: String,
    volumes: Vec<Volume>,
    options: ExportOptions,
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
    #[cfg(feature = "export-epub")]
    id: Uuid,
    #[cfg(feature = "export-epub")]
    saved_at_unix_ms: u64,
}

impl Manuscript {
    fn exported(self, extension: &str, bytes: Vec<u8>, images: usize) -> ExportedBook {
        let name = match clean_name(&self.title) {
            name if name.is_empty() => "Plume".to_owned(),
            name => name,
        };
        ExportedBook {
            title: self.title,
            file_name: format!("{name}.{extension}"),
            bytes,
            chapters: self.volumes.iter().map(|it| it.chapters.len()).sum(),
            images,
        }
    }
}

impl Editor {
    /// Writes one book as a Word document, or the whole project without a choice.
    #[cfg(feature = "export-docx")]
    pub fn export_docx(&self, book: Option<Uuid>, options: ExportOptions) -> Result<ExportedBook> {
        let own = self.manuscript(book, options)?;
        let (bytes, images) = docx::write(&own);
        Ok(own.exported("docx", bytes, images))
    }

    /// Writes one book as an EPUB, or the whole project without a choice.
    #[cfg(feature = "export-epub")]
    pub fn export_epub(&self, book: Option<Uuid>, options: ExportOptions) -> Result<ExportedBook> {
        let own = self.manuscript(book, options)?;
        let project = self.project().reopen()?;
        // Readers know a book by this, so that a new version takes the place of the old one.
        let id = book.unwrap_or(self.project_id());
        let (bytes, images) = epub::write(&own, id, |chapter, link| {
            let beside = project.book_of(chapter).ok()?;
            crate::markdown_preview::linked_bitmap(&beside, link, u64::MAX)
        });
        Ok(own.exported("epub", bytes, images))
    }

    /// The current text of one book, or of the whole project without a choice.
    fn manuscript(&self, book: Option<Uuid>, options: ExportOptions) -> Result<Manuscript> {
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
                #[cfg(feature = "export-epub")]
                id: chapter.document_id,
                #[cfg(feature = "export-epub")]
                saved_at_unix_ms: revision.recorded_at_unix_ms,
            });
        }
        if volumes.is_empty() {
            return Err(Error::NothingToExport);
        }
        Ok(Manuscript {
            title,
            language: settings.source_locale.as_str().to_owned(),
            volumes: volumes.into_iter().map(|(_, volume)| volume).collect(),
            options,
        })
    }
}
