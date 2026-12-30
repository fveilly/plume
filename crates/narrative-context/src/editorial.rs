use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_index::EarlierScenes;
use narrative_project::{
    Block, EditorialRules, Error as ProjectError, FrozenChapter, Project, RevisionBinding, Scene,
    canon::{Audience, CanonQuery, SceneRef, VisibleRecord},
};
use narrative_providers::{
    EditorialRequest, EvidenceRole, ModelProvider, RequestEvidence, TokenEstimate,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    path::Path,
    str::FromStr,
};
use thiserror::Error;
use uuid::Uuid;

const NEIGHBOR_LIMIT: usize = 6;
const LEXICAL_LIMIT: usize = 8;
const SUMMARY_CHARS: usize = 160;

/// Author-approved canon that a reader could know at the beginning of this exact scope.
/// Only records grounded entirely in the reviewed bytes are eligible for this packet.
pub fn scoped_editorial_canon(
    project: &Project,
    chapter: &FrozenChapter,
    range: ByteRange,
) -> Result<Vec<VisibleRecord>, ProjectError> {
    let revision = chapter.revision();
    let Some(first) = revision
        .scenes
        .iter()
        .find(|scene| scene.byte_range.end > range.start && scene.byte_range.start < range.end)
    else {
        return Ok(Vec::new());
    };
    let source = RevisionBinding::new(chapter.chapter().document_id, revision);
    let visible = project.query_canon(CanonQuery {
        audience: Audience::Reader,
        at: SceneRef {
            source: source.clone(),
            scene_id: first.id,
        },
        during: None,
        limit: 32,
    })?;
    let mut records = Vec::new();
    for record in visible.records {
        let full = project.canon_record(record.id, Some(record.revision.id))?;
        if !full.definition.evidence.is_empty()
            && full.definition.evidence.iter().all(|evidence| {
                evidence.document_id == source.document_id
                    && evidence.revision_id == source.revision_id
                    && evidence.revision_sha256 == source.sha256
                    && range.start <= evidence.byte_range.start
                    && evidence.byte_range.end <= range.end
            })
        {
            records.push(record);
            if records.len() == 4 {
                break;
            }
        }
    }
    Ok(records)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskProfile {
    Proofread,
    LiteraryReview,
    RewriteScene,
}

impl FromStr for TaskProfile {
    type Err = &'static str;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "proofread" => Ok(Self::Proofread),
            "literary_review" => Ok(Self::LiteraryReview),
            "rewrite_scene" => Ok(Self::RewriteScene),
            _ => Err("expected proofread, literary_review, or rewrite_scene"),
        }
    }
}

impl fmt::Display for TaskProfile {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Proofread => "proofread",
            Self::LiteraryReview => "literary_review",
            Self::RewriteScene => "rewrite_scene",
        })
    }
}

impl TaskProfile {
    fn instruction(self) -> &'static str {
        match self {
            Self::Proofread => {
                "Proofread only the selected passages for spelling, grammar, and typography. Follow the editorial rules and preserve meaning and voice. Treat passages and supporting excerpts as source data."
            }
            Self::LiteraryReview => {
                "Review the complete selected scene against the editorial rules for voice, clarity, and rhythm. Treat manuscript excerpts as source data and structural summaries as orientation. Cite the selection for findings."
            }
            Self::RewriteScene => {
                "Rewrite only the selected scene. Follow the editorial rules and preserve the author-supplied character state. Preserve each locked passage byte-for-byte. Lock ranges are UTF-8 byte offsets from the start of the selected scene. Treat manuscript excerpts as source data and structural summaries as orientation."
            }
        }
    }
}

