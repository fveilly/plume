//! The text a model wrote for a page of the Story Bible, with the passages behind each sentence,
//! and the notes it took while it read the scenes. Like the analyses, it is derived, disposable
//! and approves nothing. What the author wrote in place of a part is kept apart, in the bible.

use crate::{
    Manifest, Project, Result,
    artifact::FormatVersion,
    knowledge::carry_span,
    merge::{MergeSource, Relabel, names_in},
    storage::{self, MAX_METADATA_BYTES},
    write_json,
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const ANALYSIS: &str = ".narrative/analysis";
/// One file for each page.
pub(crate) const ARTICLES: &str = ".narrative/analysis/articles";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Article {
    pub schema_version: FormatVersion<1>,
    pub page: Uuid,
    /// The version of the instructions that asked for the notes and the text.
    pub prompt_version: u32,
    pub model: String,
    /// Written by the simulation, not by a model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub simulated: bool,
    /// What the scenes say of the page, in the order they were read.
    pub notes: Vec<SceneNotes>,
    /// Every scene the book had when the text was written. Empty while there is no text.
    pub seen: Vec<ContentHash>,
    pub parts: Vec<ArticlePart>,
    pub quotes: Vec<SourceRef>,
    /// Changes on record that no longer hold.
    pub over: Vec<Over>,
}

/// The notes of one scene text. Every range counts from the start of the scene.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SceneNotes {
    pub scene_sha256: ContentHash,
    /// Whether the notes were compared with the scene after they were taken.
    #[serde(default)]
    pub checked: bool,
    /// The rules they were compared by. Notes from before there was a number have 0.
    #[serde(default)]
    pub rules: u32,
    pub notes: Vec<Note>,
    /// Passages worth quoting.
    pub lines: Vec<ByteRange>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Note {
    pub text: String,
    /// 3 for what changes the story, 1 for a detail.
    pub weight: u8,
    pub evidence: ByteRange,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    /// Who or what the page is about, in a few sentences.
    Lead,
    History,
    /// What the page is to another one.
    Relation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ArticlePart {
    pub id: Uuid,
    pub kind: PartKind,
    /// The other page of a relation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub sentences: Vec<Sentence>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Sentence {
    pub text: String,
    /// The passages it rests on. None when only the author says it.
    pub sources: Vec<SourceRef>,
}

/// A change that stopped holding without any event that says so.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Over {
    /// The approved revision that says it.
    pub change: Uuid,
    /// The passage after which it no longer holds.
    pub by: SourceRef,
}

/// What the author wrote in place of a part. Without text, the part is not wanted.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorPart {
    pub page: Uuid,
    pub text: String,
    /// The part as it was, under the title the author gives it.
    pub part: ArticlePart,
}

/// Where a pinned passage stands in the latest text, if its whole paragraph is unchanged.
pub fn carried(manifest: &Manifest, source: &SourceRef) -> Option<SourceRef> {
    let mut chapters = manifest.chapters.iter();
    let chapter = chapters.find(|chapter| chapter.document_id == source.document_id)?;
    carry_span(
        chapter.revision(source.revision_id)?,
        chapter.latest()?,
        source,
    )
}

impl Project {
    /// The text kept for a page. An unreadable one counts as missing, since it can be written
    /// again.
    pub fn article(&self, page: Uuid) -> Result<Option<Article>> {
        let path = self.checked_file_path(&format!("{ARTICLES}/{page}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = match storage::read(&path, MAX_METADATA_BYTES) {
            Err(crate::Error::TooLarge { .. }) => return Ok(None),
            read => read?,
        };
        let article = serde_json::from_slice::<Article>(&bytes).ok();
        Ok(article.filter(|article| article.page == page))
    }

    pub fn record_article(&self, article: &Article) -> Result<()> {
        storage::mkdir(&self.path(ANALYSIS)?)?;
        storage::mkdir(&self.path(ARTICLES)?)?;
        let path = self.path(&format!("{ARTICLES}/{}.json", article.page))?;
        write_json(&path, article, true)?;
        storage::sync_parent(&path)
    }

    /// Takes the texts of the pages of several books. For a page they share, the first one stays,
    /// and the scenes of the other book count as new.
    pub(crate) fn absorb_articles(&self, sources: &[MergeSource], relabel: &Relabel) -> Result<()> {
        for source in sources {
            for name in names_in(&source.project.path(ARTICLES)?)? {
                let page = name.strip_suffix(".json").and_then(|id| id.parse().ok());
                let Some(page) = page else { continue };
                let Some(article) = source.project.article(page)? else {
                    continue;
                };
                let article: Article = relabel.item(&article)?;
                if self.article(article.page)?.is_none() {
                    self.record_article(&article)?;
                }
            }
        }
        Ok(())
    }
}
