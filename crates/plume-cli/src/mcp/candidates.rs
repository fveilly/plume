use super::evidence::{Access, Error, bounded, fits};
use narrative_core::{ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    ISSUE_DESCRIPTION_BYTES, ISSUE_TITLE_BYTES, IssueDraft, PatchEdit, PatchProposal,
};
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Patch {
    operations: Vec<PatchEdit>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Issue {
    title: String,
    description: String,
    #[serde(deserialize_with = "strict_source_ref")]
    source_ref: SourceRef,
    max_bytes: Option<usize>,
}

fn strict_source_ref<'de, D: Deserializer<'de>>(deserializer: D) -> Result<SourceRef, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.as_object().map(|object| object.len()) != Some(5)
        || value
            .get("byte_range")
            .and_then(Value::as_object)
            .map(|object| object.len())
            != Some(2)
    {
        return Err(D::Error::custom("unexpected source reference fields"));
    }
    SourceRef::deserialize(value).map_err(D::Error::custom)
}

pub(super) fn patch_schema(cap: &Value) -> Value {
    let operations: Vec<_> = ["replace_block", "insert_before", "insert_after", "delete_block", "replace_scene"]
        .into_iter().map(|op| {
            let target = if op == "replace_scene" { "scene_id" } else { "block_id" };
            let mut required = vec!["op", target, "expected_before_hash"];
            let mut properties = json!({"op": {"const": op}, (target): {"type": "string", "format": "uuid"},
                "expected_before_hash": hash_schema()});
            if op != "delete_block" {
                required.push("text");
                properties["text"] = json!({"type": "string"});
            }
            json!({"type": "object", "additionalProperties": false, "required": required, "properties": properties})
        }).collect();
    json!({"type": "object", "required": ["operations"], "additionalProperties": false,
        "properties": {"operations": {"type": "array", "minItems": 1, "items": {"oneOf": operations}}, "max_bytes": cap}})
}

pub(super) fn issue_schema(cap: &Value) -> Value {
    let uuid = json!({"type": "string", "format": "uuid"});
    json!({"type": "object", "required": ["title", "description", "source_ref"], "additionalProperties": false,
    "properties": {
        "title": {"type": "string", "minLength": 1, "maxLength": ISSUE_TITLE_BYTES},
        "description": {"type": "string", "minLength": 1, "maxLength": ISSUE_DESCRIPTION_BYTES},
        "source_ref": {"type": "object", "required": ["document_id", "revision_id", "revision_sha256", "block_id", "byte_range"],
            "additionalProperties": false, "properties": {"document_id": uuid, "revision_id": uuid, "block_id": uuid,
                "revision_sha256": hash_schema(), "byte_range": {"type": "object", "required": ["start", "end"],
                "additionalProperties": false, "properties": {"start": {"type": "integer", "minimum": 0}, "end": {"type": "integer", "minimum": 1}}}}},
        "max_bytes": cap,
    }})
}

fn hash_schema() -> Value {
    json!({"type": "string", "pattern": "^[0-9a-f]{64}$"})
}

pub(super) fn patch(access: &Access<'_>, args: Patch) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    if args.operations.is_empty()
        || args
            .operations
            .iter()
            .any(|op| matches!(op, PatchEdit::ReplaceDocument { .. }))
    {
        return Err(Error::Arguments);
    }
    let placeholder = ContentHash::of(b"");
    if !fits(&patch_receipt(&placeholder, &placeholder), cap)? {
        return Err(Error::Budget);
    }
    access.open_scene()?;
    let binding = access.binding();
    let review = access
        .open_project()?
        .propose_scene_patch_by_id(
            binding.document_id,
            binding.scene_id,
            PatchProposal {
                schema_version: SCHEMA_VERSION,
                base_revision_id: binding.revision_id,
                base_revision: binding.revision_sha256.clone(),
                operations: args.operations,
            },
        )
        .map_err(|_| Error::Candidate)?;
    bounded(patch_receipt(&review.patch_id, &review.result_sha256), cap)
}

pub(super) fn issue(access: &Access<'_>, args: Issue) -> Result<Value, Error> {
    let cap = access.cap(args.max_bytes)?;
    let binding = access.binding();
    let reference = &args.source_ref;
    if reference.document_id != binding.document_id
        || reference.revision_id != binding.revision_id
        || reference.revision_sha256 != binding.revision_sha256
    {
        return Err(Error::Arguments);
    }
    if !fits(&issue_receipt(&ContentHash::of(b"")), cap)? {
        return Err(Error::Budget);
    }
    access.open_scene()?;
    let report = access
        .open_project()?
        .propose_issue(
            binding.scene_id,
            IssueDraft {
                title: args.title,
                description: args.description,
                source_ref: args.source_ref,
            },
        )
        .map_err(|_| Error::Candidate)?;
    bounded(issue_receipt(&report.id), cap)
}

fn patch_receipt(id: &ContentHash, result: &ContentHash) -> Value {
    json!({"status": "recorded", "patch_id": id, "result_sha256": result})
}

fn issue_receipt(id: &ContentHash) -> Value {
    json!({"status": "recorded", "issue_id": id})
}