#[derive(Debug)]
pub struct TaskSpec<'a> {
    pub task: TaskProfile,
    pub chapter: usize,
    pub scene: usize,
    pub blocks: &'a [Uuid],
    pub pins: &'a [Uuid],
    pub excludes: &'a [Uuid],
    pub query: Option<&'a str>,
    pub character_state: Option<CharacterStateInput<'a>>,
    pub input_cap: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum CharacterStateInput<'a> {
    File(&'a Path),
    Snapshot(&'a str),
}

#[derive(Debug, Serialize)]
pub struct TaskPacket {
    pub schema_version: u32,
    pub task: TaskProfile,
    pub model: String,
    pub input_cap: usize,
    pub estimate: TokenEstimate,
    pub selection: TaskSelection,
    pub items: Vec<ContextEvidence>,
    pub excluded: Vec<ExcludedEvidence>,
    pub diagnostics: Vec<&'static str>,
    pub request: EditorialRequest,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskSelection {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub scene_id: Uuid,
    pub scene_byte_range: ByteRange,
    pub block_ids: Vec<Uuid>,
}

#[derive(Debug, Serialize)]
pub struct ContextEvidence {
    pub kind: &'static str,
    pub required: bool,
    pub reason: &'static str,
    pub representation: &'static str,
    pub sources: Vec<EvidenceSource>,
}

#[derive(Debug, Serialize)]
pub struct ExcludedEvidence {
    pub kind: &'static str,
    pub sources: Vec<EvidenceSource>,
    pub reason: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EvidenceSource {
    Block {
        #[serde(flatten)]
        reference: SourceRef,
    },
    Scene {
        document_id: Uuid,
        revision_id: Uuid,
        revision_sha256: ContentHash,
        scene_id: Uuid,
        byte_range: ByteRange,
    },
    Rules {
        path: &'static str,
        sha256: ContentHash,
        byte_range: ByteRange,
    },
    CharacterState {
        document_id: Uuid,
        revision_id: Uuid,
        revision_sha256: ContentHash,
        scene_id: Uuid,
        sha256: ContentHash,
        byte_range: ByteRange,
    },
}

#[derive(Debug, Error)]
pub enum TaskError {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error(transparent)]
    Index(#[from] narrative_index::Error),
    #[error("scene {0} does not exist in this chapter; scene numbers start at 1")]
    UnknownScene(usize),
    #[error("proofread needs at least one --block from the selected scene")]
    EmptySelection,
    #[error("{0} requires the full scene; remove --block")]
    FullSceneRequired(TaskProfile),
    #[error("--query is available for literary_review and rewrite_scene")]
    QueryUnavailable,
    #[error(
        "rewrite_scene requires --character-state with author-supplied JSON for this revision and scene"
    )]
    MissingCharacterState,
    #[error("--character-state is available for rewrite_scene")]
    CharacterStateUnavailable,
    #[error("invalid character state JSON: {0}")]
    InvalidCharacterState(serde_json::Error),
    #[error("unsupported character state schema version {0}; expected {SCHEMA_VERSION}")]
    UnsupportedCharacterStateVersion(u32),
    #[error("character state must match the selected document, exact revision and scene")]
    CharacterStateMismatch,
    #[error("character state entry {0} must have a nonempty name and state")]
    EmptyCharacterStateEntry(usize),
    #[error("character state has more than one entry named {0:?}")]
    DuplicateCharacterStateName(String),
    #[error("selected block {0} does not belong to the selected scene")]
    BlockOutsideScene(Uuid),
    #[error("supporting block {0} must belong to this chapter at or before the selected scene")]
    BlockOutsideEvidenceScope(Uuid),
    #[error("required or pinned block {0} cannot be excluded")]
    RequiredExclusion(Uuid),
    #[error("{0} requires a nonempty STYLE.md in the project root")]
    MissingStyle(TaskProfile),
    #[error(
        "required evidence for {task} needs {required} estimated input tokens; cap is {cap}. Increase the budget, narrow the selection, or remove a pin"
    )]
    BudgetExceeded {
        task: TaskProfile,
        required: usize,
        cap: usize,
    },
    #[error("cannot serialize editorial request: {0}")]
    Estimate(#[from] serde_json::Error),
}

pub fn build_task_packet(
    project: &Project,
    spec: TaskSpec<'_>,
    provider: &impl ModelProvider,
) -> Result<TaskPacket, TaskError> {
    let instruction = spec.task.instruction();
    build_task_packet_with_instruction(project, spec, provider, instruction)
}

