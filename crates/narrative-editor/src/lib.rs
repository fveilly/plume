//! Revision-bound authoring operations for the desktop application.
pub mod analysis;
mod assistant;
mod author_notes;
mod authoring;
mod book_check;
#[cfg(any(feature = "export-docx", feature = "export-epub"))]
pub mod book_export;
pub mod book_file;
mod change_impact;
pub mod commit_message;
mod composer_runs;
pub mod council;
pub mod diagnostics;
mod draft_check;
mod editorial_review;
mod extraction;
mod knowledge;
mod length;
pub mod library;
mod markdown_preview;
mod mentions;
pub mod merge;
mod model_trial;
mod naming;
mod note_turn;
mod notebook;
mod opinion;
mod outline;
mod passage_revision;
pub mod research;
mod rewrite;
mod sheet;
mod statistics;
pub mod storyline;
mod stylist;
pub mod summaries;
mod translation;
mod versions;
mod wiki;
mod worldbuilding;

pub use assistant::AssistantRequest;
pub use authoring::AuthoringCommand;
pub use book_check::{BookChecks, CheckState, SceneCheck};
pub use change_impact::{ChangeImpactRequest, ChangeImpactResponse, ScanProgress};
pub use composer_runs::RunProgress;
pub use editorial_review::{EditorialReviewRequest, EditorialTurn};
pub use extraction::ExtractionRequest;
pub use knowledge::KnowledgeRequest;
pub use model_trial::{ModelTrialRequest, TrialRunPreview, TrialSource};
pub use narrative_providers::subscription;
pub use narrative_providers::{
    ApiKey, ApiKeyStore, LocalModel, default_output_tokens, list_local_models,
    validate_local_endpoint,
};
pub use narrative_workflows::model_trial::{
    Configuration as TrialConfiguration, Task as TrialTask,
};
pub use note_turn::{EarlierMessage, NoteAnswer, NotePlan, NoteTurn};
pub use notebook::{NotebookRequest, NotebookResponse};
pub use passage_revision::{PassageConnection, PassagePreview, PassageTurn};
pub use rewrite::{RewriteRef, RewriteSelection, RewriteTurn};
pub use statistics::{ManuscriptStatistics, TextStatistics, text_statistics};
pub use stylist::{SpecialistTurn, StylistRequest};
pub use translation::{TrackSettings, TranslationFactsRequest, TranslationRequest};
pub use versions::{ChapterVersion, VersionEnd};
pub use worldbuilding::{WorldbuildingRequest, WorldbuildingSource};

