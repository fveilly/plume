//! The scenes of a book and what comparing each of them with the Story Bible gave.
//!
//! Every scene is checked by a request of its own, which the author starts for one scene, a
//! chapter or the book. Plume keeps the last result of each, and tells the scenes that changed
//! since, or that new facts speak of, from those there is no need to ask about again.

use crate::{
    ChapterBinding, Editor, Error, PassageConnection, Result,
    draft_check::{Basis, CHECK_RULES, DraftCheck, Passage},
    editorial_review::{fit_check, request_cap},
    research::state::Bible,
    scene_heading, visible_scenes,
};
use narrative_core::ContentHash;
use narrative_project::{DismissedPoint, FrozenChapter, Project, Scene};
use narrative_providers::Route;
use serde::Serialize;
use uuid::Uuid;

/// Where a scene stands.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    /// Never checked.
    New,
    /// Since its check the scene changed, or there are new facts to compare it with.
    Changed,
    Current,
    /// It has no words, or the Story Bible says nothing of anyone or anything it names.
    Nothing,
    /// The scene and a single page do not fit the model.
    TooLong,
}

#[derive(Debug, Serialize)]
pub struct SceneCheck {
    pub scene_id: Uuid,
    /// Its place in the chapter, from one.
    pub number: usize,
    pub title: Option<String>,
    pub binding: ChapterBinding,
    pub state: CheckState,
    /// What checking it now would send.
    pub input_units: usize,
    /// The last result, without what later changes settled.
    pub check: Option<serde_json::Value>,
    pub model: Option<String>,
    pub checked_at_unix_ms: Option<u64>,
}

/// The scenes of one book, in order.
#[derive(Debug, Serialize)]
pub struct BookChecks {
    pub scenes: Vec<SceneCheck>,
    /// Chapters that changed outside Plume, or whose scenes are not settled.
    pub unreadable: Vec<Uuid>,
    pub model: String,
    pub route: Option<Route>,
    pub output_limit: usize,
}

impl Editor {
    /// The scenes of the book that has the chapter `document_id`. Nothing is sent.
    pub fn book_checks(
        &self,
        document_id: Uuid,
        connection: &PassageConnection,
    ) -> Result<BookChecks> {
        let book = self.project().book_of(document_id)?;
        let whole = book.whole();
        let bible = Bible::open(&book, &whole).map_err(Error::PassageRevision)?;
        let mut checks = BookChecks {
            scenes: Vec::new(),
            unreadable: Vec::new(),
            model: String::new(),
            route: None,
            output_limit: connection.limits().1,
        };
        let manifest = book.manifest()?;
        for entry in &manifest.chapters {
            let Ok(chapter) = book.chapter_in(&manifest, entry.document_id) else {
                checks.unreadable.push(entry.document_id);
                continue;
            };
            for (index, scene) in visible_scenes(chapter.revision()).iter().enumerate() {
                let mut checked = checks.scene(&book, &bible, &chapter, scene, connection)?;
                checked.number = index + 1;
                checks.scenes.push(checked);
            }
        }
        Ok(checks)
    }
}

impl Editor {
    /// Dismisses a point of the check of a scene, or takes that back.
    pub fn dismiss_check_point(
        &self,
        scene_id: Uuid,
        point: DismissedPoint,
        dismissed: bool,
    ) -> Result<()> {
        let project = self.project().whole();
        let chapters = project.manifest()?.chapters;
        let mut scenes = chapters.iter().filter_map(|chapter| chapter.latest());
        if !scenes.any(|last| last.scenes.iter().any(|scene| scene.id == scene_id)) {
            return Err(Error::ChangedScene);
        }
        if point.fact.is_empty() || point.quotes.iter().all(String::is_empty) {
            return Err(Error::ChangedScene);
        }
        Ok(project.dismiss_point(scene_id, point, dismissed)?)
    }
}

impl BookChecks {
    fn scene(
        &mut self,
        book: &Project,
        bible: &Bible<'_>,
        chapter: &FrozenChapter,
        scene: &Scene,
        connection: &PassageConnection,
    ) -> Result<SceneCheck> {
        let document_id = chapter.chapter().document_id;
        let revision = chapter.revision();
        let mut checked = SceneCheck {
            scene_id: scene.id,
            number: 0,
            title: None,
            binding: ChapterBinding {
                document_id,
                revision_id: revision.id,
                revision_sha256: revision.sha256.clone(),
            },
            state: CheckState::Nothing,
            input_units: 0,
            check: None,
            model: None,
            checked_at_unix_ms: None,
        };
        let whole = scene.byte_range.slice(chapter.source()).unwrap_or_default();
        let title = chapter.chapter().scene_titles.get(&scene.id).cloned();
        checked.title = title.or_else(|| scene_heading(whole));
        let text = whole.trim();
        if text.is_empty() {
            return Ok(checked);
        }
        let passage = Passage::Scene(scene.id);
        let Some(basis) = Basis::of(book, bible, &passage, text)? else {
            return Ok(checked);
        };
        let is_simulation = matches!(connection, PassageConnection::Simulation);
        let record = book.scene_check(scene.id)?;
        // What the offline stand-in found says nothing of the scene to a model.
        let record = record.filter(|record| is_simulation || !record.simulated);
        checked.state = match &record {
            None => CheckState::New,
            Some(record)
                if record.rules_version == CHECK_RULES
                    && record.text_sha256 == ContentHash::of(text.as_bytes())
                    && basis.known().is_subset(&record.facts) =>
            {
                CheckState::Current
            }
            Some(_) => CheckState::Changed,
        };
        if let Some(record) = record {
            // A result of another version of Plume may have another form.
            if let Ok(mut check) = serde_json::from_value::<DraftCheck>(record.check) {
                check.keep_standing(bible, text);
                let start = scene.byte_range.start + (whole.len() - whole.trim_start().len());
                check.locate(chapter, text, start);
                // Dismissals that cannot be read hide nothing, and are not written over.
                check.mark_dismissed(&book.dismissed_points(scene.id).unwrap_or_default());
                checked.check = Some(serde_json::to_value(check)?);
                checked.model = Some(record.model);
                checked.checked_at_unix_ms = Some(record.checked_at_unix_ms);
            } else {
                checked.state = CheckState::New;
            }
        }
        let locale = book.config().source_locale.to_string();
        let cap = request_cap(connection);
        let fitted = fit_check(basis, text, &locale, connection, cap)?;
        checked.input_units = fitted.input_units;
        self.model = fitted.model;
        self.route = Some(fitted.route);
        if fitted.input_units > cap {
            checked.state = CheckState::TooLong;
        }
        Ok(checked)
    }
}