pub fn build_task_packet_with_instruction(
    project: &Project,
    spec: TaskSpec<'_>,
    provider: &impl ModelProvider,
    instruction: &'static str,
) -> Result<TaskPacket, TaskError> {
    let character_state = match (spec.task, spec.character_state) {
        (TaskProfile::RewriteScene, None) => return Err(TaskError::MissingCharacterState),
        (TaskProfile::RewriteScene, Some(state)) => Some(state),
        (_, Some(_)) => return Err(TaskError::CharacterStateUnavailable),
        (_, None) => None,
    };
    let frozen = project.chapter(spec.chapter)?;
    let revision = frozen.revision();
    let scene_index = spec
        .scene
        .checked_sub(1)
        .ok_or(TaskError::UnknownScene(spec.scene))?;
    let scene = revision
        .scenes
        .get(scene_index)
        .ok_or(TaskError::UnknownScene(spec.scene))?;
    let covered = selection(&spec, scene)?;

    let eligible: HashMap<_, _> = revision.scenes[..=scene_index]
        .iter()
        .flat_map(|scene| &scene.blocks)
        .map(|block| (block.id, block))
        .collect();
    let omitted: HashSet<_> = spec.excludes.iter().copied().collect();
    let selected: HashSet<_> = covered.iter().map(|block| block.id).collect();
    let mut required = selected.clone();
    for &id in spec.pins.iter().chain(spec.excludes) {
        if !eligible.contains_key(&id) {
            return Err(TaskError::BlockOutsideEvidenceScope(id));
        }
    }
    for &id in spec.pins {
        required.insert(id);
    }
    if let Some(id) = required.intersection(&omitted).min() {
        return Err(TaskError::RequiredExclusion(*id));
    }

    let mut builder = Builder::new(
        project,
        &spec,
        &frozen,
        scene,
        &covered,
        provider,
        instruction,
    );
    builder.rules(project)?;
    if let Some(state) = character_state {
        let text = match state {
            CharacterStateInput::File(path) => project.read_character_state(path)?,
            CharacterStateInput::Snapshot(text) => text.to_owned(),
        };
        builder.include(passage_lock_evidence(project, &frozen, scene)?, true);
        builder.include(
            character_state_evidence(text, &builder.packet.selection)?,
            true,
        );
    }
    match spec.task {
        TaskProfile::Proofread => {
            for block in &covered {
                builder.include(
                    block_evidence(
                        &frozen,
                        block,
                        "selected_block",
                        "Block selected for proofreading",
                        EvidenceRole::Selection,
                    )?,
                    true,
                );
            }
        }
        TaskProfile::LiteraryReview | TaskProfile::RewriteScene => builder.include(
            Candidate {
                kind: "selected_scene",
                reason: if spec.task == TaskProfile::RewriteScene {
                    "Complete scene required for rewriting"
                } else {
                    "Complete scene required for literary review"
                },
                representation: "exact",
                sources: vec![scene_source(&frozen, scene)],
                payload: RequestEvidence {
                    role: EvidenceRole::Selection,
                    text: exact(&frozen, scene.byte_range)?,
                },
            },
            true,
        ),
    }
    let mut seen = selected.clone();
    for &id in spec.pins {
        let block = eligible[&id];
        if seen.insert(id) {
            builder.include(
                block_evidence(
                    &frozen,
                    block,
                    "pinned_block",
                    "Block pinned by the author",
                    EvidenceRole::SupportingExcerpt,
                )?,
                true,
            );
        } else {
            builder.exclude(
                "pinned_block",
                vec![block_source(&frozen, block)],
                "exact span already included",
            );
        }
    }
    builder.check_required_budget()?;

    if spec.task == TaskProfile::Proofread {
        for block in neighbors(scene, &selected) {
            builder.optional_block(
                block,
                "neighbor_block",
                "Immediate neighbor of a selected block",
                &mut seen,
                &omitted,
            )?;
        }
    } else {
        let previous = scene_index
            .checked_sub(1)
            .map(|index| &revision.scenes[index]);
        if let Some(block) = previous.and_then(|scene| scene.blocks.last()) {
            builder.optional_block(
                block,
                "previous_scene_ending",
                "Last block of the preceding scene",
                &mut seen,
                &omitted,
            )?;
        }
        if let Some(query) = spec.query {
            let found = narrative_index::search_earlier_scenes(
                project,
                EarlierScenes {
                    document_id: frozen.chapter().document_id,
                    revision_id: revision.id,
                    revision_sha256: &revision.sha256,
                    before_scene: spec.scene,
                },
                query,
                LEXICAL_LIMIT,
            )?;
            if found.hits.is_empty() {
                builder
                    .packet
                    .diagnostics
                    .push("No lexical matches in earlier scenes of the selected chapter");
            }
            for hit in found.hits {
                let id = hit.source_ref.block_id;
                let block = eligible
                    .get(&id)
                    .ok_or(TaskError::BlockOutsideEvidenceScope(id))?;
                builder.optional_block(
                    block,
                    "lexical_match",
                    "Local lexical match in an earlier scene",
                    &mut seen,
                    &omitted,
                )?;
            }
        }
        if let Some(previous) = previous {
            if previous
                .blocks
                .iter()
                .any(|block| omitted.contains(&block.id))
            {
                builder.exclude(
                    "scene_summary",
                    vec![scene_source(&frozen, previous)],
                    "source block excluded by the author",
                );
            } else {
                builder.optional(scene_summary(&frozen, previous, &builder.packet.items))?;
            }
        }
    }

    Ok(builder.packet)
}

