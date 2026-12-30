use crate::{
    Error, PatchHunk, Result, Revision, RevisionBinding, Scene, TranslationDraftError, markdown,
    patch::edit, storage::MAX_SOURCE_BYTES,
};
use narrative_core::{ByteRange, ContentHash};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TargetEdit {
    pub range: ByteRange,
    pub before: String,
    pub replacement: String,
}

pub struct TargetRangeChange<'a> {
    pub target: &'a RevisionBinding,
    pub scene_id: Uuid,
    pub range: ByteRange,
    pub replacement: &'a str,
    pub result_sha256: &'a ContentHash,
}

pub struct TargetRangePreview {
    pub result_sha256: ContentHash,
    pub scenes: Vec<Scene>,
    pub hunks: Vec<PatchHunk>,
}

pub fn preview_target_range(
    document_id: Uuid,
    revision: &Revision,
    text: &str,
    scene_id: Uuid,
    range: ByteRange,
    replacement: &str,
) -> Result<TargetRangePreview> {
    let edited = render_target_range(document_id, revision, text, scene_id, range, replacement)?;
    Ok(TargetRangePreview {
        result_sha256: ContentHash::of(edited.text.as_bytes()),
        scenes: edited.scenes,
        hunks: edited.hunks,
    })
}

pub(super) fn render_target_range(
    document_id: Uuid,
    revision: &Revision,
    text: &str,
    scene_id: Uuid,
    range: ByteRange,
    replacement: &str,
) -> Result<edit::Draft> {
    let scene = revision
        .scenes
        .iter()
        .find(|scene| scene.id == scene_id)
        .ok_or(TranslationDraftError::InvalidGroupScope)?;
    if range.start < scene.byte_range.start
        || range.end > scene.byte_range.end
        || range.slice(text).is_none()
        || (text.starts_with('\u{feff}') && range.start < '\u{feff}'.len_utf8())
    {
        return Err(TranslationDraftError::InvalidGroupScope.into());
    }
    edit::render_range(
        Path::new("target draft"),
        document_id,
        revision,
        text,
        scene_id,
        range,
        replacement,
    )
}

pub fn validate_translation_fragment(text: &str, scene_separator: &str) -> Result<()> {
    check_size(text.len())?;
    let scenes = markdown::parse(text, scene_separator);
    if let [scene] = scenes.as_slice()
        && scene.byte_range == (0..text.len()).into()
        && !scene.blocks.is_empty()
    {
        return Ok(());
    }
    Err(TranslationDraftError::InvalidFragment.into())
}

pub fn preview_target_edit(
    revision: &Revision,
    text: &str,
    ids: &[Uuid],
    response: &str,
) -> Result<TargetEdit> {
    let id = ids
        .first()
        .ok_or(TranslationDraftError::InvalidGroupScope)?;
    let (scene_index, group) = revision
        .scenes
        .iter()
        .enumerate()
        .find_map(|(scene_index, scene)| {
            let start = scene.blocks.iter().position(|block| block.id == *id)?;
            let group = scene.blocks.get(start..start + ids.len())?;
            group
                .iter()
                .map(|block| block.id)
                .eq(ids.iter().copied())
                .then_some((scene_index, group))
        })
        .ok_or(TranslationDraftError::InvalidGroupScope)?;
    let range = ByteRange {
        start: group[0].byte_range.start,
        end: group[group.len() - 1].byte_range.end,
    };
    let before = range.slice(text).ok_or(Error::InvalidRanges(revision.id))?;
    let mut replacement = response
        .strip_prefix('\u{feff}')
        .unwrap_or(response)
        .to_owned();
    validate_translation_fragment(&replacement, &revision.scene_separator)?;
    if !replacement.ends_with(['\r', '\n']) {
        if before.ends_with("\r\n") {
            replacement.push_str("\r\n");
        } else if before.ends_with('\n') {
            replacement.push('\n');
        } else if before.ends_with('\r') {
            replacement.push('\r');
        }
    }
    check_size(text.len() - before.len() + replacement.len())?;
    let mut rendered = text.to_owned();
    rendered.replace_range(range.start..range.end, &replacement);
    verify_structure(revision, &rendered, scene_index, range, replacement.len())?;
    Ok(TargetEdit {
        range,
        before: before.to_owned(),
        replacement,
    })
}

fn check_size(bytes: usize) -> Result<()> {
    if bytes as u64 > MAX_SOURCE_BYTES {
        return Err(TranslationDraftError::ResponseTooLarge(MAX_SOURCE_BYTES).into());
    }
    Ok(())
}

fn verify_structure(
    revision: &Revision,
    rendered: &str,
    scene_index: usize,
    range: ByteRange,
    replacement_len: usize,
) -> Result<()> {
    let parsed = markdown::parse(rendered, &revision.scene_separator);
    if revision.scenes.len() != parsed.len() {
        return Err(TranslationDraftError::ChangesOutsideGroup.into());
    }
    let new_end = range.start + replacement_len;
    let shift_after = |position: usize| position - range.end + new_end;
    for (index, (old, new)) in revision.scenes.iter().zip(&parsed).enumerate() {
        let expected = ByteRange {
            start: if index > scene_index {
                shift_after(old.byte_range.start)
            } else {
                old.byte_range.start
            },
            end: if index >= scene_index {
                shift_after(old.byte_range.end)
            } else {
                old.byte_range.end
            },
        };
        let outside_before = old
            .blocks
            .iter()
            .filter(|block| {
                block.byte_range.end <= range.start || block.byte_range.start >= range.end
            })
            .map(|block| {
                let mut pos = block.byte_range;
                if pos.start >= range.end {
                    pos = (shift_after(pos.start)..shift_after(pos.end)).into();
                }
                (pos, block.kind, &block.sha256)
            });
        let outside_after = new
            .blocks
            .iter()
            .filter(|block| block.byte_range.start < range.start || block.byte_range.end > new_end)
            .map(|block| (block.byte_range, block.kind, &block.sha256));
        if new.byte_range != expected || !outside_before.eq(outside_after) {
            return Err(TranslationDraftError::ChangesOutsideGroup.into());
        }
    }
    Ok(())
}
