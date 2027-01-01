pub mod analysis;
pub mod articles;
mod artifact;
pub mod authoring;
pub mod bible_view;
mod book;
pub mod canon;
mod catalog;
pub mod change_impact;
mod checks;
pub mod chronology;
mod copies;
pub mod council;
mod creation;
mod decision;
mod diagnostics;
pub mod dispatch_budget;
mod evidence;
pub mod extraction;
mod history;
mod identity;
mod images;
mod import;
mod issue;
pub mod knowledge;
pub mod library;
mod manifest;
mod manuscript;
mod markdown;
mod memory;
pub mod merge;
pub mod notebook;
mod organization;
mod patch;
mod readings;
mod removal;
mod scene_layout;
pub mod specialist;
mod storage;
pub mod storyline;
mod translation;
mod watch;
mod workflow;

use analysis::AnalysisReview;
pub use book::{Book, NewChapter, short_name};
use catalog::name_key;
pub use catalog::name_key as normalize_catalog_name;
pub use catalog::{
    Candidate, CandidateStatus, CatalogError, CatalogRevision, Entity, EntityMetadata,
    NameResolution, RetiredPage, RetiredPages,
};
pub use checks::{DismissedPoint, SceneCheckRecord};
pub use creation::{CreationApplied, CreationGrant, CreationPlacement, CreationReview};
pub use decision::{
    Decision, DecisionDefinition, DecisionDependency, DecisionError, DecisionEvent, DecisionImpact,
    DecisionRef, DecisionRevision, DecisionScope, DecisionStatus, DecisionSummary, DecisionVersion,
    DecisionVisibility, ImpactCoverage, ImpactDependency, ImpactDependent, ImpactEvidence,
    ImpactSide,
};
pub use diagnostics::adjacent_repetitions;
pub use evidence::ReferenceState;
pub use history::{History, MANIFEST_VERSION, SceneOutline, Scenes};
pub use images::{ImageEdit, ImageSource, PageImage, bitmap_type};
pub use import::{
    ImportChapter, ImportDisposition, ImportPreview, ImportScene, ImportSourceStatus,
};
pub use issue::{
    ISSUE_DESCRIPTION_BYTES, ISSUE_TITLE_BYTES, IssueDraft, IssueError, IssueReport, IssueStatus,
};
pub use manifest::{
    Block, BlockKind, Chapter, IdentityDiagnostic, Manifest, ManuscriptSettings, ProjectConfig,
    Revision, Scene,
};
pub use manuscript::ChapterWrite;
pub use organization::ChapterPlacement;
pub use patch::{
    AuthoringRangeContext, Operation as PatchEdit, PatchApplied, PatchError, PatchHunk,
    PatchOperation, PatchReview, PinnedRange, Proposal as PatchProposal, RangeBuffer, RangeReview,
    utf16_source_offset,
};
pub use readings::AnalysisStore;
pub use scene_layout::SceneLayoutEdit;
pub use translation::drafts::{
    DraftRevision, RevisionBinding, TranslationArtifact, TranslationDraftError,
};
pub use translation::glossary::{
    GlossaryError, NamingDecision, Term, TermApproval, TermDefinition, TermRevision, TermScope,
    TermStatus, TermWord, folded_words, term_words,
};
pub use translation::target_edit::{
    TargetEdit, TargetRangeChange, TargetRangePreview, preview_target_edit, preview_target_range,
    validate_translation_fragment,
};
pub use translation::{SourceApproval, TrackName, TranslationReference, TranslationTrack};
pub use watch::{ManuscriptWatcher, WatchProblem, WatchUpdate};
pub use workflow::WorkflowStorage;