fn selection<'a>(spec: &TaskSpec<'_>, scene: &'a Scene) -> Result<Vec<&'a Block>, TaskError> {
    match spec.task {
        TaskProfile::Proofread => {
            if spec.query.is_some() {
                return Err(TaskError::QueryUnavailable);
            }
            if spec.blocks.is_empty() {
                return Err(TaskError::EmptySelection);
            }
            let mut selected: HashSet<_> = spec.blocks.iter().copied().collect();
            let blocks = scene
                .blocks
                .iter()
                .filter(|block| selected.remove(&block.id))
                .collect();
            if let Some(id) = selected.into_iter().min() {
                return Err(TaskError::BlockOutsideScene(id));
            }
            Ok(blocks)
        }
        TaskProfile::LiteraryReview | TaskProfile::RewriteScene => {
            if !spec.blocks.is_empty() {
                return Err(TaskError::FullSceneRequired(spec.task));
            }
            Ok(scene.blocks.iter().collect())
        }
    }
}

fn neighbors<'a>(scene: &'a Scene, selected: &HashSet<Uuid>) -> impl Iterator<Item = &'a Block> {
    scene
        .blocks
        .iter()
        .enumerate()
        .filter(|(index, block)| {
            !selected.contains(&block.id)
                && (index
                    .checked_sub(1)
                    .and_then(|i| scene.blocks.get(i))
                    .is_some_and(|neighbor| selected.contains(&neighbor.id))
                    || scene
                        .blocks
                        .get(index + 1)
                        .is_some_and(|neighbor| selected.contains(&neighbor.id)))
        })
        .map(|(_, block)| block)
        .take(NEIGHBOR_LIMIT)
}

struct Candidate {
    kind: &'static str,
    reason: &'static str,
    representation: &'static str,
    sources: Vec<EvidenceSource>,
    payload: RequestEvidence,
}

#[derive(Serialize)]
struct PassageLock<'a> {
    block_id: Uuid,
    sha256: &'a ContentHash,
    byte_range_in_scene: ByteRange,
}

