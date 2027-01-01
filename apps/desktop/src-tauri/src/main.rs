#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod books_import;
mod comparison_pdf;
mod git;
mod local_key;
mod localization;
mod menu;
mod preferences;
mod problems;
mod recent;
mod spelling;
mod starting;
mod subscription;
mod themes;
mod updates;

use narrative_core::{ByteRange, ContentHash};
use narrative_editor::{
    AuthoringCommand, ChangeImpactRequest, ChapterBinding, Editor, EditorialReviewRequest,
    EditorialTurn, ExtractionRequest, KnowledgeRequest, ManuscriptSettings, NoteTurn,
    NotebookRequest, OpenAiPlan, PassageTurn, Prepare, RangeBuffer, RewriteRef, RewriteSelection,
    RewriteTurn, SpecialistTurn, StylistRequest, TrackSettings, TranslationRequest, Workspace,
    WorldbuildingRequest, WorldbuildingSource, book_export::ExportOptions,
};
use preferences::AiTask;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use uuid::Uuid;

type UiResult<T> = Result<T, String>;

#[derive(Default)]
struct Desktop {
    editor: Mutex<Option<Arc<Editor>>>,
    pending_import: Mutex<Option<PendingImport>>,
    pending_books: Mutex<Option<books_import::PendingBooks>>,
    dropped: Mutex<Vec<PathBuf>>,
    close_ready: AtomicBool,
    /// Whether the author wants the menu bar, and not only its icon.
    menu_bar: AtomicBool,
    /// Held until the window is ready, so that another Plume waits for it.
    starting: Mutex<Option<std::fs::File>>,
    preferences: Mutex<()>,
    plan_sign_in: Mutex<Option<Arc<AtomicBool>>>,
}