use narrative_context::{CharacterStateInput, TaskProfile, TaskSpec};
use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION};
use narrative_project::{
    BlockKind, Chapter, CreationPlacement, ManuscriptWatcher, Project, Revision, RevisionBinding,
};
pub use narrative_project::{
    DismissedPoint, ImportPreview, ManuscriptSettings, PinnedRange, RangeBuffer, RangeReview,
};
use narrative_providers::{
    LocalConfig, MockProvider, ModelProvider, OpenAiConfig, OpenAiProvider, PauseReason,
};
pub use narrative_workflows::SceneBinding;
use narrative_workflows::{Begin, Completion, Execution, Model, Status};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    KnowledgeIndex(#[from] narrative_index::Error),
    #[error(transparent)]
    AttachedNote(#[from] author_notes::AttachedNoteError),
    #[error(transparent)]
    BookFile(#[from] book_file::BookFileError),
    #[error(
        "Select text within one manuscript paragraph or block. The saved revision must still match."
    )]
    KnowledgeSelection,
    #[error(transparent)]
    Workflow(#[from] narrative_workflows::Error),
    #[error(transparent)]
    Authoring(#[from] narrative_workflows::authoring::Error),
    #[error("Could not serialize the authoring response: {0}")]
    AuthoringResponse(serde_json::Error),
    #[error("The chapter changed since it was opened. Reload its current revision to continue.")]
    ChangedChapter,
    #[error("There is no chapter to export yet.")]
    NothingToExport,
    #[error("The chapter file was removed from the manuscript folder.")]
    MissingChapterFile,
    #[error("The selected scene no longer exists in this revision.")]
    ChangedScene,
    #[error("The reviewed patch does not match the proposal available for acceptance.")]
    ChangedPatch,
    #[error("This workflow needs an available connection and approval of its saved plan.")]
    RemoteRun,
    #[error("Choose one inference connection for the workflow.")]
    MultipleConnections,
    #[error("Set OPENAI_API_KEY before starting an OpenAI workflow.")]
    MissingCredential,
    #[error("{0}")]
    PassageRevision(String),
    #[error("The story bible could not be searched. {0}")]
    BibleSearch(String),
    #[error("This generation is already running.")]
    ComposerRunActive,
    #[error("Generation stopped.")]
    ComposerRunStopped,
    #[error(transparent)]
    Provider(#[from] narrative_providers::OpenAiError),
    #[error(transparent)]
    LocalProvider(#[from] narrative_providers::LocalError),
    #[error(transparent)]
    Plan(#[from] narrative_providers::subscription::PlanError),
    #[error("{0}")]
    InvalidTask(&'static str),
    #[error("Select a local source file for this worldbuilding proposal.")]
    MissingWorldbuildingSource,
    #[error("Could not serialize the worldbuilding response: {0}")]
    WorldbuildingResponse(#[from] serde_json::Error),
    #[error(transparent)]
    Translation(#[from] narrative_translation::workbench::Error),
    #[error("{0}")]
    TranslationTrack(String),
    #[error(transparent)]
    ImpactScan(#[from] narrative_workflows::impact_scan::Error),
    #[error("A semantic scan is already running for this project.")]
    ImpactScanRunning,
    #[error(transparent)]
    Extraction(#[from] narrative_context::extraction::bootstrap::Error),
    #[error(transparent)]
    Stylist(#[from] narrative_workflows::specialist::Error),
    #[error(transparent)]
    Council(#[from] narrative_project::council::Error),
    #[error(transparent)]
    EditorialReview(#[from] narrative_workflows::editorial_review::Error),
    #[error(transparent)]
    ModelTrial(#[from] narrative_workflows::model_trial::Error),
}

type Result<T> = std::result::Result<T, Error>;

pub struct Editor {
    /// Replaced when the list of books of a saga changes.
    project: RwLock<Arc<Project>>,
    watcher: Mutex<(ManuscriptWatcher, u64)>,
    impact_scan: change_impact::ScanSlot,
    composer_runs: composer_runs::ComposerRuns,
    council_drafts: council::Drafts,
    diagnostic_engine: Mutex<diagnostics::Engine>,
    /// What each chapter names, for the Story Bible.
    mentions: Mutex<mentions::Kept>,
}

#[derive(Debug, Serialize)]
pub struct Workspace {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub name: String,
    pub source_locale: String,
    pub scene_separator: String,
    pub manuscript_directory: String,
    /// The books of a saga in reading order; none for a single book.
    pub books: Vec<BookSummary>,
    pub chapters: Vec<ChapterSummary>,
    pub openai_key_available: bool,
}

#[derive(Debug, Serialize)]
pub struct BookSummary {
    pub id: Uuid,
    pub title: String,
    /// Its place in the order of the story, from one.
    pub story_place: usize,
}

#[derive(Debug, Serialize)]
pub struct ChapterSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book: Option<Uuid>,
    pub document_id: Uuid,
    pub revision_id: Option<Uuid>,
    pub file_name: String,
    pub scene_count: usize,
}

#[derive(Debug, Serialize)]
pub struct DiskUpdate {
    pub generation: u64,
    pub unavailable: bool,
    pub workspace: Option<Workspace>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChapterBinding {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
}

impl ChapterBinding {
    fn revision(&self) -> RevisionBinding {
        RevisionBinding {
            document_id: self.document_id,
            revision_id: self.revision_id,
            sha256: self.revision_sha256.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ChapterView {
    pub binding: ChapterBinding,
    pub file_name: String,
    pub text: String,
    pub statistics: TextStatistics,
    pub scenes: Vec<SceneView>,
    pub layout_resolved: bool,
}

#[derive(Debug, Serialize)]
pub struct AddedScene {
    pub chapter: ChapterView,
    pub scene_id: Uuid,
}

#[derive(Debug, Serialize)]
pub struct SceneView {
    pub id: Uuid,
    pub title: Option<String>,
    pub heading: Option<String>,
    pub byte_range: ByteRange,
    pub blocks: Vec<BlockView>,
}

#[derive(Debug, Serialize)]
pub struct BlockView {
    pub id: Uuid,
    pub byte_range: ByteRange,
    pub kind: BlockKind,
}

#[derive(Debug, Deserialize)]
pub struct Prepare {
    pub selection: SceneBinding,
    pub task: String,
    pub blocks: Vec<Uuid>,
    pub input_cap: usize,
    pub openai: Option<OpenAiPlan>,
    pub local: Option<LocalPlan>,
}

#[derive(Debug, Deserialize)]
pub struct OpenAiPlan {
    pub model: String,
    pub context_window: usize,
    pub max_output_tokens: usize,
    /// The reasoning effort to request; absent keeps the model's default.
    #[serde(default)]
    pub effort: Option<String>,
}

impl OpenAiPlan {
    pub fn validate(&self) -> Result<()> {
        self.config().map(|_| ())
    }

    fn config(&self) -> Result<OpenAiConfig> {
        Ok(OpenAiConfig::new(
            self.model.clone(),
            self.context_window,
            self.max_output_tokens,
        )?
        .with_effort(self.effort.clone())?)
    }
}

/// A connection to the author's own subscription plan with an eligible
/// provider. Credentials stay in the installation-local account directory,
/// never in the project.
#[derive(Debug)]
pub struct SubscriptionPlan {
    /// A provider identifier from `subscription::PROVIDERS`.
    pub provider: String,
    pub model: String,
    pub context_window: usize,
    pub max_output_tokens: usize,
    /// The reasoning effort to request, or `None` for the model default.
    pub effort: Option<String>,
    /// The directory that holds each provider's account files.
    pub account_root: PathBuf,
}

impl SubscriptionPlan {
    pub fn validate(&self) -> Result<()> {
        self.config().map(|_| ())
    }

    fn config(&self) -> Result<subscription::PlanConfig> {
        Ok(subscription::PlanConfig::new(
            subscription::PlanProvider::eligible(&self.provider)?,
            self.model.clone(),
            self.context_window,
            self.max_output_tokens,
        )?
        .with_effort(self.effort.clone())?)
    }

    async fn send(
        &self,
        wire: &[u8],
        progress: &narrative_providers::StreamProgress,
    ) -> Result<narrative_providers::Attempt> {
        let account = subscription::PlanAccount::open(&self.provider, &self.account_root)?;
        Ok(account.send_observed(wire, progress).await?)
    }
}

#[derive(Debug, Deserialize)]
pub struct LocalPlan {
    pub endpoint: String,
    pub model: String,
    pub context_window: usize,
    pub max_output_tokens: usize,
    /// The reasoning effort to request; absent keeps the server's default.
    #[serde(default)]
    pub effort: Option<String>,
    /// The local server's API key. It comes from the installation-local key
    /// store and is never read from or written to a request or project file.
    #[serde(skip)]
    pub api_key: Option<narrative_providers::ApiKey>,
}

impl LocalPlan {
    pub fn validate(&self) -> Result<()> {
        self.config().map(|_| ())
    }

    fn config(&self) -> Result<LocalConfig> {
        Ok(LocalConfig::new(
            &self.endpoint,
            self.model.clone(),
            self.context_window,
            self.max_output_tokens,
        )?
        .with_api_key(self.api_key.clone())
        .with_effort(self.effort.clone())?)
    }
}

#[derive(Debug, Serialize)]
pub struct WorkflowSummary {
    pub id: Uuid,
    pub document_id: Uuid,
    pub task: String,
    pub status: Status,
    pub applied_revision: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct WorkflowView {
    #[serde(flatten)]
    pub inspection: narrative_workflows::Inspection,
    pub applied_revision: Option<Uuid>,
    pub patch_applicable: bool,
    pub usage: Vec<serde_json::Value>,
}

impl Editor {
    pub fn open(path: &Path) -> Result<Self> {
        Self::new(Project::open(path)?)
    }

    pub fn open_matching(path: &Path, project_id: Uuid) -> Result<Option<Self>> {
        let project = Project::open(path)?;
        if project.config().project_id != project_id {
            return Ok(None);
        }
        Self::new(project).map(Some)
    }

    pub fn create(path: &Path, locale: Locale) -> Result<Self> {
        Self::new(Project::init(path, locale, "***".into())?)
    }

    fn new(project: Project) -> Result<Self> {
        project.recover_repair_transaction()?;
        project.recover_manuscript_write()?;
        project.recover_chapter_rename()?;
        // What stays a file, as on a disk that cannot be written, is read as one.
        let _ = project.gather_analyses();
        Ok(Self {
            watcher: Mutex::new((ManuscriptWatcher::new(&project), 0)),
            project: RwLock::new(Arc::new(project)),
            impact_scan: change_impact::ScanSlot::default(),
            composer_runs: composer_runs::ComposerRuns::default(),
            council_drafts: council::Drafts::default(),
            diagnostic_engine: Mutex::default(),
            mentions: Mutex::default(),
        })
    }

    fn project(&self) -> Arc<Project> {
        Arc::clone(
            &self
                .project
                .read()
                .expect("replacing the project does not panic"),
        )
    }

    /// Follows a list of books that changed, here or on disk.
    fn follow_books(&self) -> Result<Arc<Project>> {
        let current = Arc::new(self.project().reopen()?);
        let known = self.project();
        if current.books() != known.books() || current.story_books() != known.story_books() {
            *self
                .project
                .write()
                .expect("replacing the project does not panic") = Arc::clone(&current);
        }
        Ok(current)
    }

    /// Adds an empty book. A project that is a single book becomes a saga first, and
    /// `first_title` names the book it had.
    pub fn add_book(&self, title: &str, first_title: &str) -> Result<Workspace> {
        self.project().add_book(title, first_title)?;
        self.workspace()
    }

    pub fn rename_book(&self, id: Uuid, expected: &str, title: &str) -> Result<Workspace> {
        self.project().rename_book(id, expected, title)?;
        self.workspace()
    }

    pub fn move_book(&self, id: Uuid, to: usize) -> Result<Workspace> {
        self.project().move_book(id, to)?;
        self.workspace()
    }

    /// Changes when the story of a book takes place, and not when it is read.
    pub fn move_book_in_story(&self, id: Uuid, to: usize) -> Result<Workspace> {
        self.project().move_book_in_story(id, to)?;
        self.workspace()
    }

    /// Elapsed time and streamed token counts of an active run, if any.
    pub fn composer_run_progress(&self, id: Uuid) -> Option<composer_runs::RunProgress> {
        self.composer_runs.progress(id)
    }

    pub fn stop_composer_run(&self, id: Uuid) -> bool {
        self.composer_runs.stop(id)
    }

    pub fn manuscript_directory(&self) -> Result<PathBuf> {
        Ok(self.project().manuscript_directory()?)
    }

    pub fn workspace(&self) -> Result<Workspace> {
        let project = self.follow_books()?;
        let settings = project.manuscript_settings();
        let chapters = project
            .manifest()?
            .chapters
            .into_iter()
            .filter(|chapter| !project.chapter_file_missing(&chapter.file_name))
            .map(|chapter| ChapterSummary {
                book: project.book_named(&chapter.file_name).map(|book| book.id),
                document_id: chapter.document_id,
                revision_id: chapter.latest().map(|revision| revision.id),
                scene_count: chapter
                    .latest()
                    .map_or(0, |revision| visible_scenes(revision).len()),
                file_name: chapter.file_name,
            })
            .collect();
        Ok(Workspace {
            schema_version: SCHEMA_VERSION,
            project_id: project.config().project_id,
            name: settings.name,
            source_locale: settings.source_locale.into(),
            scene_separator: project.config().scene_separator.clone(),
            manuscript_directory: project
                .manuscript_directory()?
                .to_string_lossy()
                .into_owned(),
            books: project
                .books()
                .iter()
                .map(|book| BookSummary {
                    id: book.id,
                    title: book.title.clone(),
                    story_place: 1 + project
                        .story_books()
                        .iter()
                        .position(|other| other.id == book.id)
                        .unwrap_or_default(),
                })
                .collect(),
            chapters,
            openai_key_available: std::env::var("OPENAI_API_KEY")
                .is_ok_and(|key| OpenAiProvider::valid_credential(&key)),
        })
    }

    /// The project seen through one of its books, or whole without one.
    pub(crate) fn view(&self, book: Option<Uuid>) -> Result<Project> {
        let project = self.project().reopen()?;
        Ok(match book {
            Some(book) => project.book(book)?,
            None => project,
        })
    }

    pub fn update_manuscript_settings(
        &self,
        expected: &ManuscriptSettings,
        settings: ManuscriptSettings,
    ) -> Result<Workspace> {
        self.project()
            .update_manuscript_settings(expected, settings)?;
        self.workspace()
    }

    pub fn project_id(&self) -> Uuid {
        self.project().config().project_id
    }

    pub fn import(&self, book: Option<Uuid>, paths: &[PathBuf]) -> Result<Workspace> {
        let project = self.view(book)?;
        for path in paths {
            project.import(path)?;
        }
        self.workspace()
    }

    pub fn preview_import(&self, book: Option<Uuid>, paths: &[PathBuf]) -> Result<ImportPreview> {
        Ok(self.view(book)?.preview_import(paths)?)
    }

    pub fn import_reviewed(
        &self,
        book: Option<Uuid>,
        paths: &[PathBuf],
        preview: &ContentHash,
    ) -> Result<Workspace> {
        self.view(book)?.import_reviewed(paths, preview)?;
        self.workspace()
    }

    pub fn pin_range(
        &self,
        buffer: &RangeBuffer,
        selection_utf16: ByteRange,
    ) -> Result<PinnedRange> {
        Ok(self
            .project()
            .reopen()?
            .pin_range(buffer, selection_utf16)?)
    }

    pub fn propose_range(
        &self,
        scope: &ContentHash,
        range: Uuid,
        replacement: String,
    ) -> Result<RangeReview> {
        Ok(self
            .project()
            .reopen()?
            .propose_range(scope, range, replacement)?)
    }

    pub fn apply_range(
        &self,
        patch: &ContentHash,
        result: &ContentHash,
        buffer: &RangeBuffer,
    ) -> Result<ChapterView> {
        let applied = self
            .project()
            .reopen()?
            .apply_range(patch, result, buffer)?;
        self.chapter(applied.document_id)
    }

    pub fn watch_disk(
        &self,
        known_generation: Option<u64>,
        document_id: Option<Uuid>,
    ) -> Result<DiskUpdate> {
        let mut guard = self
            .watcher
            .lock()
            .map_err(|_| Error::InvalidTask("Manuscript watcher is unavailable."))?;
        let (watcher, generation) = &mut *guard;
        let update = watcher.poll()?;
        if update.refresh_search || update.visibility_changed {
            *generation += 1;
        }
        let workspace = (Some(*generation) != known_generation)
            .then(|| self.workspace())
            .transpose()?;
        Ok(DiskUpdate {
            generation: *generation,
            unavailable: document_id.is_some_and(|id| watcher.unavailable(id)),
            workspace,
        })
    }

    pub fn create_blank_chapter(
        &self,
        book: Option<Uuid>,
        document_id: Uuid,
        file_name: &str,
    ) -> Result<ChapterView> {
        self.view(book)?
            .create_blank_chapter(document_id, file_name)?;
        self.chapter(document_id)
    }

    pub fn prepare_scene_creation(
        &self,
        binding: &ChapterBinding,
        after_scene_id: Option<Uuid>,
        markdown: &str,
    ) -> Result<ContentHash> {
        let project = self.project().reopen()?;
        project.validate_generated_unit(markdown, Some(1))?;
        let grant = project.reserve_creation(CreationPlacement::Scene {
            base: binding.revision(),
            after_scene_id,
        })?;
        Ok(project
            .propose_creation(&grant.grant_sha256, markdown)?
            .proposal_sha256)
    }

    pub fn apply_scene_creation(&self, proposal: &ContentHash) -> Result<AddedScene> {
        let applied = self.project().reopen()?.apply_scene_creation(proposal)?;
        Ok(AddedScene {
            chapter: self.chapter(applied.document_id)?,
            scene_id: applied.scene_id.ok_or(Error::ChangedScene)?,
        })
    }

    pub fn rename_chapter(
        &self,
        binding: &ChapterBinding,
        previous: &str,
        next: &str,
    ) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        project.rename_chapter_bound(&binding.revision(), previous, next)?;
        self.chapter(binding.document_id)
    }

    /// Puts a chapter before another one of its book, or at the end.
    pub fn move_chapter(&self, document_id: Uuid, before: Option<Uuid>) -> Result<Workspace> {
        self.project()
            .reopen()?
            .move_chapter_before(document_id, before)?;
        self.workspace()
    }

    pub fn rename_scene(
        &self,
        binding: &ChapterBinding,
        scene_id: Uuid,
        previous: Option<&str>,
        title: Option<String>,
    ) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        project.set_scene_title(&binding.revision(), scene_id, previous, title)?;
        self.chapter(binding.document_id)
    }

    pub fn archive_chapter(&self, binding: &ChapterBinding, file_name: &str) -> Result<Workspace> {
        self.project()
            .reopen()?
            .archive_chapter(&binding.revision(), file_name)?;
        self.workspace()
    }

    pub fn remove_scene(&self, binding: &ChapterBinding, scene_id: Uuid) -> Result<ChapterView> {
        self.project()
            .reopen()?
            .remove_scene(&binding.revision(), scene_id)?;
        self.chapter(binding.document_id)
    }

    pub fn chapter(&self, document_id: Uuid) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        let manifest = project.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(narrative_project::Error::UnknownDocument(document_id))?;
        let revision = latest(chapter)?;
        project
            .require_current(chapter, revision)
            .map_err(|error| chapter_file_error(&project, document_id, error))?;
        let text = project.load_snapshot(revision)?;
        Ok(ChapterView {
            binding: ChapterBinding {
                document_id,
                revision_id: revision.id,
                revision_sha256: revision.sha256.clone(),
            },
            file_name: chapter.file_name.clone(),
            statistics: text_statistics(&text),
            layout_resolved: revision.scene_layout_resolved(),
            scenes: visible_scenes(revision)
                .iter()
                .map(|scene| SceneView {
                    id: scene.id,
                    title: chapter.scene_titles.get(&scene.id).cloned(),
                    heading: scene.byte_range.slice(&text).and_then(scene_heading),
                    byte_range: scene.byte_range,
                    blocks: scene
                        .blocks
                        .iter()
                        .map(|block| BlockView {
                            id: block.id,
                            byte_range: block.byte_range,
                            kind: block.kind,
                        })
                        .collect(),
                })
                .collect(),
            text,
        })
    }

    pub fn save(&self, binding: &ChapterBinding, text: &str) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        project
            .save_chapter_by_id(
                binding.document_id,
                binding.revision_id,
                &binding.revision_sha256,
                text,
            )
            .map_err(|error| chapter_file_error(&project, binding.document_id, error))?;
        self.chapter(binding.document_id)
    }

    pub fn save_scene(
        &self,
        binding: &ChapterBinding,
        scene_id: Uuid,
        text: &str,
    ) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        project
            .save_scene_by_id(
                binding.document_id,
                scene_id,
                binding.revision_id,
                &binding.revision_sha256,
                text,
            )
            .map_err(|error| chapter_file_error(&project, binding.document_id, error))?;
        self.chapter(binding.document_id)
    }

    pub fn prepare(&self, request: &Prepare, state_file: Option<&Path>) -> Result<WorkflowView> {
        let task: TaskProfile = request.task.parse().map_err(Error::InvalidTask)?;
        let project = self.project().reopen()?;
        let (chapter, scene) = resolve_selection(&project, &request.selection)?;
        let spec = TaskSpec {
            task,
            chapter,
            scene,
            blocks: &request.blocks,
            pins: &[],
            excludes: &[],
            query: None,
            character_state: state_file.map(CharacterStateInput::File),
            input_cap: request.input_cap,
        };
        let inspection = match (&request.openai, &request.local) {
            (Some(_), Some(_)) => return Err(Error::MultipleConnections),
            (Some(remote), None) => {
                let config = remote.config()?;
                narrative_workflows::prepare_editorial_bound(
                    &project,
                    TaskSpec {
                        input_cap: spec.input_cap.min(config.input_cap()),
                        ..spec
                    },
                    Model::OpenAiResponses {
                        model: remote.model.clone(),
                        context_window: remote.context_window,
                        max_output_tokens: remote.max_output_tokens,
                    },
                    &config,
                    Some(&request.selection),
                )?
            }
            (None, Some(local)) => {
                let config = local.config()?;
                narrative_workflows::prepare_editorial_bound(
                    &project,
                    TaskSpec {
                        input_cap: spec.input_cap.min(config.input_cap()),
                        ..spec
                    },
                    Model::LlamaCpp {
                        endpoint: config.route().connection,
                        model: local.model.clone(),
                        context_window: local.context_window,
                        max_output_tokens: local.max_output_tokens,
                    },
                    &config,
                    Some(&request.selection),
                )?
            }
            (None, None) => narrative_workflows::prepare_editorial_bound(
                &project,
                spec,
                Model::Mock,
                &MockProvider,
                Some(&request.selection),
            )?,
        };
        self.workflow_view(inspection)
    }

    pub fn run_mock(&self, id: Uuid) -> Result<WorkflowView> {
        let project = self.project().reopen()?;
        if narrative_workflows::summary(&project, id)?.1.model != Model::Mock {
            return Err(Error::RemoteRun);
        }
        if let Begin::Started(execution) =
            narrative_workflows::begin(&project, id, &MockProvider, None)?
        {
            let response = execution.mock_response()?;
            execution.finish(
                &project,
                &MockProvider,
                Completion::Response(&response),
                None,
            )?;
        }
        self.inspect(id)
    }

    pub async fn run_remote(&self, id: Uuid, approval: &ContentHash) -> Result<WorkflowView> {
        self.run_remote_with(id, approval, |_| None).await
    }

    /// Runs an approved remote workflow. `local_key` gives the key for the address of a local server.
    pub async fn run_remote_with(
        &self,
        id: Uuid,
        approval: &ContentHash,
        local_key: impl FnOnce(&str) -> Option<narrative_providers::ApiKey>,
    ) -> Result<WorkflowView> {
        let project = self.project().reopen()?;
        let (record, plan) = narrative_workflows::summary(&project, id)?;
        if record.plan_sha256 != *approval {
            return Err(narrative_workflows::Error::ApprovalRequired.into());
        }
        match plan.model {
            Model::OpenAiResponses {
                model,
                context_window,
                max_output_tokens,
            } => {
                let config = OpenAiConfig::new(model, context_window, max_output_tokens)?;
                Self::run_openai(&project, id, approval, &config).await?;
            }
            Model::LlamaCpp {
                endpoint,
                model,
                context_window,
                max_output_tokens,
            } => {
                let config = LocalConfig::new(&endpoint, model, context_window, max_output_tokens)?
                    .with_api_key(local_key(&endpoint));
                let provider = config.connect()?;
                if let Begin::Started(execution) =
                    narrative_workflows::begin(&project, id, &config, Some(approval))?
                {
                    let (run_id, attempt) = execution
                        .dispatch(
                            &project,
                            |body| provider.send(body),
                            stop_execution(&project, &execution),
                        )
                        .await?;
                    execution.finish(
                        &project,
                        &config,
                        Completion::from(&attempt),
                        Some(run_id),
                    )?;
                }
            }
            _ => return Err(Error::RemoteRun),
        }
        self.inspect(id)
    }

    pub fn prepare_metered_recovery(
        &self,
        id: Uuid,
        connection: &OpenAiPlan,
    ) -> Result<WorkflowView> {
        let project = self.project().reopen()?;
        self.workflow_view(narrative_workflows::prepare_metered_recovery(
            &project,
            id,
            &connection.config()?,
        )?)
    }

    async fn run_openai(
        project: &Project,
        id: Uuid,
        approval: &ContentHash,
        config: &OpenAiConfig,
    ) -> Result<()> {
        let Begin::Started(execution) =
            narrative_workflows::begin(project, id, config, Some(approval))?
        else {
            return Ok(());
        };
        let provider = std::env::var("OPENAI_API_KEY")
            .map_err(|_| Error::MissingCredential)
            .and_then(|key| Ok(OpenAiProvider::new(&key)?));
        let provider = match provider {
            Ok(provider) => provider,
            Err(error) => {
                execution.finish(
                    project,
                    config,
                    Completion::Paused(PauseReason::AuthorizationRequired),
                    None,
                )?;
                return Err(error);
            }
        };
        let (run_id, attempt) = execution
            .dispatch(
                project,
                |body| provider.send(body),
                stop_execution(project, &execution),
            )
            .await?;
        execution.finish(project, config, Completion::from(&attempt), Some(run_id))?;
        Ok(())
    }

    pub fn workflows(&self, document_id: Uuid) -> Result<Vec<WorkflowSummary>> {
        let project = self.project().reopen()?;
        let manifest = project.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id);
        let has_applied_patch = chapter.is_some_and(|chapter| {
            chapter
                .revisions
                .iter()
                .any(|revision| revision.applied_patch_id.is_some())
        });
        let mut summaries = Vec::new();
        for id in project.workflow_storage().ids()? {
            let (record, plan) = narrative_workflows::summary(&project, id)?;
            if plan.selection.document_id == document_id {
                let applied_revision = if record.status == Status::NeedsReview && has_applied_patch
                {
                    narrative_workflows::inspect(&project, id, false)?
                        .patch
                        .and_then(|patch| applied_patch_revision(chapter, &patch.patch_id))
                } else {
                    None
                };
                summaries.push(WorkflowSummary {
                    id,
                    document_id,
                    task: plan.task()?.to_string(),
                    status: record.status,
                    applied_revision,
                });
            }
        }
        Ok(summaries)
    }

    pub fn inspect(&self, id: Uuid) -> Result<WorkflowView> {
        self.workflow_view(narrative_workflows::inspect(
            &self.project().reopen()?,
            id,
            true,
        )?)
    }

    pub fn cancel(&self, id: Uuid) -> Result<WorkflowView> {
        narrative_workflows::cancel(&self.project().reopen()?, id)?;
        self.inspect(id)
    }

    pub fn accept_patch(
        &self,
        workflow_id: Uuid,
        patch_id: &ContentHash,
        result_sha256: &ContentHash,
    ) -> Result<ChapterView> {
        let view = self.inspect(workflow_id)?;
        let Some(patch) = view.inspection.patch else {
            return Err(Error::ChangedPatch);
        };
        if *patch_id != patch.patch_id || *result_sha256 != patch.result_sha256 {
            return Err(Error::ChangedPatch);
        }
        if view.applied_revision.is_none() {
            if !view.patch_applicable {
                return Err(Error::ChangedPatch);
            }
            self.project().reopen()?.apply_patch(patch_id)?;
        }
        self.chapter(patch.document_id)
    }

    fn workflow_view(&self, inspection: narrative_workflows::Inspection) -> Result<WorkflowView> {
        let project = self.project().reopen()?;
        let mut applied_revision = None;
        let mut patch_applicable = false;
        if let Some(patch) = &inspection.patch {
            let manifest = project.manifest()?;
            let chapter = manifest
                .chapters
                .iter()
                .find(|chapter| chapter.document_id == patch.document_id);
            applied_revision = applied_patch_revision(chapter, &patch.patch_id);
            patch_applicable = applied_revision.is_none()
                && inspection.workflow.status == Status::NeedsReview
                && project
                    .inspect_patch(&patch.patch_id)
                    .is_ok_and(|current| current.result_sha256 == patch.result_sha256);
        }
        let mut usage = Vec::new();
        if let Some(run) = inspection.workflow.provider_run_id {
            for attempt in 1..=3 {
                if let Some(receipt) = project.provider_attempt(run, attempt)? {
                    usage.push(receipt);
                }
            }
        }
        Ok(WorkflowView {
            inspection,
            applied_revision,
            patch_applicable,
            usage,
        })
    }
}

fn applied_patch_revision(chapter: Option<&Chapter>, patch_id: &ContentHash) -> Option<Uuid> {
    chapter?
        .revisions
        .iter()
        .find(|revision| revision.applied_patch_id.as_ref() == Some(patch_id))
        .map(|revision| revision.id)
}

async fn stop_execution(project: &Project, execution: &Execution) {
    let mut poll = tokio::time::interval(Duration::from_millis(100));
    while execution.is_active(project).unwrap_or(false) {
        poll.tick().await;
    }
}

fn scene_heading(source: &str) -> Option<String> {
    let first = source
        .trim_start_matches(['\u{feff}', '\r', '\n', ' ', '\t'])
        .lines()
        .next()?;
    let title = first.trim_start_matches('#');
    let depth = first.len() - title.len();
    if !(2..=6).contains(&depth) || !title.starts_with([' ', '\t']) {
        return None;
    }
    let title = title.trim();
    let suffix = title.trim_end_matches('#');
    let title = if suffix.ends_with([' ', '\t']) {
        suffix.trim_end()
    } else {
        title
    };
    (!title.is_empty()).then(|| title.to_owned())
}

fn visible_scenes(revision: &Revision) -> &[narrative_project::Scene] {
    match revision.scenes.as_slice() {
        [scene]
            if scene.blocks.is_empty()
                && (scene.byte_range.start == scene.byte_range.end
                    || revision.sha256 == ContentHash::of("\u{feff}".as_bytes())) =>
        {
            &[]
        }
        scenes => scenes,
    }
}

fn latest(chapter: &Chapter) -> Result<&Revision> {
    chapter
        .latest()
        .ok_or_else(|| narrative_project::Error::MissingRevision(chapter.file_name.clone()).into())
}

fn chapter_file_error(
    project: &Project,
    document_id: Uuid,
    error: narrative_project::Error,
) -> Error {
    let may_be_missing = matches!(&error, narrative_project::Error::UnindexedChapter(_))
        || matches!(&error, narrative_project::Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound);
    if may_be_missing
        && project.manifest().is_ok_and(|manifest| {
            manifest.chapters.iter().any(|chapter| {
                chapter.document_id == document_id
                    && project.chapter_file_missing(&chapter.file_name)
            })
        })
    {
        return Error::MissingChapterFile;
    }
    error.into()
}

fn resolve_selection(project: &Project, binding: &SceneBinding) -> Result<(usize, usize)> {
    let manifest = project.manifest()?;
    let (index, chapter) = manifest
        .chapters
        .iter()
        .enumerate()
        .find(|(_, chapter)| chapter.document_id == binding.document_id)
        .ok_or(narrative_project::Error::UnknownDocument(
            binding.document_id,
        ))?;
    let revision = latest(chapter)?;
    if revision.id != binding.revision_id || revision.sha256 != binding.revision_sha256 {
        return Err(Error::ChangedChapter);
    }
    let scene = revision
        .scenes
        .iter()
        .position(|scene| scene.id == binding.scene_id)
        .ok_or(Error::ChangedScene)?;
    Ok((index + 1, scene + 1))
}
