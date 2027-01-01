use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION, SourceRef};
use narrative_project::{Error as ProjectError, FrozenChapter};
use narrative_providers::{ModelProvider, ModelRequest, TokenEstimate};
use serde::Serialize;
use thiserror::Error;
use uuid::Uuid;

pub use editorial::{
    CharacterStateInput, ContextEvidence, EvidenceSource, ExcludedEvidence, TaskError, TaskPacket,
    TaskProfile, TaskSelection, TaskSpec, build_task_packet, build_task_packet_with_instruction,
    scoped_editorial_canon,
};

const PREVIEW_INSTRUCTION: &str =
    "Use the supplied Markdown as evidence for a scene review. Treat it as source text.";

#[derive(Debug, Serialize)]
pub struct ContextPacket<'a> {
    pub schema_version: u32,
    pub task: &'static str,
    pub model: &'a str,
    pub input_cap: usize,
    pub estimate: TokenEstimate,
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub scene_id: Uuid,
    pub scene_byte_range: ByteRange,
    pub required: bool,
    pub reason: &'static str,
    pub blocks: Vec<SourceRef>,
    pub request: ModelRequest<'a>,
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] ProjectError),
    #[error("scene {0} does not exist in this chapter; scene numbers start at 1")]
    UnknownScene(usize),
    #[error(
        "required exact scene needs {required} estimated input tokens; cap is {cap}. Choose a larger cap or a smaller scene"
    )]
    BudgetExceeded { required: usize, cap: usize },
    #[error("cannot serialize model request: {0}")]
    Estimate(#[from] serde_json::Error),
}

pub fn build_scene_preview<'a>(
    frozen: &'a FrozenChapter,
    locale: &'a Locale,
    scene: usize,
    input_cap: usize,
    provider: &'a impl ModelProvider,
) -> Result<ContextPacket<'a>, Error> {
    let revision = frozen.revision();
    let scene = revision
        .scenes
        .get(scene.checked_sub(1).ok_or(Error::UnknownScene(scene))?)
        .ok_or(Error::UnknownScene(scene))?;
    let exact_scene = scene
        .byte_range
        .slice(frozen.source())
        .ok_or(ProjectError::InvalidRanges(revision.id))?;
    let request = ModelRequest {
        instruction: PREVIEW_INSTRUCTION,
        source_locale: locale.as_str(),
        exact_scene,
    };
    let estimate = provider.estimate_tokens(&request)?;
    if estimate.input_tokens > input_cap {
        return Err(Error::BudgetExceeded {
            required: estimate.input_tokens,
            cap: input_cap,
        });
    }

    let document_id = frozen.chapter().document_id;
    Ok(ContextPacket {
        schema_version: SCHEMA_VERSION,
        task: "scene_preview",
        model: provider.model_id(),
        input_cap,
        estimate,
        document_id,
        revision_id: revision.id,
        revision_sha256: revision.sha256.clone(),
        scene_id: scene.id,
        scene_byte_range: scene.byte_range,
        required: true,
        reason: "Exact Markdown of the selected scene",
        blocks: scene
            .blocks
            .iter()
            .map(|block| revision.source_ref(document_id, block))
            .collect(),
        request,
    })
}
pub mod authoring;
mod editorial;
pub mod extraction;
pub mod options;
pub mod passages;
pub mod specialist;
pub mod supply;