struct PendingImport {
    editor: Arc<Editor>,
    book: Option<Uuid>,
    paths: Vec<PathBuf>,
    preview_sha256: ContentHash,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrialBatchRun {
    index: usize,
    run_id: Uuid,
    approval: ContentHash,
    candidate: preferences::Candidate,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum TrialRunStatus {
    Active,
    Done,
    Failed,
    Stopped,
}

#[derive(Clone, Serialize)]
struct TrialBatchProgress {
    project_id: Uuid,
    trial_id: Uuid,
    position: usize,
    status: TrialRunStatus,
    elapsed_ms: u64,
    reasoning_tokens: u64,
    output_tokens: u64,
}

impl Desktop {
    fn activate_project(
        &self,
        app: &tauri::AppHandle,
        editor: Editor,
        path: &std::path::Path,
    ) -> UiResult<Workspace> {
        let workspace = editor.workspace().map_err(message)?;
        *self.editor.lock().map_err(message)? = Some(Arc::new(editor));
        *self.pending_import.lock().map_err(message)? = None;
        recent::remember_open(app, path, &workspace);
        if let Err(error) = preferences::install_project_menu(app) {
            eprintln!("Could not update the project menu: {error}");
        }
        Ok(workspace)
    }

    fn has_project(&self) -> UiResult<bool> {
        Ok(self.editor.lock().map_err(message)?.is_some())
    }

    fn current(&self, project_id: Option<Uuid>) -> UiResult<Arc<Editor>> {
        let guard = self.editor.lock().map_err(message)?;
        let editor = guard.as_ref().ok_or("Open a project first.")?;
        if project_id.is_some_and(|id| id != editor.project_id()) {
            return Err(
                "The active project changed. Reopen this chapter before continuing.".into(),
            );
        }
        Ok(Arc::clone(editor))
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Request {
    Workspace,
    GitStatus,
    GitChapterDiff {
        file_name: String,
    },
    GitCommitFiles,
    GitCommitOverview,
    GitCommitPreview {
        file: git::CommitFile,
        commit: Option<String>,
    },
    GitCommit {
        files: Vec<git::CommitFile>,
        message: String,
        #[serde(default)]
        all_chapters: bool,
    },
    PreviewGitCommitMessage {
        files: Vec<git::CommitFile>,
    },
    RunGitCommitMessage {
        files: Vec<git::CommitFile>,
        run_id: Uuid,
        approval: ContentHash,
    },
    WatchDisk {
        known_generation: Option<u64>,
        document_id: Option<Uuid>,
    },
    UpdateManuscriptSettings {
        expected: ManuscriptSettings,
        settings: ManuscriptSettings,
    },
    FinishImport {
        preview_sha256: ContentHash,
        accept: bool,
    },
    Chapter {
        document_id: Uuid,
    },
    Notebook {
        command: NotebookRequest,
    },
    /// Keeps a copy of a document that the author picks.
    AddReference,
    PreviewNoteTurn {
        turn: NoteTurn,
    },
    RunNoteTurn {
        turn: NoteTurn,
        run_id: Uuid,
        approval: ContentHash,
    },
    AddBook {
        title: String,
    },
    RenameBook {
        book: Uuid,
        previous: String,
        title: String,
    },
    MoveBook {
        book: Uuid,
        to: usize,
    },
    /// Changes when the story of a book takes place, not when it is read.
    MoveBookInStory {
        book: Uuid,
        to: usize,
    },
    CreateChapter {
        /// The book of a saga that receives the chapter.
        #[serde(default)]
        book: Option<Uuid>,
        document_id: Uuid,
        file_name: String,
    },
    MoveChapter {
        document_id: Uuid,
        /// The chapter that follows it; none for the last place.
        before: Option<Uuid>,
    },
    RenameChapter {
        binding: ChapterBinding,
        previous: String,
        file_name: String,
    },
    RenameScene {
        binding: ChapterBinding,
        scene_id: Uuid,
        previous: Option<String>,
        title: Option<String>,
    },
    ArchiveChapter {
        binding: ChapterBinding,
        file_name: String,
    },
    RemoveScene {
        binding: ChapterBinding,
        scene_id: Uuid,
    },
    ChapterVersions {
        document_id: Uuid,
    },
    VersionText {
        document_id: Uuid,
        revision_id: Uuid,
    },
    RestoreVersion {
        binding: ChapterBinding,
        revision_id: Uuid,
    },
    PreviewMarkdown {
        chapter: Option<Uuid>,
        text: String,
    },
    MarkdownFootnotes {
        text: String,
    },
    PrepareSceneCreation {
        binding: ChapterBinding,
        after_scene_id: Option<Uuid>,
        markdown: String,
    },
    ApplySceneCreation {
        proposal: ContentHash,
    },
    Statistics {
        #[serde(default)]
        book: Option<Uuid>,
        binding: Option<ChapterBinding>,
    },
    ChapterSceneStatistics {
        binding: ChapterBinding,
    },
    TextStatistics {
        text: String,
    },
    Save {
        binding: ChapterBinding,
        scene_id: Option<Uuid>,
        text: String,
    },
    PinRange {
        buffer: RangeBuffer,
        selection_utf16: ByteRange,
    },
    ProposeRange {
        scope_sha256: ContentHash,
        range_id: Uuid,
        replacement: String,
    },
    ApplyRange {
        patch_id: ContentHash,
        result_sha256: ContentHash,
        buffer: RangeBuffer,
    },
    Authoring {
        command: AuthoringCommand,
    },
    StartPassageRevision {
        scope: ContentHash,
        instruction: String,
    },
    StartPassageInsertion {
        scope: ContentHash,
        instruction: String,
    },
    PreviewPassageRevision {
        turn: PassageTurn,
    },
    GeneratePassageRevision {
        turn: PassageTurn,
        run_id: Uuid,
        approval: ContentHash,
    },
    PreviewRewrite {
        turn: RewriteTurn,
    },
    GenerateRewrite {
        turn: RewriteTurn,
        run_id: Uuid,
        approval: ContentHash,
    },
    StopRewrite {
        run_id: Uuid,
    },
    /// Elapsed time and streamed token counts of an active run.
    RunProgress {
        run_id: Uuid,
    },
    DismissRewrite {
        proposal: RewriteRef,
    },
    InspectRewrite {
        reference: RewriteRef,
    },
    AiChangeHistory,
    ApplyRewrite {
        selection: RewriteSelection,
    },
    UndoRewrite {
        selection: RewriteSelection,
        accepted: ChapterBinding,
    },
    Workflows {
        document_id: Uuid,
    },
    Prepare {
        options: Prepare,
    },
    Run {
        id: Uuid,
        approval: Option<ContentHash>,
    },
    PrepareMeteredRecovery {
        id: Uuid,
        connection: OpenAiPlan,
    },
    Inspect {
        id: Uuid,
    },
    Cancel {
        id: Uuid,
    },
    Accept {
        id: Uuid,
        patch_id: ContentHash,
        result_sha256: ContentHash,
    },
    Worldbuilding {
        command: WorldbuildingRequest,
    },
    Knowledge {
        command: KnowledgeRequest,
    },
    Extraction {
        command: ExtractionRequest,
    },
    Stylist {
        command: StylistRequest,
    },
    PreviewSpecialist {
        turn: SpecialistTurn,
    },
    RunSpecialist {
        turn: SpecialistTurn,
        run_id: Uuid,
        approval: ContentHash,
    },
    EditorialReview {
        command: EditorialReviewRequest,
    },
    Assistant {
        command: narrative_editor::AssistantRequest,
    },
    PreviewEditorialReview {
        turn: EditorialTurn,
        /// A trial configuration in place of the saved model and effort.
        #[serde(default)]
        candidate: Option<preferences::Candidate>,
    },
    RunEditorialReview {
        turn: EditorialTurn,
        run_id: Uuid,
        approval: ContentHash,
        #[serde(default)]
        candidate: Option<preferences::Candidate>,
    },
    PreviewChapterSummaries {
        #[serde(default)]
        book: Option<Uuid>,
        /// One chapter by number; none for every chapter.
        #[serde(default)]
        chapter: Option<usize>,
    },
    RunChapterSummaries {
        #[serde(default)]
        book: Option<Uuid>,
        #[serde(default)]
        chapter: Option<usize>,
        run_id: Uuid,
        approval: ContentHash,
    },
    /// What the model found so far in the book's scenes.
    StoryAnalysis,
    PreviewStoryAnalysis {
        /// One scene to read again; none for every new or changed scene.
        #[serde(default)]
        again: Option<Uuid>,
    },
    RunStoryAnalysis {
        #[serde(default)]
        again: Option<Uuid>,
        run_id: Uuid,
        approval: ContentHash,
    },
    /// The scenes of the book that has a chapter, each with its last check.
    BookChecks {
        document_id: Uuid,
    },
    /// The author says that a point of a check is no problem, or takes that back.
    DismissCheckPoint {
        scene_id: Uuid,
        point: narrative_editor::DismissedPoint,
        dismissed: bool,
    },
    /// Writing the text of a page of the bible from the scenes that name it.
    PreviewArticle {
        page: Uuid,
        /// Writes every part again, also those that still tell the book as it is.
        #[serde(default)]
        again: bool,
    },
    RunArticle {
        page: Uuid,
        #[serde(default)]
        again: bool,
        run_id: Uuid,
        approval: ContentHash,
    },
    /// The author's answer to a suggestion: accept, refuse, take back or place.
    AnswerStoryAnalysis {
        answer: narrative_editor::analysis::AnalysisAnswer,
    },
    /// The council presets and the roles the project can use.
    CouncilOptions,
    /// Plans a council on the open scene or selection; nothing is sent.
    PlanCouncil {
        turn: narrative_editor::council::CouncilTurn,
    },
    /// Plans a recheck of the roles an edit affected.
    RecheckCouncil {
        plan: ContentHash,
    },
    /// Runs or resumes an approved council plan.
    RunCouncil {
        plan: ContentHash,
        approval: ContentHash,
    },
    /// Where a council stands, read from its checkpoint.
    CouncilStatus {
        plan: ContentHash,
    },
    /// Records the author's decision on one council finding.
    DecideCouncil {
        plan: ContentHash,
        decision: narrative_editor::council::CouncilDecision,
    },
    /// Proposes a decision drafted from a council finding to the decision
    /// registry.
    ProposeCouncilDecision {
        plan: ContentHash,
        proposal: narrative_editor::council::CouncilDecisionProposal,
    },
    ModelTrial {
        command: narrative_editor::ModelTrialRequest,
    },
    /// Freezes a request and records a comparison of settings on it.
    CreateModelTrial {
        source: narrative_editor::TrialSource,
        #[serde(default)]
        name: String,
        #[serde(default)]
        configurations: Vec<narrative_editor::TrialConfiguration>,
        #[serde(default)]
        candidate: Option<preferences::Candidate>,
    },
    PreviewModelTrialRun {
        id: Uuid,
        index: usize,
        task: narrative_editor::TrialTask,
        #[serde(default)]
        candidate: Option<preferences::Candidate>,
    },
    RunModelTrial {
        id: Uuid,
        index: usize,
        task: narrative_editor::TrialTask,
        run_id: Uuid,
        approval: ContentHash,
        #[serde(default)]
        candidate: Option<preferences::Candidate>,
    },
    RunModelTrialBatch {
        id: Uuid,
        task: narrative_editor::TrialTask,
        runs: Vec<TrialBatchRun>,
    },
    Diagnostics {
        command: narrative_editor::diagnostics::DiagnosticsRequest,
    },
    ChangeImpact {
        command: ChangeImpactRequest,
    },
    RunImpactScan {
        approval: ContentHash,
    },
    CancelImpactScan {
        approval: ContentHash,
    },
    Translation {
        command: TranslationRequest,
    },
    TranslationFacts {
        command: narrative_editor::TranslationFactsRequest,
    },
    TranslationExamples {
        track: TrackSettings,
        document_id: Uuid,
        alignment: ContentHash,
        group_id: Uuid,
    },
}

impl Request {
    /// The task whose model and effort this request uses, if it has one.
    fn ai_task(&self) -> Option<AiTask> {
        match self {
            Self::StartPassageRevision { .. }
            | Self::StartPassageInsertion { .. }
            | Self::PreviewPassageRevision { .. }
            | Self::GeneratePassageRevision { .. }
            | Self::PreviewRewrite { .. }
            | Self::GenerateRewrite { .. } => Some(AiTask::Rewrite),
            Self::BookChecks { .. }
            | Self::PreviewSpecialist { .. }
            | Self::RunSpecialist { .. }
            | Self::PlanCouncil { .. }
            | Self::RecheckCouncil { .. }
            | Self::RunCouncil { .. } => Some(AiTask::Review),
            Self::PreviewEditorialReview { turn, .. } | Self::RunEditorialReview { turn, .. } => {
                Some(AiTask::from(turn))
            }
            // Summaries, the analysis and the notes of a page use the question model, at low effort.
            // The text of a page has its own: see `page_connections`.
            Self::PreviewStoryAnalysis { .. }
            | Self::RunStoryAnalysis { .. }
            | Self::PreviewArticle { .. }
            | Self::RunArticle { .. }
            | Self::PreviewChapterSummaries { .. }
            | Self::RunChapterSummaries { .. }
            | Self::PreviewGitCommitMessage { .. }
            | Self::RunGitCommitMessage { .. } => Some(AiTask::Question),
            Self::PreviewNoteTurn { turn } | Self::RunNoteTurn { turn, .. } => {
                Some(note_task(turn))
            }
            Self::CreateModelTrial { source, .. } => Some(trial_task(source.task())),
            Self::PreviewModelTrialRun { task, .. } | Self::RunModelTrial { task, .. } => {
                Some(trial_task(*task))
            }
            _ => None,
        }
    }

    fn take_candidate(&mut self) -> Option<preferences::Candidate> {
        match self {
            Self::PreviewEditorialReview { candidate, .. }
            | Self::RunEditorialReview { candidate, .. }
            | Self::CreateModelTrial { candidate, .. }
            | Self::PreviewModelTrialRun { candidate, .. }
            | Self::RunModelTrial { candidate, .. } => candidate.take(),
            _ => None,
        }
    }

    /// Whether the request asks a model, or needs the limits of one. The others only need the AI to
    /// be on: they work while the local server is stopped.
    fn uses_connection(&self) -> bool {
        self.ai_task().is_some() || matches!(self, Self::Prepare { .. })
    }

    fn requires_ai(&self) -> bool {
        // A request that picks a model by task always needs the AI settings:
        // without them its handler has no connection to use.
        if self.ai_task().is_some() {
            return true;
        }
        match self {
            Self::Authoring { .. }
            | Self::StartPassageRevision { .. }
            | Self::StartPassageInsertion { .. }
            | Self::PreviewPassageRevision { .. }
            | Self::GeneratePassageRevision { .. }
            | Self::PreviewRewrite { .. }
            | Self::GenerateRewrite { .. }
            | Self::DismissRewrite { .. }
            | Self::InspectRewrite { .. }
            | Self::ApplyRewrite { .. }
            | Self::UndoRewrite { .. }
            | Self::Workflows { .. }
            | Self::Prepare { .. }
            | Self::Run { .. }
            | Self::PrepareMeteredRecovery { .. }
            | Self::Inspect { .. }
            | Self::Accept { .. }
            | Self::Extraction { .. }
            | Self::Stylist { .. }
            | Self::PreviewSpecialist { .. }
            | Self::RunSpecialist { .. }
            | Self::PreviewEditorialReview { .. }
            | Self::RunEditorialReview { .. }
            | Self::PreviewStoryAnalysis { .. }
            | Self::RunStoryAnalysis { .. }
            | Self::PreviewArticle { .. }
            | Self::RunArticle { .. }
            | Self::PreviewChapterSummaries { .. }
            | Self::RunChapterSummaries { .. }
            | Self::PreviewGitCommitMessage { .. }
            | Self::RunGitCommitMessage { .. }
            | Self::PlanCouncil { .. }
            | Self::RecheckCouncil { .. }
            | Self::RunCouncil { .. }
            | Self::CreateModelTrial { .. }
            | Self::PreviewModelTrialRun { .. }
            | Self::RunModelTrial { .. }
            | Self::RunModelTrialBatch { .. }
            | Self::RunImpactScan { .. } => true,
            Self::ChangeImpact { command } => matches!(
                command,
                ChangeImpactRequest::SemanticPlan { .. } | ChangeImpactRequest::SemanticShow { .. }
            ),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_registered_command_is_in_the_app_manifest_and_editor_capability() {
        let main = include_str!("main.rs");
        let marker = concat!("tauri::generate_handler", "![");
        let start = main.find(marker).expect("handler list") + marker.len();
        let end = start + main[start..].find(']').expect("handler list end");
        let manifest = include_str!("../build.rs");
        let capability = include_str!("../capabilities/editor.json");
        let commands: Vec<_> = main[start..end]
            .split(',')
            .filter_map(|path| path.trim().rsplit("::").next())
            .filter(|name| !name.is_empty())
            .collect();
        assert!(commands.contains(&"plan_sign_in"));
        for command in commands {
            assert!(
                manifest.contains(&format!("\"{command}\"")),
                "{command} is missing from build.rs"
            );
            let permission = format!("\"allow-{}\"", command.replace('_', "-"));
            assert!(
                capability.contains(&permission),
                "{permission} is missing from capabilities/editor.json"
            );
        }
    }

    #[test]
    fn manual_mode_keeps_hand_editing_and_blocks_assisted_commands() {
        let id = Uuid::nil();
        let checked = [
            (Request::Workflows { document_id: id }, true),
            (Request::Run { id, approval: None }, true),
            (
                Request::Extraction {
                    command: ExtractionRequest::List,
                },
                true,
            ),
            (
                Request::Stylist {
                    command: StylistRequest::List { document_id: id },
                },
                true,
            ),
            (
                Request::Diagnostics {
                    command: narrative_editor::diagnostics::DiagnosticsRequest::Analyze {
                        input: narrative_editor::diagnostics::AnalysisSource::Saved {
                            document_id: id,
                            scene_id: None,
                        },
                    },
                },
                false,
            ),
            (
                Request::Authoring {
                    command: AuthoringCommand::List { document_id: id },
                },
                true,
            ),
            (
                Request::ChangeImpact {
                    command: ChangeImpactRequest::Options,
                },
                false,
            ),
            (Request::Chapter { document_id: id }, false),
            (
                Request::Notebook {
                    command: NotebookRequest::List { whole: false },
                },
                false,
            ),
            (Request::Cancel { id }, false),
            (
                Request::PreviewChapterSummaries {
                    book: None,
                    chapter: None,
                },
                true,
            ),
            (Request::StoryAnalysis, false),
            (
                Request::AnswerStoryAnalysis {
                    answer: narrative_editor::analysis::AnalysisAnswer::CreatePages {
                        names: Vec::new(),
                    },
                },
                false,
            ),
            (Request::PreviewStoryAnalysis { again: None }, true),
            (Request::BookChecks { document_id: id }, true),
            (
                Request::PreviewArticle {
                    page: id,
                    again: false,
                },
                true,
            ),
            (
                Request::RunArticle {
                    page: id,
                    again: true,
                    run_id: id,
                    approval: ContentHash::of(b""),
                },
                true,
            ),
            (
                Request::RunStoryAnalysis {
                    again: Some(id),
                    run_id: id,
                    approval: ContentHash::of(b""),
                },
                true,
            ),
            (Request::CouncilOptions, false),
            (
                Request::CouncilStatus {
                    plan: ContentHash::of(b""),
                },
                false,
            ),
            (
                Request::RunCouncil {
                    plan: ContentHash::of(b""),
                    approval: ContentHash::of(b""),
                },
                true,
            ),
            (
                Request::RecheckCouncil {
                    plan: ContentHash::of(b""),
                },
                true,
            ),
            (
                Request::RunChapterSummaries {
                    book: None,
                    chapter: Some(1),
                    run_id: id,
                    approval: ContentHash::of(b""),
                },
                true,
            ),
        ];
        for (request, expected) in checked {
            assert_eq!(request.requires_ai(), expected);
            // A request that asks a model must also get the AI.
            if request.uses_connection() {
                assert!(request.requires_ai());
            }
        }
    }

    #[test]
    fn what_is_already_written_needs_no_answer_from_the_local_server() {
        let id = Uuid::nil();
        for request in [
            Request::Workflows { document_id: id },
            Request::Inspect { id },
            Request::Extraction {
                command: ExtractionRequest::List,
            },
            Request::Authoring {
                command: AuthoringCommand::List { document_id: id },
            },
        ] {
            assert!(request.requires_ai() && !request.uses_connection());
        }
        assert!(Request::BookChecks { document_id: id }.uses_connection());
    }
}

#[tauri::command]
async fn choose_project(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    locale: Option<String>,
) -> UiResult<Option<Workspace>> {
    let labels = preferences::active_labels(&app);
    let Some(folder) = app
        .dialog()
        .file()
        .set_title(labels.get(if locale.is_some() {
            "choose-new-project-folder"
        } else {
            "open-project-folder"
        }))
        .blocking_pick_folder()
    else {
        return Ok(None);
    };
    let path = folder.into_path().map_err(message)?;
    let editor = match locale {
        Some(locale) => Editor::create(&path, locale.parse().map_err(message)?),
        None => Editor::open(&path),
    }
    .map_err(message)?;
    desktop.activate_project(&app, editor, &path).map(Some)
}

fn project_git_directory(editor: &Editor) -> UiResult<PathBuf> {
    let directory = editor.manuscript_directory().map_err(message)?;
    if git::is_project_worktree(&directory).map_err(message)? {
        Ok(directory)
    } else {
        Err("This project has no Git working tree of its own.".into())
    }
}

#[tauri::command]
async fn editor_request(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    project_id: Option<Uuid>,
    request: Request,
) -> UiResult<serde_json::Value> {
    problems::answered(answer(app, desktop, project_id, request)).await
}

async fn answer(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    project_id: Option<Uuid>,
    mut request: Request,
) -> UiResult<serde_json::Value> {
    if matches!(request, Request::Workspace) {
        let editor = desktop.editor.lock().map_err(message)?.clone();
        return match editor {
            Some(editor) => value(editor.workspace()),
            None => Ok(serde_json::Value::Null),
        };
    }
    let editor = desktop.current(Some(project_id.ok_or("A project selection is required.")?))?;
    let ai = if request.uses_connection() {
        Some(resolve_ai(&app, request.ai_task(), request.take_candidate()).await?)
    } else {
        if request.requires_ai() {
            preferences::require_ai(&app)?;
        }
        None
    };
    match request {
        Request::Workspace => unreachable!("workspace is handled before project selection"),
        Request::GitStatus => tauri::async_runtime::spawn_blocking(move || {
            let directory = editor.manuscript_directory().map_err(message)?;
            if git::is_project_worktree(&directory).map_err(message)? {
                value(git::status(&directory))
            } else {
                Ok(serde_json::Value::Null)
            }
        })
        .await
        .map_err(message)?,
        Request::GitChapterDiff { file_name } => tauri::async_runtime::spawn_blocking(move || {
            let directory = project_git_directory(&editor)?;
            value(git::chapter_diff(&directory, &file_name))
        })
        .await
        .map_err(message)?,
        Request::GitCommitFiles => tauri::async_runtime::spawn_blocking(move || {
            value(git::commit_files(&project_git_directory(&editor)?))
        })
        .await
        .map_err(message)?,
        Request::GitCommitOverview => tauri::async_runtime::spawn_blocking(move || {
            value(git::commit_overview(&project_git_directory(&editor)?))
        })
        .await
        .map_err(message)?,
        Request::GitCommitPreview { file, commit } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(git::commit_preview(
                    &project_git_directory(&editor)?,
                    &file,
                    commit.as_deref(),
                ))
            })
            .await
            .map_err(message)?
        }
        Request::GitCommit {
            files,
            message: commit_message,
            all_chapters,
        } => tauri::async_runtime::spawn_blocking(move || {
            value(git::commit(
                &project_git_directory(&editor)?,
                &files,
                &commit_message,
                all_chapters,
            ))
        })
        .await
        .map_err(message)?,
        Request::WatchDisk {
            known_generation,
            document_id,
        } => tauri::async_runtime::spawn_blocking(move || {
            value(editor.watch_disk(known_generation, document_id))
        })
        .await
        .map_err(message)?,
        Request::UpdateManuscriptSettings { expected, settings } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.update_manuscript_settings(&expected, settings))
            })
            .await
            .map_err(message)?
        }
        Request::FinishImport {
            preview_sha256,
            accept,
        } => {
            let pending = desktop
                .pending_import
                .lock()
                .map_err(message)?
                .take_if(|pending| {
                    Arc::ptr_eq(&pending.editor, &editor)
                        && pending.preview_sha256 == preview_sha256
                });
            if !accept {
                return Ok(serde_json::Value::Null);
            }
            let pending = pending
                .ok_or("This import preview is no longer available. Select the files again.")?;
            value(editor.import_reviewed(pending.book, &pending.paths, &preview_sha256))
        }
        Request::Chapter { document_id } => chapter_value(editor.chapter(document_id)),
        Request::Notebook { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.notebook(command)))
                .await
                .map_err(message)?
        }
        Request::AddReference => {
            let labels = preferences::active_labels(&app);
            let Some(file) = app
                .dialog()
                .file()
                .set_title(labels.get("carnet-reference-add"))
                .add_filter(
                    labels.get("carnet-references"),
                    &["md", "markdown", "txt", "pdf", "docx", "docm"],
                )
                .blocking_pick_file()
            else {
                return Ok(serde_json::Value::Null);
            };
            let path = file.into_path().map_err(message)?;
            tauri::async_runtime::spawn_blocking(move || value(editor.add_reference(&path)))
                .await
                .map_err(message)?
        }
        Request::PreviewNoteTurn { turn } => {
            let connection = ai
                .expect("a question about a note requires AI")
                .passage_connection(note_task(&turn))?;
            value(editor.preview_note_turn(&connection, &turn))
        }
        Request::RunNoteTurn {
            turn,
            run_id,
            approval,
        } => {
            let connection = ai
                .expect("a question about a note requires AI")
                .passage_connection(note_task(&turn))?;
            generation_value(
                editor
                    .run_note_turn(&connection, &turn, run_id, &approval)
                    .await,
            )
        }
        Request::AddBook { title } => {
            let labels = preferences::active_labels(&app);
            value(editor.add_book(&title, labels.get("first-book-title")))
        }
        Request::RenameBook {
            book,
            previous,
            title,
        } => value(editor.rename_book(book, &previous, &title)),
        Request::MoveBook { book, to } => value(editor.move_book(book, to)),
        Request::MoveBookInStory { book, to } => value(editor.move_book_in_story(book, to)),
        Request::CreateChapter {
            book,
            document_id,
            file_name,
        } => value(editor.create_blank_chapter(book, document_id, &file_name)),
        Request::MoveChapter {
            document_id,
            before,
        } => value(editor.move_chapter(document_id, before)),
        Request::RenameChapter {
            binding,
            previous,
            file_name,
        } => value(editor.rename_chapter(&binding, &previous, &file_name)),
        Request::RenameScene {
            binding,
            scene_id,
            previous,
            title,
        } => value(editor.rename_scene(&binding, scene_id, previous.as_deref(), title)),
        Request::ArchiveChapter { binding, file_name } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.archive_chapter(&binding, &file_name))
            })
            .await
            .map_err(message)?
        }
        Request::RemoveScene { binding, scene_id } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.remove_scene(&binding, scene_id))
            })
            .await
            .map_err(message)?
        }
        Request::ChapterVersions { document_id } => value(editor.chapter_versions(document_id)),
        Request::VersionText {
            document_id,
            revision_id,
        } => value(editor.version_text(document_id, revision_id)),
        Request::RestoreVersion {
            binding,
            revision_id,
        } => tauri::async_runtime::spawn_blocking(move || {
            value(editor.restore_version(&binding, revision_id))
        })
        .await
        .map_err(message)?,
        Request::PreviewMarkdown { chapter, text } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.markdown_preview(chapter, &text))
            })
            .await
            .map_err(message)?
        }
        Request::MarkdownFootnotes { text } => tauri::async_runtime::spawn_blocking(move || {
            serde_json::to_value(editor.markdown_footnotes(&text)).map_err(message)
        })
        .await
        .map_err(message)?,
        Request::PrepareSceneCreation {
            binding,
            after_scene_id,
            markdown,
        } => value(editor.prepare_scene_creation(&binding, after_scene_id, &markdown)),
        Request::ApplySceneCreation { proposal } => value(editor.apply_scene_creation(&proposal)),
        Request::Statistics { book, binding } => tauri::async_runtime::spawn_blocking(move || {
            chapter_value(editor.manuscript_statistics(book, binding.as_ref()))
        })
        .await
        .map_err(message)?,
        Request::ChapterSceneStatistics { binding } => {
            tauri::async_runtime::spawn_blocking(move || {
                chapter_value(editor.chapter_scene_statistics(&binding))
            })
            .await
            .map_err(message)?
        }
        Request::TextStatistics { text } => tauri::async_runtime::spawn_blocking(move || {
            serde_json::to_value(narrative_editor::text_statistics(&text)).map_err(message)
        })
        .await
        .map_err(message)?,
        Request::Save {
            binding,
            scene_id,
            text,
        } => match scene_id {
            Some(scene_id) => chapter_value(editor.save_scene(&binding, scene_id, &text)),
            None => chapter_value(editor.save(&binding, &text)),
        },
        Request::PinRange {
            buffer,
            selection_utf16,
        } => value(editor.pin_range(&buffer, selection_utf16)),
        Request::ProposeRange {
            scope_sha256,
            range_id,
            replacement,
        } => value(editor.propose_range(&scope_sha256, range_id, replacement)),
        Request::ApplyRange {
            patch_id,
            result_sha256,
            buffer,
        } => value(editor.apply_range(&patch_id, &result_sha256, &buffer)),
        Request::Authoring { command } => value(editor.authoring(command)),
        Request::StartPassageRevision { scope, instruction } => value(
            editor.start_passage_revision(
                scope,
                instruction,
                &ai.expect("passage revision requires AI")
                    .passage_connection(AiTask::Rewrite)?,
            ),
        ),
        Request::StartPassageInsertion { scope, instruction } => value(
            editor.start_passage_insertion(
                scope,
                instruction,
                &ai.expect("passage insertion requires AI")
                    .passage_connection(AiTask::Rewrite)?,
            ),
        ),
        Request::PreviewPassageRevision { turn } => value(
            editor.preview_passage_revision(
                &turn,
                &ai.expect("passage revision requires AI")
                    .passage_connection(AiTask::Rewrite)?,
            ),
        ),
        Request::GeneratePassageRevision {
            turn,
            run_id,
            approval,
        } => generation_value(
            editor
                .generate_passage_revision(
                    &turn,
                    &ai.expect("passage revision requires AI")
                        .passage_connection(AiTask::Rewrite)?,
                    run_id,
                    &approval,
                )
                .await,
        ),
        Request::PreviewRewrite { turn } => value(
            editor.preview_rewrite(
                &turn,
                &ai.expect("rewrite requires AI")
                    .passage_connection(AiTask::Rewrite)?,
            ),
        ),
        Request::GenerateRewrite {
            turn,
            run_id,
            approval,
        } => generation_value(
            editor
                .generate_rewrite(
                    &turn,
                    &ai.expect("rewrite requires AI")
                        .passage_connection(AiTask::Rewrite)?,
                    run_id,
                    &approval,
                )
                .await,
        ),
        Request::StopRewrite { run_id } => Ok(editor.stop_composer_run(run_id).into()),
        Request::RunProgress { run_id } => {
            serde_json::to_value(editor.composer_run_progress(run_id)).map_err(message)
        }
        Request::DismissRewrite { proposal } => value(editor.dismiss_rewrite(&proposal)),
        Request::InspectRewrite { reference } => value(editor.inspect_rewrite(&reference)),
        Request::AiChangeHistory => {
            tauri::async_runtime::spawn_blocking(move || value(editor.ai_change_history()))
                .await
                .map_err(message)?
        }
        Request::ApplyRewrite { selection } => value(editor.apply_rewrite(&selection)),
        Request::UndoRewrite {
            selection,
            accepted,
        } => value(editor.undo_rewrite(&selection, &accepted)),
        Request::Extraction { command } => value(editor.extraction(command)),
        Request::Stylist { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.stylist(command)))
                .await
                .map_err(message)?
        }
        Request::PreviewSpecialist { turn } => value(
            editor.preview_specialist(
                &turn,
                &ai.expect("specialist review requires AI")
                    .passage_connection(AiTask::Review)?,
            ),
        ),
        Request::RunSpecialist {
            turn,
            run_id,
            approval,
        } => generation_value(
            editor
                .run_specialist(
                    &turn,
                    &ai.expect("specialist review requires AI")
                        .passage_connection(AiTask::Review)?,
                    run_id,
                    &approval,
                )
                .await,
        ),
        Request::EditorialReview { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.editorial_review(command)))
                .await
                .map_err(message)?
        }
        Request::ModelTrial { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.model_trial(command)))
                .await
                .map_err(message)?
        }
        Request::Assistant { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.assistant(command)))
                .await
                .map_err(message)?
        }
        Request::CreateModelTrial {
            source,
            name,
            configurations,
            ..
        } => {
            let connection = ai
                .expect("model trials require AI")
                .passage_connection(trial_task(source.task()))?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.create_model_trial(source, &name, configurations, &connection))
            })
            .await
            .map_err(message)?
        }
        Request::PreviewModelTrialRun {
            id, index, task, ..
        } => {
            let connection = ai
                .expect("model trials require AI")
                .passage_connection(trial_task(task))?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.preview_model_trial_run(id, index, task, &connection))
            })
            .await
            .map_err(message)?
        }
        Request::RunModelTrial {
            id,
            index,
            task,
            run_id,
            approval,
            ..
        } => {
            let connection = ai
                .expect("model trials require AI")
                .passage_connection(trial_task(task))?;
            generation_value(
                editor
                    .run_model_trial(id, index, task, &connection, run_id, &approval)
                    .await,
            )
        }
        Request::RunModelTrialBatch { id, task, runs } => {
            run_model_trial_batch(&app, &editor, id, task, runs).await
        }
        Request::PreviewEditorialReview { turn, .. } => {
            let connection = ai
                .expect("editorial review requires AI")
                .passage_connection(AiTask::from(&turn))?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.preview_editorial_review(&turn, &connection))
            })
            .await
            .map_err(message)?
        }
        Request::RunEditorialReview {
            turn,
            run_id,
            approval,
            ..
        } => {
            let connection = ai
                .expect("editorial review requires AI")
                .passage_connection(AiTask::from(&turn))?;
            generation_value(
                editor
                    .run_editorial_review(&turn, &connection, run_id, &approval)
                    .await,
            )
        }
        Request::DismissCheckPoint {
            scene_id,
            point,
            dismissed,
        } => value(editor.dismiss_check_point(scene_id, point, dismissed)),
        Request::BookChecks { document_id } => {
            let connection = ai
                .expect("checking scenes requires AI")
                .passage_connection(AiTask::Review)?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.book_checks(document_id, &connection))
            })
            .await
            .map_err(message)?
        }
        request @ (Request::PreviewGitCommitMessage { .. }
        | Request::RunGitCommitMessage { .. }) => {
            let (files, authorization) = match request {
                Request::PreviewGitCommitMessage { files } => (files, None),
                Request::RunGitCommitMessage {
                    files,
                    run_id,
                    approval,
                } => (files, Some((run_id, approval))),
                _ => unreachable!(),
            };
            let connection = narrative_editor::commit_message::connection(
                ai.expect("commit message drafting requires AI")
                    .passage_connection(AiTask::Question)?,
            );
            let git_editor = Arc::clone(&editor);
            let diff = tauri::async_runtime::spawn_blocking(move || {
                git::commit_patch(&project_git_directory(&git_editor)?, &files).map_err(message)
            })
            .await
            .map_err(message)??;
            if let Some((run_id, approval)) = authorization {
                generation_value(
                    editor
                        .run_commit_message(&connection, &diff, run_id, &approval)
                        .await,
                )
            } else {
                let preview = editor
                    .preview_commit_message(&connection, &diff)
                    .map_err(message)?;
                Ok(serde_json::json!({ "preview": preview, "diff": diff }))
            }
        }
        Request::PreviewChapterSummaries { book, chapter } => {
            let connection = narrative_editor::summaries::summary_connection(
                ai.expect("summaries require AI")
                    .passage_connection(AiTask::Question)?,
            );
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.preview_chapter_summaries(&connection, book, chapter))
            })
            .await
            .map_err(message)?
        }
        Request::RunChapterSummaries {
            book,
            chapter,
            run_id,
            approval,
        } => {
            let connection = narrative_editor::summaries::summary_connection(
                ai.expect("summaries require AI")
                    .passage_connection(AiTask::Question)?,
            );
            generation_value(
                editor
                    .run_chapter_summaries(&connection, book, chapter, run_id, &approval)
                    .await,
            )
        }
        Request::StoryAnalysis => {
            tauri::async_runtime::spawn_blocking(move || value(editor.story_analysis()))
                .await
                .map_err(message)?
        }
        Request::AnswerStoryAnalysis { answer } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.answer_story_analysis(answer))
            })
            .await
            .map_err(message)?
        }
        Request::PreviewStoryAnalysis { again } => {
            let connection = narrative_editor::analysis::analysis_connection(
                ai.expect("the analysis requires AI")
                    .passage_connection(AiTask::Question)?,
            );
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.preview_story_analysis(&connection, again))
            })
            .await
            .map_err(message)?
        }
        Request::RunStoryAnalysis {
            again,
            run_id,
            approval,
        } => {
            let connection = narrative_editor::analysis::analysis_connection(
                ai.expect("the analysis requires AI")
                    .passage_connection(AiTask::Question)?,
            );
            generation_value(
                editor
                    .run_story_analysis(&connection, again, run_id, &approval)
                    .await,
            )
        }
        Request::PreviewArticle { page, again } => {
            let connections =
                page_connections(&app, ai.expect("writing a page requires AI")).await?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.preview_article(&connections, page, again))
            })
            .await
            .map_err(message)?
        }
        Request::RunArticle {
            page,
            again,
            run_id,
            approval,
        } => {
            let connections =
                page_connections(&app, ai.expect("writing a page requires AI")).await?;
            generation_value(
                editor
                    .run_article(&connections, page, again, run_id, &approval)
                    .await,
            )
        }
        Request::CouncilOptions => value(editor.council_options()),
        Request::PlanCouncil { turn } => {
            let connection = ai
                .expect("councils require AI")
                .passage_connection(AiTask::Review)?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.draft_council_turn(turn, &connection))
            })
            .await
            .map_err(message)?
        }
        Request::RecheckCouncil { plan } => {
            let connection = ai
                .expect("councils require AI")
                .passage_connection(AiTask::Review)?;
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.draft_council_recheck(&plan, &connection))
            })
            .await
            .map_err(message)?
        }
        Request::RunCouncil { plan, approval } => {
            let connection = ai
                .expect("councils require AI")
                .passage_connection(AiTask::Review)?;
            value(editor.run_council(&plan, &approval, &connection).await)
        }
        Request::DecideCouncil { plan, decision } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.decide_council(&plan, decision))
            })
            .await
            .map_err(message)?
        }
        Request::ProposeCouncilDecision { plan, proposal } => {
            tauri::async_runtime::spawn_blocking(move || {
                value(editor.propose_council_decision(&plan, proposal))
            })
            .await
            .map_err(message)?
        }
        Request::CouncilStatus { plan } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.council_status(&plan)))
                .await
                .map_err(message)?
        }
        Request::Diagnostics { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.diagnostics(command)))
                .await
                .map_err(message)?
        }
        Request::Workflows { document_id } => value(editor.workflows(document_id)),
        Request::Prepare { mut options } => {
            let (openai, local) = ai.expect("editorial planning requires AI").plans()?;
            options.openai = openai;
            options.local = local;
            let state_path = if options.task == "rewrite_scene" {
                let Some(file) = app
                    .dialog()
                    .file()
                    .set_title("Select revision-bound character state")
                    .add_filter("Character state", &["json"])
                    .blocking_pick_file()
                else {
                    return Ok(serde_json::Value::Null);
                };
                Some(file.into_path().map_err(message)?)
            } else {
                None
            };
            value(editor.prepare(&options, state_path.as_deref()))
        }
        Request::Run { id, approval } => match approval {
            Some(approval) => {
                let local_key = |endpoint: &str| {
                    let server = preferences::local_server_at(&app, endpoint)?;
                    local_key::load(&app, server).ok().flatten()
                };
                value(editor.run_remote_with(id, &approval, local_key).await)
            }
            None => value(editor.run_mock(id)),
        },
        Request::PrepareMeteredRecovery { id, connection } => {
            value(editor.prepare_metered_recovery(id, &connection))
        }
        Request::Inspect { id } => value(editor.inspect(id)),
        Request::Cancel { id } => value(editor.cancel(id)),
        Request::Accept {
            id,
            patch_id,
            result_sha256,
        } => value(editor.accept_patch(id, &patch_id, &result_sha256)),
        Request::Translation { command } => value(editor.translation(command)),
        Request::ChangeImpact { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.change_impact(command)))
                .await
                .map_err(message)?
        }
        Request::RunImpactScan { approval } => {
            #[derive(Serialize, Clone)]
            struct ImpactProgress<'a> {
                project_id: Uuid,
                approval: &'a ContentHash,
                #[serde(flatten)]
                progress: narrative_editor::ScanProgress,
            }
            value(
                editor
                    .run_impact_scan(&approval, |progress| {
                        let _ = app.emit(
                            "change-impact-scan-progress",
                            ImpactProgress {
                                project_id: editor.project_id(),
                                approval: &approval,
                                progress,
                            },
                        );
                    })
                    .await,
            )
        }
        Request::CancelImpactScan { approval } => Ok(serde_json::Value::Bool(
            editor.cancel_impact_scan(&approval),
        )),
        Request::TranslationFacts { command } => {
            tauri::async_runtime::spawn_blocking(move || value(editor.translation_facts(command)))
                .await
                .map_err(message)?
        }
        Request::TranslationExamples {
            track,
            document_id,
            alignment,
            group_id,
        } => value(editor.translation_examples(track, document_id, &alignment, group_id)),
        Request::Knowledge { command } => editor.knowledge(command).map_err(message),
        Request::Worldbuilding { command } => {
            let source = if let Some(kind) = command.source() {
                let (title, label, extension) = match kind {
                    WorldbuildingSource::EntityMarkdown => {
                        ("Select an entity definition", "Markdown", "md")
                    }
                    WorldbuildingSource::DecisionJson => {
                        ("Select a decision definition", "JSON", "json")
                    }
                };
                let Some(file) = app
                    .dialog()
                    .file()
                    .set_title(title)
                    .add_filter(label, &[extension])
                    .blocking_pick_file()
                else {
                    return Ok(serde_json::Value::Null);
                };
                Some(file.into_path().map_err(message)?)
            } else {
                None
            };
            editor
                .worldbuilding(command, source.as_deref())
                .map_err(message)
        }
    }
}

