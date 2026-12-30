use crate::markdown_preview::markdown_options;
use crate::{ChapterBinding, Editor, Error, Result, chapter_file_error, latest, visible_scenes};
use narrative_project::{Chapter, Project, Revision};
use pulldown_cmark::{Event, Parser, TagEnd};
use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;
use uuid::Uuid;

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq, Serialize)]
pub struct TextStatistics {
    pub words: usize,
    pub characters: usize,
}

pub fn text_statistics(markdown: &str) -> TextStatistics {
    let mut prose = String::new();
    for event in Parser::new_ext(markdown.trim_start_matches('\u{feff}'), markdown_options()) {
        match event {
            Event::Text(text) | Event::Code(text) => prose.push_str(&text),
            Event::SoftBreak => prose.push(' '),
            Event::HardBreak => prose.push('\n'),
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::CodeBlock
                | TagEnd::Item
                | TagEnd::TableCell,
            ) => {
                prose.push('\n');
            }
            _ => {}
        }
    }
    TextStatistics {
        words: prose.unicode_words().count(),
        characters: prose
            .graphemes(true)
            .filter(|glyph| !glyph.contains(['\n', '\r']))
            .count(),
    }
}

#[derive(Debug, Serialize)]
pub struct SceneStatistics {
    pub id: Uuid,
    pub text: TextStatistics,
}

#[derive(Debug, Serialize)]
pub struct ChapterStatistics {
    pub document_id: Uuid,
    pub text: TextStatistics,
}

#[derive(Debug, Serialize)]
pub struct ManuscriptStatistics {
    pub book: TextStatistics,
    pub chapter_count: usize,
    pub chapters: Vec<ChapterStatistics>,
    pub chapter: Option<TextStatistics>,
    pub scenes: Vec<SceneStatistics>,
}

impl Editor {
    /// Counts one book of a saga, or every chapter of the project without one.
    pub fn manuscript_statistics(
        &self,
        book: Option<Uuid>,
        active: Option<&ChapterBinding>,
    ) -> Result<ManuscriptStatistics> {
        let project = self.view(book)?;
        let manifest = project.manifest()?;
        let mut result = ManuscriptStatistics {
            book: TextStatistics::default(),
            chapter_count: 0,
            chapters: Vec::with_capacity(manifest.chapters.len()),
            chapter: None,
            scenes: Vec::new(),
        };
        for chapter in &manifest.chapters {
            if project.chapter_file_missing(&chapter.file_name) {
                if active.is_some_and(|binding| binding.document_id == chapter.document_id) {
                    return Err(Error::MissingChapterFile);
                }
                continue;
            }
            result.chapter_count += 1;
            let revision = latest(chapter)?;
            let text = project.load_snapshot(revision)?;
            let statistics = text_statistics(&text);
            result.book.words += statistics.words;
            result.book.characters += statistics.characters;
            result.chapters.push(ChapterStatistics {
                document_id: chapter.document_id,
                text: statistics,
            });
            if let Some(binding) =
                active.filter(|binding| binding.document_id == chapter.document_id)
            {
                require_binding(&project, chapter, revision, binding)?;
                result.chapter = Some(statistics);
                result.scenes = scene_statistics(revision, &text);
            }
        }
        if active.is_some() && result.chapter.is_none() {
            return Err(Error::ChangedChapter);
        }
        Ok(result)
    }

    pub fn chapter_scene_statistics(
        &self,
        binding: &ChapterBinding,
    ) -> Result<Vec<SceneStatistics>> {
        let project = self.project().reopen()?;
        let manifest = project.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == binding.document_id)
            .ok_or(Error::ChangedChapter)?;
        let revision = latest(chapter)?;
        require_binding(&project, chapter, revision, binding)?;
        Ok(scene_statistics(
            revision,
            &project.load_snapshot(revision)?,
        ))
    }
}

fn require_binding(
    project: &Project,
    chapter: &Chapter,
    revision: &Revision,
    binding: &ChapterBinding,
) -> Result<()> {
    if revision.id != binding.revision_id || revision.sha256 != binding.revision_sha256 {
        return Err(Error::ChangedChapter);
    }
    project
        .require_current(chapter, revision)
        .map_err(|error| chapter_file_error(project, chapter.document_id, error))?;
    Ok(())
}

fn scene_statistics(revision: &Revision, text: &str) -> Vec<SceneStatistics> {
    if !revision.scene_layout_resolved() {
        return Vec::new();
    }
    visible_scenes(revision)
        .iter()
        .filter_map(|scene| {
            scene
                .byte_range
                .slice(text)
                .map(|markdown| SceneStatistics {
                    id: scene.id,
                    text: text_statistics(markdown),
                })
        })
        .collect()
}