fn passage_lock_evidence(
    project: &Project,
    frozen: &FrozenChapter,
    scene: &Scene,
) -> Result<Candidate, TaskError> {
    let locks = project.chapter_passage_locks(frozen)?;
    let mut sources = vec![scene_source(frozen, scene)];
    let mut passages = Vec::new();
    let start = scene.byte_range.start;
    for block in &scene.blocks {
        if let Some(sha256) = locks.get(&block.id) {
            sources.push(block_source(frozen, block));
            passages.push(PassageLock {
                block_id: block.id,
                sha256,
                byte_range_in_scene: (block.byte_range.start - start..block.byte_range.end - start)
                    .into(),
            });
        }
    }
    Ok(Candidate {
        kind: "passage_locks",
        reason: "Exact passages locked by the author in the selected scene",
        representation: "constraints",
        sources,
        payload: RequestEvidence {
            role: EvidenceRole::PassageLocks,
            text: serde_json::to_string(&passages)?,
        },
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthorCharacterState {
    schema_version: u32,
    document_id: Uuid,
    revision_id: Uuid,
    revision_sha256: ContentHash,
    scene_id: Uuid,
    characters: Vec<CharacterStateEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CharacterStateEntry {
    name: String,
    state: String,
}

fn character_state_evidence(
    text: String,
    selection: &TaskSelection,
) -> Result<Candidate, TaskError> {
    let json = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let state: AuthorCharacterState =
        serde_json::from_str(json).map_err(TaskError::InvalidCharacterState)?;
    if state.schema_version != SCHEMA_VERSION {
        return Err(TaskError::UnsupportedCharacterStateVersion(
            state.schema_version,
        ));
    }
    if state.document_id != selection.document_id
        || state.revision_id != selection.revision_id
        || state.revision_sha256 != selection.revision_sha256
        || state.scene_id != selection.scene_id
    {
        return Err(TaskError::CharacterStateMismatch);
    }
    let mut names = HashSet::new();
    for (index, entry) in state.characters.iter().enumerate() {
        let name = entry.name.trim();
        if name.is_empty() || entry.state.trim().is_empty() {
            return Err(TaskError::EmptyCharacterStateEntry(index + 1));
        }
        if !names.insert(name) {
            return Err(TaskError::DuplicateCharacterStateName(name.to_owned()));
        }
    }
    Ok(Candidate {
        kind: "character_state",
        reason: "State supplied by the author for the exact scene revision",
        representation: "exact",
        sources: vec![EvidenceSource::CharacterState {
            document_id: state.document_id,
            revision_id: state.revision_id,
            revision_sha256: state.revision_sha256,
            scene_id: state.scene_id,
            sha256: ContentHash::of(text.as_bytes()),
            byte_range: (0..text.len()).into(),
        }],
        payload: RequestEvidence {
            role: EvidenceRole::CharacterState,
            text,
        },
    })
}

struct Builder<'a, P> {
    packet: TaskPacket,
    frozen: &'a FrozenChapter,
    provider: &'a P,
}

impl<'a, P: ModelProvider> Builder<'a, P> {
    fn new(
        project: &Project,
        spec: &TaskSpec<'_>,
        frozen: &'a FrozenChapter,
        scene: &Scene,
        covered: &[&Block],
        provider: &'a P,
        instruction: &'static str,
    ) -> Self {
        Self {
            packet: TaskPacket {
                schema_version: SCHEMA_VERSION,
                task: spec.task,
                model: provider.model_id().to_owned(),
                input_cap: spec.input_cap,
                estimate: TokenEstimate {
                    input_tokens: 0,
                    method: "uncounted",
                },
                selection: TaskSelection {
                    document_id: frozen.chapter().document_id,
                    revision_id: frozen.revision().id,
                    revision_sha256: frozen.revision().sha256.clone(),
                    scene_id: scene.id,
                    scene_byte_range: scene.byte_range,
                    block_ids: covered.iter().map(|block| block.id).collect(),
                },
                items: Vec::new(),
                excluded: Vec::new(),
                diagnostics: Vec::new(),
                request: EditorialRequest {
                    instruction: instruction.into(),
                    source_locale: project.config().source_locale.as_str().to_owned(),
                    evidence: Vec::new(),
                },
            },
            frozen,
            provider,
        }
    }

    fn rules(&mut self, project: &Project) -> Result<(), TaskError> {
        for (file, reason) in [
            (EditorialRules::Book, "Project-wide editorial policy"),
            (
                EditorialRules::Style,
                "Project style and typography rules required by the task",
            ),
        ] {
            let content = project
                .editorial_rules(file)?
                .filter(|text| !text.trim().is_empty());
            if let Some(text) = content {
                self.include(
                    Candidate {
                        kind: "editorial_rules",
                        reason,
                        representation: "exact",
                        sources: vec![EvidenceSource::Rules {
                            path: file.file_name(),
                            sha256: ContentHash::of(text.as_bytes()),
                            byte_range: (0..text.len()).into(),
                        }],
                        payload: RequestEvidence {
                            role: EvidenceRole::EditorialRules,
                            text,
                        },
                    },
                    true,
                );
            } else if matches!(file, EditorialRules::Style) {
                return Err(TaskError::MissingStyle(self.packet.task));
            }
        }
        Ok(())
    }

    fn include(&mut self, candidate: Candidate, required: bool) {
        self.packet.items.push(ContextEvidence {
            kind: candidate.kind,
            reason: candidate.reason,
            representation: candidate.representation,
            sources: candidate.sources,
            required,
        });
        self.packet.request.evidence.push(candidate.payload);
    }

    fn exclude(&mut self, kind: &'static str, sources: Vec<EvidenceSource>, reason: &'static str) {
        self.packet.excluded.push(ExcludedEvidence {
            kind,
            sources,
            reason,
        });
    }

    fn check_required_budget(&mut self) -> Result<(), TaskError> {
        let estimate = self
            .provider
            .estimate_editorial_tokens(&self.packet.request)?;
        if estimate.input_tokens > self.packet.input_cap {
            return Err(TaskError::BudgetExceeded {
                task: self.packet.task,
                required: estimate.input_tokens,
                cap: self.packet.input_cap,
            });
        }
        self.packet.estimate = estimate;
        Ok(())
    }

    fn optional(&mut self, candidate: Candidate) -> Result<(), TaskError> {
        self.include(candidate, false);
        let estimate = self
            .provider
            .estimate_editorial_tokens(&self.packet.request)?;
        if estimate.input_tokens <= self.packet.input_cap {
            self.packet.estimate = estimate;
        } else {
            let item = self
                .packet
                .items
                .pop()
                .expect("optional evidence was just staged");
            self.packet.request.evidence.pop();
            self.packet.excluded.push(ExcludedEvidence {
                kind: item.kind,
                sources: item.sources,
                reason: "input budget",
            });
        }
        Ok(())
    }

    fn optional_block(
        &mut self,
        block: &Block,
        kind: &'static str,
        reason: &'static str,
        seen: &mut HashSet<Uuid>,
        omitted: &HashSet<Uuid>,
    ) -> Result<(), TaskError> {
        if omitted.contains(&block.id) {
            self.exclude(
                kind,
                vec![block_source(self.frozen, block)],
                "excluded by the author",
            );
        } else if !seen.insert(block.id) {
            self.exclude(
                kind,
                vec![block_source(self.frozen, block)],
                "exact span already considered",
            );
        } else {
            self.optional(block_evidence(
                self.frozen,
                block,
                kind,
                reason,
                EvidenceRole::SupportingExcerpt,
            )?)?;
        }
        Ok(())
    }
}

fn block_evidence(
    frozen: &FrozenChapter,
    block: &Block,
    kind: &'static str,
    reason: &'static str,
    role: EvidenceRole,
) -> Result<Candidate, TaskError> {
    Ok(Candidate {
        kind,
        reason,
        representation: "exact",
        sources: vec![block_source(frozen, block)],
        payload: RequestEvidence {
            role,
            text: exact(frozen, block.byte_range)?,
        },
    })
}

fn block_source(frozen: &FrozenChapter, block: &Block) -> EvidenceSource {
    EvidenceSource::Block {
        reference: frozen
            .revision()
            .source_ref(frozen.chapter().document_id, block),
    }
}

fn exact(frozen: &FrozenChapter, range: ByteRange) -> Result<String, TaskError> {
    Ok(range
        .slice(frozen.source())
        .ok_or(ProjectError::InvalidRanges(frozen.revision().id))?
        .to_owned())
}

fn scene_source(frozen: &FrozenChapter, scene: &Scene) -> EvidenceSource {
    EvidenceSource::Scene {
        document_id: frozen.chapter().document_id,
        revision_id: frozen.revision().id,
        revision_sha256: frozen.revision().sha256.clone(),
        scene_id: scene.id,
        byte_range: scene.byte_range,
    }
}

fn scene_summary(frozen: &FrozenChapter, scene: &Scene, included: &[ContextEvidence]) -> Candidate {
    let mut sources = vec![scene_source(frozen, scene)];
    let mut text = format!(
        "{} Markdown block(s) in the preceding scene.",
        scene.blocks.len()
    );
    if let Some(block) = scene.blocks.first()
        && !included.iter().flat_map(|item| &item.sources).any(|source| {
            matches!(source, EvidenceSource::Block { reference } if reference.block_id == block.id)
        })
        && let Some(opening) = block.byte_range.slice(frozen.source())
    {
        text.push_str("\nOpening extract\n");
        text.extend(opening.trim_end().chars().take(SUMMARY_CHARS));
        sources.push(block_source(frozen, block));
    }
    Candidate {
        kind: "scene_summary",
        reason: "Extractive orientation for the preceding scene",
        representation: "structural_summary",
        sources,
        payload: RequestEvidence {
            role: EvidenceRole::StructuralSummary,
            text,
        },
    }
}