#[tauri::command]
fn read_clipboard() -> UiResult<String> {
    let mut clipboard = arboard::Clipboard::new().map_err(message)?;
    match clipboard.get_text() {
        Ok(text) => Ok(text),
        Err(arboard::Error::ContentNotAvailable) => Ok(String::new()),
        Err(error) => Err(message(error)),
    }
}

/// The files that a book can be exported to.
#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
enum BookFormat {
    Docx,
    Epub,
}

/// A book in one file, and what the save dialog says about it.
struct WrittenBook {
    name: String,
    bytes: Vec<u8>,
    images: usize,
    title: &'static str,
    kind: &'static str,
    extension: &'static str,
}

#[cfg_attr(
    not(any(feature = "export-docx", feature = "export-epub")),
    allow(unused_variables)
)]
fn write_book(
    editor: &Editor,
    book: Option<Uuid>,
    format: BookFormat,
    options: ExportOptions,
) -> UiResult<WrittenBook> {
    match format {
        #[cfg(feature = "export-docx")]
        BookFormat::Docx => {
            let exported = editor.export_docx(book, options).map_err(message)?;
            Ok(WrittenBook {
                name: exported.file_name,
                bytes: exported.bytes,
                images: exported.images,
                title: "export-docx-title",
                kind: "Word",
                extension: "docx",
            })
        }
        #[cfg(feature = "export-epub")]
        BookFormat::Epub => {
            let exported = editor.export_epub(book, options).map_err(message)?;
            Ok(WrittenBook {
                name: exported.file_name,
                bytes: exported.bytes,
                images: exported.images,
                title: "export-epub-title",
                kind: "EPUB",
                extension: "epub",
            })
        }
        #[cfg(not(all(feature = "export-docx", feature = "export-epub")))]
        _ => Err("This version of Plume cannot export to this format.".into()),
    }
}