use narrative_core::{ContentHash, Locale, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use storage::{MAX_METADATA_BYTES, MAX_SOURCE_BYTES, at};
use thiserror::Error;
use uuid::Uuid;

const CONFIG: &str = "narrative.toml";
const MANIFEST: &str = ".narrative/manifest.json";
const SNAPSHOTS: &str = ".narrative/snapshots";
const SEARCH_DATABASE: &str = ".narrative/index.sqlite";

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("unsafe project path or unsupported file type: {0}")]
    UnsafePath(PathBuf),
    #[error("{path} exceeds the {max_bytes}-byte limit")]
    TooLarge { path: PathBuf, max_bytes: u64 },
    #[error("{path} is not valid UTF-8: {source}")]
    Utf8 {
        path: PathBuf,
        source: std::str::Utf8Error,
    },
    #[error("project already exists at {0}")]
    AlreadyInitialized(PathBuf),
    #[error("scene separator must be a single CommonMark thematic break such as ***")]
    InvalidSeparator,
    #[error(
        "manual scene starts in revision {0} could not be resolved; use inspect --json and scene reset to review the layout"
    )]
    UnresolvedSceneLayout(Uuid),
    #[error("block {0} does not exist in this chapter")]
    UnknownSceneBlock(Uuid),
    #[error("scene {0} cannot be joined to a previous scene")]
    InvalidSceneJoin(usize),
    #[error("scene {0} has no Markdown block to anchor a manual start; join that scene first")]
    SceneWithoutAnchor(usize),
    #[error("a manual scene boundary would split a Markdown block")]
    InvalidSceneBoundary,
    #[error("expected a portable Markdown filename ending in .md: {0}")]
    InvalidFileName(PathBuf),
    #[error("the chapter or scene was renamed while this dialog was open")]
    ChapterOrSceneRenamed,
    #[error("use a single-line scene title of up to 512 UTF-8 bytes")]
    InvalidSceneTitle,
    #[error("scene {0} does not exist in this chapter")]
    UnknownScene(Uuid),
    #[error("removing this scene would change the Markdown structure of surrounding scenes")]
    InvalidSceneRemoval,
    #[error(
        "{0} already exists with different bytes; run index for an existing chapter or import under a different name"
    )]
    ImportConflict(PathBuf),
    #[error("the import selection repeats the chapter name {0:?}; select each destination once")]
    DuplicateImportName(String),
    #[error("the import preview changed; review the selected files again before importing")]
    StaleImportPreview,
    #[error(
        "a manuscript operation is pending; run recover before preparing or confirming an import"
    )]
    ImportPendingWrite,
    #[error("the manuscript manifest changed; prepare a new creation proposal")]
    StaleCreation,
    #[error("a manuscript operation is pending; run recover before preparing a creation proposal")]
    CreationPendingWrite,
    #[error("this creation target or insertion position is invalid")]
    InvalidCreationTarget,
    #[error("chapter filename {0} collides with an existing manuscript entry")]
    CreationCollision(String),
    #[error(
        "new scene content must fit one nonempty scene and preserve surrounding Markdown structure"
    )]
    InvalidCreatedScene,
    #[error("extraction cache artifact {0} failed its checksum or project binding")]
    CorruptExtractionCache(ContentHash),
    #[error("scene extraction artifact {0} does not exist")]
    UnknownExtractionArtifact(ContentHash),
    #[error("the extraction artifact belongs to a different scene")]
    MismatchedExtractionScene,
    #[error("the extraction scene or authorized inputs changed; prepare a new packet")]
    StaleExtraction,
    #[error("unsupported {format} schema version {found}; expected {SCHEMA_VERSION}")]
    UnsupportedVersion { format: &'static str, found: u32 },
    #[error("chapter {0} does not exist; chapter numbers start at 1")]
    UnknownChapter(usize),
    #[error("document {0} does not belong to this project")]
    UnknownDocument(Uuid),
    #[error("chapter filename {0} is already in use")]
    ChapterNameInUse(String),
    #[error(
        "chapter file {0} is absent at its recorded spelling; use --adopt for an external rename"
    )]
    RenameSourceMissing(String),
    #[error("the original chapter file {0} is still present")]
    AdoptSourcePresent(String),
    #[error("the renamed file {0} does not match the recorded revision")]
    AdoptContentMismatch(String),
    #[error(
        "interrupted rename {0} conflicts with the working files or manifest; preserve the rename journal and staging files before resolving the conflict"
    )]
    PendingRenameConflict(Uuid),
    #[error("chapter {0} has no recorded revision")]
    MissingRevision(String),
    #[error("snapshot checksum does not match {0}")]
    CorruptSnapshot(ContentHash),
    #[error("the saved history {0} is damaged")]
    CorruptHistory(ContentHash),
    #[error("this project was saved by a newer version of Plume (format {0})")]
    UnsupportedManifest(u32),
    #[error("{0} has changed since its last snapshot; run plume index first")]
    UnindexedChapter(String),
    #[error("chapter revision is stale; requested {requested}, current revision is {current}")]
    StaleRevision { requested: Uuid, current: Uuid },
    #[error("revision {0} does not belong to this chapter")]
    UnknownRevision(Uuid),
    #[error("revision {0} has no parent to undo to")]
    NoParentRevision(Uuid),
    #[error(
        "interrupted manuscript write for document {0} conflicts with the working manuscript or manifest; preserve both and resolve the conflict before retrying"
    )]
    PendingWriteConflict(Uuid),
    #[error(
        "multiple project write journals exist; preserve them and resolve the conflict before retrying"
    )]
    MultipleWriteJournals,
    #[error("unsafe or corrupt source ranges or identities in revision {0}")]
    InvalidRanges(Uuid),
    #[error("workflow {0} does not exist")]
    UnknownWorkflow(Uuid),
    #[error("workflow {0} already has an execution in progress")]
    WorkflowBusy(Uuid),
    #[error(transparent)]
    DispatchBudget(#[from] dispatch_budget::BudgetError),
    #[error("workflow artifact checksum does not match {0}")]
    CorruptWorkflowArtifact(ContentHash),
    #[error("source approval requires a nonempty author label")]
    MissingSourceApprover,
    #[error("a manuscript operation is pending; run plume index before approving a source")]
    SourceApprovalPendingWrite,
    #[error("the supplied SHA-256 does not match source revision {0}")]
    SourceApprovalHashMismatch(Uuid),
    #[error("source approval does not match its project or exact source revision: {0}")]
    InvalidSourceApproval(PathBuf),
    #[error("project settings: {0}")]
    DecodeConfig(#[from] toml::de::Error),
    #[error("project settings: {0}")]
    EncodeConfig(#[from] toml::ser::Error),
    #[error("the project has no book {0}")]
    UnknownBook(Uuid),
    #[error("the saga has no book number {0}")]
    UnknownBookNumber(usize),
    #[error("a saga holds at most {0} books")]
    TooManyBooks(usize),
    #[error("the title of a book must be a nonempty single line")]
    InvalidBookTitle,
    #[error("the list of books does not match the chapters or the folders of the project")]
    InvalidBooks,
    #[error(transparent)]
    Merge(#[from] merge::MergeError),
    #[error(transparent)]
    Notebook(#[from] notebook::NotebookError),
    #[error(transparent)]
    BibleView(#[from] bible_view::BibleViewError),
    #[error(transparent)]
    Library(library::LibraryError),
    #[error("say which book of the saga this chapter belongs to")]
    BookRequired,
    #[error("the manuscript title must be a nonempty single line")]
    InvalidManuscriptTitle,
    #[error("the manuscript properties changed on disk; reopen the properties and try again")]
    StaleManuscriptSettings,
    #[error("the stored scene analyses: {0}")]
    Readings(#[from] rusqlite::Error),
    #[error("project JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Patch(#[from] PatchError),
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Decision(#[from] DecisionError),
    #[error(transparent)]
    Canon(#[from] canon::CanonError),
    #[error(transparent)]
    Knowledge(#[from] knowledge::StoreError),
    #[error(transparent)]
    ChangeImpact(#[from] change_impact::ChangeError),
    #[error(transparent)]
    Repair(#[from] change_impact::repairs::RepairError),
    #[error(transparent)]
    Issue(#[from] IssueError),
    #[error(transparent)]
    Glossary(#[from] GlossaryError),
    #[error(transparent)]
    TranslationDraft(#[from] TranslationDraftError),
}

#[derive(Clone)]
pub struct Project {
    root: PathBuf,
    config: ProjectConfig,
    /// Limits this view to one book of a saga.
    book: Option<Uuid>,
    /// Reads the books an import has just put in place, before it is final.
    importing: bool,
    canon: canon::CanonMemory,
    memory: memory::Memory,
    packs: history::Packs,
    notes: notebook::NoteMemory,
}

impl Project {
    pub fn init(root: &Path, source_locale: Locale, scene_separator: String) -> Result<Self> {
        Self::create(root, source_locale, scene_separator, Vec::new())
    }

    fn create(
        root: &Path,
        source_locale: Locale,
        scene_separator: String,
        books: Vec<Book>,
    ) -> Result<Self> {
        if !markdown::valid_separator(&scene_separator) {
            return Err(Error::InvalidSeparator);
        }
        at(root, fs::create_dir_all(root))?;
        let root = at(root, root.canonicalize())?;
        storage::mkdir(&storage::project_path(&root, Path::new(".narrative"))?)?;
        let project = Self {
            root,
            config: ProjectConfig {
                schema_version: SCHEMA_VERSION,
                project_id: Uuid::new_v4(),
                title: None,
                source_locale,
                scene_separator,
                story_order: Vec::new(),
                books,
            },
            book: None,
            importing: false,
            canon: canon::CanonMemory::default(),
            memory: memory::Memory::default(),
            packs: history::Packs::default(),
            notes: notebook::NoteMemory::default(),
        };
        let _lock = project.lock()?;
        let config_path = project.path(CONFIG)?;
        if storage::metadata(&config_path)?.is_some() {
            return Err(Error::AlreadyInitialized(project.root));
        }
        for directory in ["manuscript", "translations", SNAPSHOTS] {
            storage::mkdir(&project.path(directory)?)?;
        }
        let manifest_path = project.path(MANIFEST)?;
        if storage::metadata(&manifest_path)?.is_none() {
            if project.is_saga() {
                for book in project.books() {
                    project.prepare_book(book)?;
                }
                return project.record_config(&config_path);
            }
            let manifest = Manifest {
                schema_version: MANIFEST_VERSION,
                chapters: Vec::new(),
                archived_chapters: Vec::new(),
            };
            storage::write(&manifest_path, &project.history_bytes(&manifest)?, false)?;
        } else {
            let manifest = project.manifest()?;
            if project.is_saga()
                || !manifest.chapters.is_empty()
                || !manifest.archived_chapters.is_empty()
            {
                return Err(Error::AlreadyInitialized(project.root));
            }
        }
        project.record_config(&config_path)
    }

    fn record_config(self, path: &Path) -> Result<Self> {
        self.update_gitignore()?;
        let config = toml::to_string_pretty(&self.config)?;
        storage::write(path, config.as_bytes(), false)?;
        Ok(self)
    }

    pub fn open(root: &Path) -> Result<Self> {
        let mut project = Self::read_config(root)?;
        if project.has_pending_import()? {
            let _lock = project.lock_with_pending_repair()?;
            project.take_back_import()?;
            project = Self::read_config(root)?;
        }
        if project.is_divided_in_part()? {
            let _lock = project.lock_with_pending_repair()?;
            project.finish_division()?;
        }
        if project.gitignore_update()?.is_some() {
            let _lock = project.lock_with_pending_repair()?;
            project.update_gitignore()?;
        }
        Ok(project)
    }

    fn read_config(root: &Path) -> Result<Self> {
        let root = at(root, root.canonicalize())?;
        let path = storage::project_path(&root, Path::new(CONFIG))?;
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        let config: ProjectConfig = toml::from_str(utf8(&path, &bytes)?)?;
        check_version("project", config.schema_version)?;
        if !markdown::valid_separator(&config.scene_separator) {
            return Err(Error::InvalidSeparator);
        }
        let project = Self {
            root,
            config,
            book: None,
            importing: false,
            canon: canon::CanonMemory::default(),
            memory: memory::Memory::default(),
            packs: history::Packs::default(),
            notes: notebook::NoteMemory::default(),
        };
        project.check_books()?;
        Ok(project)
    }

    fn gitignore_update(&self) -> Result<Option<(PathBuf, Vec<u8>, bool)>> {
        let path = self.path(".narrative/.gitignore")?;
        let exists = storage::metadata(&path)?.is_some();
        let mut bytes = if exists {
            storage::read(&path, MAX_METADATA_BYTES)?
        } else {
            b"/index.sqlite\n/index.sqlite-*\n".to_vec()
        };
        let original_len = bytes.len();
        let newline: &[u8] = if bytes.windows(2).any(|pair| pair == b"\r\n") {
            b"\r\n"
        } else {
            b"\n"
        };
        for rule in [
            "/write.lock",
            "/usage/",
            "/specialist-runs/",
            "/notebook/",
            "/notebook-settings.json",
            "/notebook-shelves.json",
            "/notebook-history/",
            "/notebook-trash/",
            "/notebook-drafts/",
            "/library/",
            "/bible-view.json",
            "/analysis/readings.sqlite-*",
        ] {
            if bytes[..original_len]
                .split(|byte| *byte == b'\n')
                .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == rule.as_bytes())
            {
                continue;
            }
            if !bytes.is_empty() && !bytes.ends_with(b"\n") {
                bytes.extend_from_slice(newline);
            }
            bytes.extend_from_slice(rule.as_bytes());
            bytes.extend_from_slice(newline);
        }
        Ok((bytes.len() != original_len).then_some((path, bytes, exists)))
    }

    fn update_gitignore(&self) -> Result<()> {
        if let Some((path, bytes, exists)) = self.gitignore_update()? {
            storage::write(&path, &bytes, exists)?;
        }
        Ok(())
    }

    pub fn config(&self) -> &ProjectConfig {
        &self.config
    }

    pub fn manuscript_settings(&self) -> ManuscriptSettings {
        ManuscriptSettings {
            name: self.config.title.clone().unwrap_or_else(|| {
                self.root
                    .file_name()
                    .unwrap_or(self.root.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            }),
            source_locale: self.config.source_locale.clone(),
        }
    }

    pub fn update_manuscript_settings(
        &self,
        expected: &ManuscriptSettings,
        settings: ManuscriptSettings,
    ) -> Result<()> {
        let _lock = self.lock()?;
        let path = self.path(CONFIG)?;
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        let mut table: toml::Table = toml::from_str(utf8(&path, &bytes)?)?;
        let current = Self {
            root: self.root.clone(),
            config: table.clone().try_into()?,
            book: None,
            importing: false,
            canon: canon::CanonMemory::default(),
            memory: memory::Memory::default(),
            packs: history::Packs::default(),
            notes: notebook::NoteMemory::default(),
        };
        check_version("project", current.config.schema_version)?;
        if !markdown::valid_separator(&current.config.scene_separator) {
            return Err(Error::InvalidSeparator);
        }
        if current.config.project_id != self.config.project_id
            || &current.manuscript_settings() != expected
        {
            return Err(Error::StaleManuscriptSettings);
        }
        let title = settings.name.trim();
        if settings.name != expected.name {
            if title.is_empty() || title.chars().any(char::is_control) {
                return Err(Error::InvalidManuscriptTitle);
            }
            table.insert("title".into(), title.into());
        } else if settings.source_locale == expected.source_locale {
            return Ok(());
        }
        table.insert(
            "source_locale".into(),
            settings.source_locale.as_str().into(),
        );
        let encoded = toml::to_string_pretty(&table)?;
        check_metadata_size(&path, encoded.as_bytes())?;
        storage::write(&path, encoded.as_bytes(), true)?;
        storage::sync_parent(&path)
    }

    pub fn reopen(&self) -> Result<Self> {
        // Internal callers can already hold the project write lock.
        let mut project = Self::read_config(&self.root)?;
        if project.config.project_id == self.config.project_id {
            project.canon = self.canon.clone();
            project.memory = self.memory.clone();
            project.packs = self.packs.clone();
            project.notes = self.notes.clone();
        }
        match self.book {
            Some(book) => project.book(book),
            None => Ok(project),
        }
    }

    pub fn search_database_path(&self) -> Result<PathBuf> {
        for suffix in ["-journal", "-wal", "-shm"] {
            self.checked_file_path(&format!("{SEARCH_DATABASE}{suffix}"))?;
        }
        self.checked_file_path(SEARCH_DATABASE)
    }

    pub fn manifest(&self) -> Result<Manifest> {
        self.require_no_repair_transaction()?;
        self.read_manifest()
    }

    pub fn index_changed(&self) -> Result<usize> {
        let _lock = self.lock_with_pending_repair()?;
        let recovered_repairs = self
            .reopen()?
            .recover_repair_locked()?
            .map_or(0, |result| result.transaction.chapters.len());
        let mut recovered_chapter = self.recover_write_locked()?.map(|write| write.document_id);
        let mut manifest = self.manifest()?;
        let mut updated = 0;
        for chapter in &mut manifest.chapters {
            let path = self.manuscript_path(&chapter.file_name)?;
            let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
            let previous = chapter
                .latest()
                .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))?;
            if previous.sha256 == ContentHash::of(&bytes)
                && previous.scene_separator == self.config.scene_separator
            {
                continue;
            }
            let revision = self.record_revision(&path, &bytes, Some(previous))?;
            chapter.revisions.push(revision);
            updated += 1;
            if recovered_chapter == Some(chapter.document_id) {
                recovered_chapter = None;
            }
        }
        if updated != 0 {
            self.write_manifest(&manifest)?;
        }
        Ok(updated + usize::from(recovered_chapter.is_some()) + recovered_repairs)
    }

    pub fn load_snapshot(&self, revision: &Revision) -> Result<String> {
        let path = self.snapshot_path(&revision.sha256)?;
        let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
        if ContentHash::of(&bytes) != revision.sha256 {
            return Err(Error::CorruptSnapshot(revision.sha256.clone()));
        }
        let source = utf8(&path, &bytes)?;
        validate_ranges(revision, source)?;
        Ok(source.to_owned())
    }

    pub fn require_current(&self, chapter: &Chapter, revision: &Revision) -> Result<()> {
        let path = self.manuscript_path(&chapter.file_name)?;
        let current = storage::read(&path, MAX_SOURCE_BYTES)?;
        if ContentHash::of(&current) != revision.sha256
            || revision.scene_separator != self.config.scene_separator
        {
            return Err(Error::UnindexedChapter(chapter.file_name.clone()));
        }
        Ok(())
    }

    /// Unknown or unsafe paths remain visible to callers so their real errors can be reported.
    pub fn chapter_file_missing(&self, file_name: &str) -> bool {
        self.manuscript_path(file_name)
            .is_ok_and(|path| matches!(storage::metadata(&path), Ok(None)))
    }

    /// Read only bounded bitmap assets addressed relative to the manuscript folder, or to
    /// the folder of the current book.
    pub fn preview_bitmap(&self, link: &str, max_bytes: u64) -> Result<Vec<u8>> {
        use std::path::Component;

        let link_path = Path::new(link);
        if link.contains([':', '\\', '\0', '?', '#']) {
            return Err(Error::UnsafePath(link_path.to_owned()));
        }
        let mut relative = PathBuf::from("manuscript");
        if let Some(book) = self.current_book() {
            relative.push(&book.folder);
        }
        for component in link_path.components() {
            match component {
                Component::Normal(name) if !name.to_string_lossy().starts_with('.') => {
                    relative.push(name)
                }
                Component::CurDir => {}
                Component::ParentDir if relative.pop() => {}
                _ => return Err(Error::UnsafePath(link_path.to_owned())),
            }
        }
        if !matches!(
            relative
                .extension()
                .and_then(|ext| ext.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("png" | "jpg" | "jpeg" | "gif" | "webp")
        ) {
            return Err(Error::UnsafePath(link_path.to_owned()));
        }
        storage::read(
            &storage::project_path(&self.root, &relative)?,
            max_bytes.min(4 * 1024 * 1024),
        )
    }

    pub fn chapter(&self, ordinal: usize) -> Result<FrozenChapter> {
        let chapter = self
            .manifest()?
            .chapters
            .into_iter()
            .nth(
                ordinal
                    .checked_sub(1)
                    .ok_or(Error::UnknownChapter(ordinal))?,
            )
            .ok_or(Error::UnknownChapter(ordinal))?;
        self.freeze_chapter(chapter)
    }

    /// The chapters whose file exists, in order, all from one reading of the manifest.
    pub fn present_chapters(&self) -> Result<Vec<FrozenChapter>> {
        self.manifest()?
            .chapters
            .into_iter()
            .filter(|chapter| !self.chapter_file_missing(&chapter.file_name))
            .map(|chapter| self.freeze_chapter(chapter))
            .collect()
    }

    /// Those of some chapters that still are as they were recorded, all from one reading of the
    /// manifest.
    pub fn readable_chapters(&self, ids: &HashSet<Uuid>) -> Result<Vec<FrozenChapter>> {
        let chapters = self.manifest()?.chapters.into_iter();
        Ok(chapters
            .filter(|chapter| ids.contains(&chapter.document_id))
            .filter_map(|chapter| self.freeze_chapter(chapter).ok())
            .collect())
    }

    pub fn chapter_by_id(&self, document_id: Uuid) -> Result<FrozenChapter> {
        self.chapter_in(&self.manifest()?, document_id)
    }

    /// The same for a caller who already read the manifest, which takes long in a long book.
    pub fn chapter_in(&self, manifest: &Manifest, document_id: Uuid) -> Result<FrozenChapter> {
        let mut chapters = manifest.chapters.iter();
        let chapter = chapters
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(Error::UnknownDocument(document_id))?;
        self.freeze_chapter(chapter.clone())
    }

    fn freeze_chapter(&self, chapter: Chapter) -> Result<FrozenChapter> {
        let revision = chapter
            .latest()
            .ok_or_else(|| Error::MissingRevision(chapter.file_name.clone()))?;
        self.require_current(&chapter, revision)?;
        if !revision.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(revision.id));
        }
        let source = self.load_snapshot(revision)?;
        Ok(FrozenChapter { chapter, source })
    }

    pub fn editorial_rules(&self, kind: EditorialRules) -> Result<Option<String>> {
        let path = self.path(kind.file_name())?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, MAX_SOURCE_BYTES)?;
        Ok(Some(utf8(&path, &bytes)?.to_owned()))
    }

    pub fn read_character_state(&self, path: &Path) -> Result<String> {
        self.read_local_text(path)
    }

    pub fn read_local_text(&self, path: &Path) -> Result<String> {
        let bytes = storage::read(path, MAX_SOURCE_BYTES)?;
        Ok(utf8(path, &bytes)?.to_owned())
    }

    pub fn record_provider_attempt(
        &self,
        run_id: Uuid,
        attempt: u8,
        record: &impl Serialize,
        finished: bool,
    ) -> Result<()> {
        storage::mkdir(&self.path(".narrative/usage")?)?;
        let path = self.path(&format!(".narrative/usage/{run_id}-{attempt}.json"))?;
        write_json(&path, record, finished)?;
        storage::sync_parent(&path)
    }

    /// Keeps a model's summary of one chapter text, replacing an earlier
    /// summary of the same text.
    pub fn record_summary(&self, summary: &SummaryRecord) -> Result<()> {
        storage::mkdir(&self.path(".narrative/summaries")?)?;
        let path = self.path(&format!(
            ".narrative/summaries/{}.json",
            summary.chapter_sha256.as_str()
        ))?;
        write_json(&path, summary, true)?;
        storage::sync_parent(&path)
    }

    /// The summary kept for a chapter text, if any. It is derived and
    /// disposable: a changed chapter has a new text and no summary yet.
    pub fn summary(&self, chapter_sha256: &ContentHash) -> Result<Option<SummaryRecord>> {
        let path = self.checked_file_path(&format!(
            ".narrative/summaries/{}.json",
            chapter_sha256.as_str()
        ))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        let summary: SummaryRecord = serde_json::from_slice(&bytes)?;
        Ok((summary.chapter_sha256 == *chapter_sha256).then_some(summary))
    }

    pub fn provider_attempt(&self, run_id: Uuid, attempt: u8) -> Result<Option<serde_json::Value>> {
        let path = self.checked_file_path(&format!(".narrative/usage/{run_id}-{attempt}.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let bytes = storage::read(&path, MAX_METADATA_BYTES)?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    fn lock(&self) -> Result<File> {
        let file = self.lock_with_pending_repair()?;
        self.require_no_repair_transaction()?;
        Ok(file)
    }

    fn lock_with_pending_repair(&self) -> Result<File> {
        let path = self.path(".narrative/write.lock")?;
        if storage::metadata(&path)?.is_some_and(|metadata| !metadata.is_file()) {
            return Err(Error::UnsafePath(path));
        }
        let file = at(
            &path,
            OpenOptions::new()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(&path),
        )?;
        at(&path, file.lock())?;
        Ok(file)
    }

    fn record_revision(
        &self,
        path: &Path,
        bytes: &[u8],
        previous: Option<&Revision>,
    ) -> Result<Revision> {
        let source = utf8(path, bytes)?;
        let manual_starts = previous.and_then(|revision| revision.manual_scene_starts.clone());
        let previous_source = previous
            .map(|revision| self.load_snapshot(revision))
            .transpose()?;
        let (scenes, identity_diagnostics) = scene_layout::reconcile(
            source,
            &self.config.scene_separator,
            previous.zip(previous_source.as_deref()),
            manual_starts.as_deref(),
        )?;
        let revision = self.new_revision(
            source,
            previous.map(|revision| revision.id),
            scenes,
            identity_diagnostics,
            manual_starts,
        )?;
        self.store_snapshot(&revision, bytes)?;
        Ok(revision)
    }

    fn new_revision(
        &self,
        source: &str,
        parent_revision_id: Option<Uuid>,
        scenes: Vec<Scene>,
        identity_diagnostics: Vec<IdentityDiagnostic>,
        manual_scene_starts: Option<Vec<Uuid>>,
    ) -> Result<Revision> {
        let revision = Revision {
            id: Uuid::new_v4(),
            parent_revision_id,
            restored_from_revision_id: None,
            applied_patch_id: None,
            sha256: ContentHash::of(source.as_bytes()),
            recorded_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            scene_separator: self.config.scene_separator.clone(),
            manual_scene_starts,
            scenes: scenes.into(),
            identity_diagnostics,
        };
        validate_ranges(&revision, source)?;
        Ok(revision)
    }

    fn store_snapshot(&self, revision: &Revision, bytes: &[u8]) -> Result<()> {
        let blob = self.snapshot_path(&revision.sha256)?;
        if storage::metadata(&blob)?.is_none() {
            storage::write(&blob, bytes, false)?;
        } else if storage::read(&blob, MAX_SOURCE_BYTES)? != bytes {
            return Err(Error::CorruptSnapshot(revision.sha256.clone()));
        }
        Ok(())
    }

    fn path(&self, relative: &str) -> Result<PathBuf> {
        storage::project_path(&self.root, Path::new(relative))
    }

    fn checked_file_path(&self, relative: &str) -> Result<PathBuf> {
        let path = self.path(relative)?;
        if storage::metadata(&path)?.is_some_and(|metadata| !metadata.is_file()) {
            return Err(Error::UnsafePath(path));
        }
        Ok(path)
    }

    /// The folder that holds the whole project.
    pub fn folder(&self) -> &Path {
        &self.root
    }

    pub fn manuscript_directory(&self) -> Result<PathBuf> {
        self.path("manuscript")
    }

    fn manuscript_path(&self, file_name: &str) -> Result<PathBuf> {
        self.path(&self.chapter_file(file_name)?)
    }

    fn snapshot_path(&self, hash: &ContentHash) -> Result<PathBuf> {
        self.path(&format!("{SNAPSHOTS}/{hash}.md"))
    }
}

pub struct FrozenChapter {
    chapter: Chapter,
    source: String,
}

impl FrozenChapter {
    pub fn chapter(&self) -> &Chapter {
        &self.chapter
    }

    pub fn revision(&self) -> &Revision {
        self.chapter
            .latest()
            .expect("frozen chapters have a revision")
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The chapter as a reader who stops at the end of its scene `count` has it. The rest is not
    /// in the text nor among the scenes. For reading only: its revision still names the whole text.
    pub fn until_scene(mut self, count: usize) -> Self {
        let revision = self.revision();
        if count >= revision.scenes.len() {
            return self;
        }
        let mut revision = revision.clone();
        let scenes = revision.scenes[..count].to_vec();
        let end = scenes.last().map_or(0, |scene| scene.byte_range.end);
        let hidden: Vec<_> = revision.scenes[count..]
            .iter()
            .map(|scene| scene.id)
            .collect();
        revision.scenes = scenes.into();
        revision.identity_diagnostics.clear();
        self.source.truncate(end);
        self.chapter
            .scene_titles
            .retain(|id, _| !hidden.contains(id));
        self.chapter.revisions = vec![revision].into();
        self
    }
}

#[derive(Clone, Copy, Debug)]
pub enum EditorialRules {
    Book,
    Style,
}

impl EditorialRules {
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Book => "BOOK.md",
            Self::Style => "STYLE.md",
        }
    }
}

fn portable_file_name(path: &Path) -> Result<&str> {
    path.as_os_str()
        .to_str()
        .filter(|name| {
            path.file_name() == Some(path.as_os_str())
                && name.len() > 3
                && name.to_ascii_lowercase().ends_with(".md")
                && !name
                    .chars()
                    .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
                && !windows_device_name(name)
        })
        .ok_or_else(|| Error::InvalidFileName(path.to_owned()))
}

fn windows_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| {
                matches!(
                    suffix,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
}

fn utf8<'a>(path: &Path, bytes: &'a [u8]) -> Result<&'a str> {
    std::str::from_utf8(bytes).map_err(|source| Error::Utf8 {
        path: path.to_owned(),
        source,
    })
}

fn validate_ranges(revision: &Revision, source: &str) -> Result<()> {
    if revision.scenes.is_empty() {
        return Err(Error::InvalidRanges(revision.id));
    }
    let mut scene_end = 0;
    let mut scene_ids = HashSet::new();
    let mut block_ids = HashSet::new();
    for scene in &revision.scenes {
        let valid_scene = scene_ids.insert(scene.id)
            && scene.byte_range.start >= scene_end
            && scene
                .byte_range
                .slice(source)
                .is_some_and(|text| ContentHash::of(text.as_bytes()) == scene.sha256);
        if !valid_scene {
            return Err(Error::InvalidRanges(revision.id));
        }
        scene_end = scene.byte_range.end;
        let mut block_end = scene.byte_range.start;
        for block in &scene.blocks {
            let valid_block = block_ids.insert(block.id)
                && block.byte_range.start >= block_end
                && block.byte_range.end <= scene_end
                && block
                    .byte_range
                    .slice(source)
                    .is_some_and(|text| ContentHash::of(text.as_bytes()) == block.sha256);
            if !valid_block {
                return Err(Error::InvalidRanges(revision.id));
            }
            block_end = block.byte_range.end;
        }
    }
    Ok(())
}

fn check_version(format: &'static str, found: u32) -> Result<()> {
    if found != SCHEMA_VERSION {
        return Err(Error::UnsupportedVersion { format, found });
    }
    Ok(())
}

fn json_bytes(value: &impl Serialize) -> Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// A model's summary of one chapter text: derived, disposable, and valid
/// only for the exact text it summarizes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryRecord {
    pub schema_version: u32,
    /// The chapter text summarized: its revision's hash.
    pub chapter_sha256: ContentHash,
    /// The version of the instructions that asked for it.
    pub prompt_version: u32,
    pub model: String,
    pub run_id: Uuid,
    pub text: String,
}

fn write_json(path: &Path, value: &impl Serialize, replace: bool) -> Result<()> {
    let bytes = json_bytes(value)?;
    check_metadata_size(path, &bytes)?;
    storage::write(path, &bytes, replace)
}

fn check_metadata_size(path: &Path, bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > MAX_METADATA_BYTES {
        return Err(Error::TooLarge {
            path: path.to_owned(),
            max_bytes: MAX_METADATA_BYTES,
        });
    }
    Ok(())
}