/// Writes a volume, or the whole project without one, as one file where the author says.
/// Returns nothing when they change their mind.
#[tauri::command]
async fn export_book(
    app: tauri::AppHandle,
    project_id: Uuid,
    book: Option<Uuid>,
    format: BookFormat,
    options: ExportOptions,
) -> UiResult<serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let editor = app.state::<Desktop>().current(Some(project_id))?;
        let labels = preferences::active_labels(&app);
        let exported = write_book(&editor, book, format, options)?;
        let Some(destination) = app
            .dialog()
            .file()
            .set_title(labels.get(exported.title))
            .set_file_name(&exported.name)
            .add_filter(exported.kind, &[exported.extension])
            .blocking_save_file()
        else {
            return Ok(serde_json::Value::Null);
        };
        let path = destination.into_path().map_err(message)?;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Word and some readers lock the file that they show.
        preferences::write_file(&path, &exported.bytes).map_err(|error| {
            let is_there = path.exists();
            if is_there {
                labels.get("export-book-open").replace("%name%", &name)
            } else {
                error
            }
        })?;
        Ok(serde_json::json!({ "name": name, "images": exported.images }))
    })
    .await
    .map_err(message)?
}

#[tauri::command]
async fn export_wiki(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    project_id: Uuid,
) -> UiResult<bool> {
    let editor = desktop.current(Some(project_id))?;
    let timestamp = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let xml = editor.export_story_bible(&timestamp).map_err(message)?;
    let labels = preferences::active_labels(&app);
    let Some(destination) = app
        .dialog()
        .file()
        .set_title(labels.get("export-wiki-title"))
        .set_file_name("story-bible.xml")
        .add_filter("MediaWiki XML", &["xml"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = destination.into_path().map_err(message)?;
    preferences::write_file(&path, xml.as_bytes())?;
    Ok(true)
}

/// Writes the notebook where the author says. The page gives it with the names of its language.
#[tauri::command]
async fn export_notebook(app: tauri::AppHandle, text: String) -> UiResult<bool> {
    let labels = preferences::active_labels(&app);
    let Some(destination) = app
        .dialog()
        .file()
        .set_title(labels.get("note-export-title"))
        .set_file_name(labels.get("note-export-file"))
        .add_filter("Markdown", &["md"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = destination.into_path().map_err(message)?;
    preferences::write_file(&path, text.as_bytes())?;
    Ok(true)
}

#[tauri::command]
async fn export_model_trial(
    app: tauri::AppHandle,
    desktop: tauri::State<'_, Desktop>,
    project_id: Uuid,
    id: Uuid,
    include_models: Option<bool>,
) -> UiResult<bool> {
    let editor = desktop.current(Some(project_id))?;
    let labels = preferences::active_labels(&app);
    let view = tauri::async_runtime::spawn_blocking(move || {
        value(editor.model_trial_report(id, include_models.unwrap_or_default()))
    })
    .await
    .map_err(message)??;
    let report: comparison_pdf::Report = serde_json::from_value(view).map_err(message)?;
    if !report.ready() {
        return Err(labels.get("assistant-comparison-waiting").into());
    }
    let Some(destination) = app
        .dialog()
        .file()
        .set_title(labels.get("assistant-comparison-pdf-title"))
        .set_file_name("plume-comparison.pdf")
        .add_filter("PDF", &["pdf"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = destination.into_path().map_err(message)?;
    tauri::async_runtime::spawn_blocking(move || {
        let pdf = comparison_pdf::render(&report, &labels)?;
        preferences::write_file(&path, &pdf)?;
        Ok(true)
    })
    .await
    .map_err(message)?
}

#[tauri::command]
fn editor_ready(app: tauri::AppHandle, desktop: tauri::State<'_, Desktop>) -> UiResult<()> {
    if desktop.has_project()? {
        preferences::install_project_menu(&app)?;
    }
    desktop.close_ready.store(true, Ordering::Release);
    drop(desktop.starting.lock().map_err(message)?.take());
    Ok(())
}

#[tauri::command]
fn close_editor(window: tauri::WebviewWindow) -> UiResult<()> {
    window.destroy().map_err(message)
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn chapter_value<T: Serialize>(
    result: Result<T, narrative_editor::Error>,
) -> UiResult<serde_json::Value> {
    match result {
        Err(narrative_editor::Error::MissingChapterFile) => Err("chapter_file_missing".into()),
        result => value(result),
    }
}

fn value<T: Serialize>(result: Result<T, impl std::fmt::Display>) -> UiResult<serde_json::Value> {
    serde_json::to_value(result.map_err(message)?).map_err(message)
}

/// The task whose saved settings a comparison of `task` starts from.
fn trial_task(task: narrative_editor::TrialTask) -> AiTask {
    match task {
        narrative_editor::TrialTask::Review => AiTask::Review,
        narrative_editor::TrialTask::Replace
        | narrative_editor::TrialTask::Continue
        | narrative_editor::TrialTask::Insert => AiTask::Rewrite,
    }
}

async fn resolve_ai(
    app: &tauri::AppHandle,
    task: Option<AiTask>,
    candidate: Option<preferences::Candidate>,
) -> UiResult<preferences::AiPreferences> {
    let mut ai = preferences::require_ai(app)?;
    ai.choose_connection(app, task, candidate).await?;
    Ok(ai)
}

/// `reading` takes the notes of a page. The connection the author chose for pages writes the text.
async fn page_connections(
    app: &tauri::AppHandle,
    reading: preferences::AiPreferences,
) -> UiResult<narrative_editor::analysis::PageConnections> {
    let writing = resolve_ai(app, Some(AiTask::Page), None).await?;
    Ok(narrative_editor::analysis::PageConnections::new(
        reading.passage_connection(AiTask::Question)?,
        writing.passage_connection(AiTask::Page)?,
        writing.page_effort(),
    ))
}

/// Keep the opened project for the entire batch, even when the editor navigates away.
async fn run_model_trial_batch(
    app: &tauri::AppHandle,
    editor: &Editor,
    id: Uuid,
    task: narrative_editor::TrialTask,
    runs: Vec<TrialBatchRun>,
) -> UiResult<serde_json::Value> {
    preferences::require_ai(app)?;
    let mut indexes = std::collections::BTreeSet::new();
    if !(2..=4).contains(&runs.len()) || runs.iter().any(|run| !indexes.insert(run.index)) {
        return Err("A comparison needs two to four distinct configurations.".into());
    }
    let mut errors = Vec::new();
    for (position, run) in runs.into_iter().enumerate() {
        let task_settings = trial_task(task);
        let run_id = run.run_id;
        let started = Instant::now();
        let publish = |status| {
            let live = editor.composer_run_progress(run_id);
            let _ = app.emit(
                "model-trial-progress",
                TrialBatchProgress {
                    project_id: editor.project_id(),
                    trial_id: id,
                    position,
                    status,
                    elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    reasoning_tokens: live.as_ref().map_or(0, |live| live.reasoning_tokens),
                    output_tokens: live.as_ref().map_or(0, |live| live.output_tokens),
                },
            );
        };
        let request = async {
            let connection = resolve_ai(app, Some(task_settings), Some(run.candidate))
                .await?
                .passage_connection(task_settings)?;
            generation_value(
                editor
                    .run_model_trial(id, run.index, task, &connection, run_id, &run.approval)
                    .await,
            )
        };
        publish(TrialRunStatus::Active);
        let mut request = std::pin::pin!(request);
        let cadence = Duration::from_millis(750);
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + cadence, cadence);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let result = loop {
            tokio::select! {
                biased;
                result = &mut request => break result,
                _ = timer.tick() => publish(TrialRunStatus::Active),
            }
        };
        match result {
            Ok(value) if value.is_null() => {
                publish(TrialRunStatus::Stopped);
                break;
            }
            Ok(_) => publish(TrialRunStatus::Done),
            Err(error) => {
                publish(TrialRunStatus::Failed);
                errors.push(error);
            }
        }
    }
    Ok(serde_json::json!({ "errors": errors }))
}

/// Writing a note again is a rewrite, and the rest a question.
fn note_task(turn: &NoteTurn) -> AiTask {
    match turn.rewrite {
        true => AiTask::Rewrite,
        false => AiTask::Question,
    }
}

fn generation_value<T: Serialize>(
    result: Result<T, narrative_editor::Error>,
) -> UiResult<serde_json::Value> {
    match result {
        Err(narrative_editor::Error::ComposerRunStopped) => Ok(serde_json::Value::Null),
        result => value(result),
    }
}

fn main() {
    let path = std::env::args_os().nth(1).map(PathBuf::from);
    let desktop = Desktop::default();
    if let Some(path) = &path {
        match Editor::open(path) {
            Ok(editor) => *desktop.editor.lock().expect("desktop state") = Some(Arc::new(editor)),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        };
    }
    *desktop.starting.lock().expect("desktop state") = starting::turn();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(desktop)
        .manage(updates::Updates::default())
        .setup(move |app| {
            problems::start(app.handle());
            if let Some(path) = &path
                && let Ok(editor) = app.state::<Desktop>().current(None)
                && let Ok(workspace) = editor.workspace()
            {
                recent::remember_open(app.handle(), path, &workspace);
            }
            Ok(())
        })
        .enable_macos_default_menu(false)
        .on_menu_event(menu::dispatch)
        .invoke_handler(tauri::generate_handler![
            choose_project,
            books_import::import_books,
            recent::recent_projects,
            recent::open_recent_project,
            recent::forget_recent_project,
            editor_request,
            spelling::check_spelling,
            spelling::spelling_suggestions,
            editor_ready,
            close_editor,
            preferences::load_preferences,
            preferences::installed_font_families,
            themes::local_themes,
            themes::open_themes_folder,
            preferences::open_settings_folder,
            preferences::licences_installed,
            preferences::open_licences,
            problems::problem_facts,
            problems::broke_before,
            problems::record_problem,
            problems::save_problem_report,
            preferences::save_preferences,
            preferences::update_translation_language,
            read_clipboard,
            export_book,
            export_wiki,
            export_notebook,
            export_model_trial,
            local_key::local_key_status,
            local_key::local_key_save,
            local_key::local_key_remove,
            local_key::local_models,
            subscription::plan_status,
            subscription::plan_sign_in,
            subscription::plan_cancel_sign_in,
            subscription::plan_sign_out,
            subscription::plan_models,
            subscription::plan_usage,
            subscription::plan_acknowledge_notice,
            subscription::plan_manage_usage,
            updates::updates_supported,
            updates::check_update,
            updates::download_update,
            updates::cancel_update,
            updates::install_update,
            updates::updated,
            menu::show_menu_bar,
            menu::open_menu
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(event) = event {
                books_import::drag(window, event);
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window
                    .state::<Desktop>()
                    .close_ready
                    .load(Ordering::Acquire)
                && window.emit("editor-close-requested", ()).is_ok()
            {
                api.prevent_close();
            }
        })
        .build(tauri::generate_context!())
        .expect("run Plume")
        .run(|_, event| {
            if let tauri::RunEvent::Exit = event {
                problems::end();
            }
        });
}
