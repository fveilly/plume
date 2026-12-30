use super::{Operation, PatchApplied, PatchError, PatchReview, Proposal, StoredPatch, edit};
use crate::{
    Chapter, Error, Project, Result, Revision, RevisionBinding, Scene,
    authoring::{
        AUTHORING, Anchor, ArtifactRef, EditScope, EditTarget, FormatVersion, RangeOperation,
        RangePatch, RangePatchOperation, ScopedRange, Snapshot, StagedAuthoringText,
    },
    canon::SceneRef,
    manuscript::{WriteOptions, latest},
    scene_layout, storage, utf8,
};
use narrative_core::{ByteRange, ContentHash};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, path::PathBuf};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeBuffer {
    pub saved: RevisionBinding,
    pub scene_id: Option<Uuid>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct PinnedRange {
    pub scope_sha256: ContentHash,
    pub scope: EditScope,
    pub selected_text: String,
}

#[derive(Debug, Serialize)]
pub struct RangeReview {
    pub patch: RangePatch,
    pub review: PatchReview,
}

pub struct AuthoringRangeContext {
    pub scope: EditScope,
    pub scene_id: Uuid,
    pub selection: String,
    pub preceding: String,
    pub preceding_range: ByteRange,
    pub following: String,
    pub candidate: Option<StagedAuthoringText>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredScope {
    schema_version: FormatVersion<1>,
    project_id: Uuid,
    view_scene_id: Option<Uuid>,
    scene_id: Uuid,
    scope: EditScope,
    working_revision: Option<Revision>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredRangePatch {
    scope_sha256: ContentHash,
    patch: RangePatch,
}

impl StoredScope {
    fn selection(&self) -> Result<(&Snapshot, &ScopedRange)> {
        if let EditTarget::Ranges { base, ranges } = &self.scope.target
            && let [range] = ranges.as_slice()
        {
            Ok((base, range))
        } else {
            Err(PatchError::InvalidRangeProposal.into())
        }
    }
}

impl Project {
    pub fn authoring_range_context(
        &self,
        scope_sha256: &ContentHash,
        candidate: Option<&ContentHash>,
    ) -> Result<AuthoringRangeContext> {
        let record = self.read_range_scope(scope_sha256)?;
        let (snapshot, range) = record.selection()?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == snapshot.saved.document_id)
            .ok_or(Error::UnknownDocument(snapshot.saved.document_id))?;
        let base = self.check_range_base(chapter, &snapshot.saved)?;
        let saved = self.load_snapshot(base)?;
        let source = self.load_range_source(&record, &saved)?;
        let layout = record.working_revision.as_ref().unwrap_or(base);
        let scene = range_scene(layout, record.scene_id)?;
        let byte_range = range.byte_range;
        if byte_range.start < scene.byte_range.start || byte_range.end > scene.byte_range.end {
            return Err(PatchError::InvalidRange.into());
        }
        let protected = self.protected_blocks(chapter.document_id, base)?;
        Self::verify_passage_locks(&protected, &layout.scenes)?;
        if let Some(block) = scene.blocks.iter().find(|block| {
            protected.contains_key(&block.id)
                && block.byte_range.start < byte_range.end
                && byte_range.start < block.byte_range.end
        }) {
            return Err(PatchError::Locked(block.id).into());
        }
        let selection = byte_range
            .slice(&source)
            .ok_or(PatchError::InvalidRange)?
            .to_owned();
        let mut start = byte_range
            .start
            .saturating_sub(512)
            .max(scene.byte_range.start);
        while !source.is_char_boundary(start) {
            start += 1;
        }
        let preceding_range = ByteRange {
            start,
            end: byte_range.start,
        };
        let preceding = preceding_range
            .slice(&source)
            .ok_or(PatchError::InvalidRange)?
            .to_owned();
        let mut end = byte_range.end.saturating_add(512).min(scene.byte_range.end);
        while !source.is_char_boundary(end) {
            end -= 1;
        }
        let following = source[byte_range.end..end].to_owned();
        let candidate = candidate
            .map(|id| -> Result<_> {
                let stored: StoredRangePatch = self.read_authoring_record("patch", id)?;
                if stored.scope_sha256 != *scope_sha256 {
                    return Err(PatchError::InvalidRangeProposal.into());
                }
                let draft =
                    self.render_pinned_range(chapter, base, &record, &source, &stored.patch)?;
                let content_sha256 = ContentHash::of(&serde_json::to_vec(&stored.patch)?);
                let text = draft
                    .hunks
                    .into_iter()
                    .next()
                    .ok_or(PatchError::InvalidRangeProposal)?
                    .after;
                Ok(StagedAuthoringText {
                    text,
                    content_sha256,
                })
            })
            .transpose()?;
        Ok(AuthoringRangeContext {
            scope: record.scope,
            scene_id: record.scene_id,
            selection,
            preceding,
            preceding_range,
            following,
            candidate,
        })
    }

    pub fn pin_range(
        &self,
        buffer: &RangeBuffer,
        selection_utf16: ByteRange,
    ) -> Result<PinnedRange> {
        let _lock = self.lock()?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == buffer.saved.document_id)
            .ok_or(Error::UnknownDocument(buffer.saved.document_id))?;
        let base = self.check_range_base(chapter, &buffer.saved)?;
        let saved_text = self.load_snapshot(base)?;
        let (source, working_revision) =
            self.range_working_snapshot(chapter, base, &saved_text, buffer)?;
        let layout = working_revision.as_ref().unwrap_or(base);
        let (view, view_start) = view_text(layout, &source, buffer.scene_id)?;
        let start =
            utf16_source_offset(view, selection_utf16.start).ok_or(PatchError::InvalidRange)?;
        let end = utf16_source_offset(view, selection_utf16.end).ok_or(PatchError::InvalidRange)?;
        let byte_range = ByteRange {
            start: view_start + start,
            end: view_start + end,
        };
        byte_range.slice(&source).ok_or(PatchError::InvalidRange)?;
        let mut scenes = layout.scenes.iter().filter(|scene| {
            buffer.scene_id.is_none_or(|id| scene.id == id)
                && scene.byte_range.start <= byte_range.start
                && byte_range.end <= scene.byte_range.end
        });
        let scene = scenes.next().ok_or(PatchError::InvalidRange)?;
        if scenes.next().is_some() {
            return Err(PatchError::InvalidRange.into());
        }
        self.store_range_pin(
            &buffer.saved,
            scoped_range(scene, byte_range),
            scene.id,
            buffer.scene_id,
            working_revision,
            &source,
        )
    }

    /// Pin an exact saved byte span without translating it through editor coordinates.
    pub fn pin_saved_range(&self, scene: &SceneRef, byte_range: ByteRange) -> Result<PinnedRange> {
        self.pin_saved_view_range(scene, None, byte_range)
    }

    /// The same for an editor that shows only the scene `view_scene_id`, or the whole chapter.
    pub fn pin_saved_view_range(
        &self,
        scene: &SceneRef,
        view_scene_id: Option<Uuid>,
        byte_range: ByteRange,
    ) -> Result<PinnedRange> {
        let _lock = self.lock()?;
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == scene.source.document_id)
            .ok_or(Error::UnknownDocument(scene.source.document_id))?;
        let base = self.check_range_base(chapter, &scene.source)?;
        let target = range_scene(base, scene.scene_id)?;
        if byte_range.start < target.byte_range.start
            || byte_range.end > target.byte_range.end
            || byte_range.start >= byte_range.end
        {
            return Err(PatchError::InvalidRange.into());
        }
        let source = self.load_snapshot(base)?;
        self.store_range_pin(
            &scene.source,
            scoped_range(target, byte_range),
            target.id,
            view_scene_id,
            None,
            &source,
        )
    }

    fn store_range_pin(
        &self,
        saved: &RevisionBinding,
        range: ScopedRange,
        scene_id: Uuid,
        view_scene_id: Option<Uuid>,
        working_revision: Option<Revision>,
        source: &str,
    ) -> Result<PinnedRange> {
        let selected_text = range
            .byte_range
            .slice(source)
            .ok_or(PatchError::InvalidRange)?
            .to_owned();
        let working = working_revision.as_ref().map(|revision| ArtifactRef {
            id: revision.id,
            sha256: revision.sha256.clone(),
        });
        let scope = EditScope {
            id: Uuid::new_v4(),
            target: EditTarget::Ranges {
                base: Snapshot {
                    saved: saved.clone(),
                    working,
                },
                ranges: vec![range],
            },
        };
        let record = StoredScope {
            schema_version: FormatVersion,
            project_id: self.config.project_id,
            view_scene_id,
            scene_id,
            scope: scope.clone(),
            working_revision,
        };
        self.prepare_authoring_storage()?;
        if let Some(revision) = &record.working_revision {
            storage::write(
                &self.working_range_path(revision.id)?,
                source.as_bytes(),
                false,
            )?;
        }
        let scope_sha256 = self.write_authoring_record("scope", &record)?;
        Ok(PinnedRange {
            scope_sha256,
            scope,
            selected_text,
        })
    }

    pub fn propose_range(
        &self,
        scope_sha256: &ContentHash,
        range_id: Uuid,
        replacement: String,
    ) -> Result<RangeReview> {
        let _lock = self.lock()?;
        let record = self.read_range_scope(scope_sha256)?;
        let (snapshot, range) = record.selection()?;
        if range.id != range_id {
            return Err(PatchError::InvalidRangeProposal.into());
        }
        let manifest = self.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == snapshot.saved.document_id)
            .ok_or(Error::UnknownDocument(snapshot.saved.document_id))?;
        let base = self.check_range_base(chapter, &snapshot.saved)?;
        let saved_text = self.load_snapshot(base)?;
        let source = self.load_range_source(&record, &saved_text)?;
        let layout = record.working_revision.as_ref().unwrap_or(base);
        let scene = range_scene(layout, record.scene_id)?;
        let bytes = range
            .byte_range
            .slice(&source)
            .ok_or(PatchError::InvalidRange)?;
        let (left_anchor, right_anchor) = anchors(&source, scene, range.byte_range);
        let replacement = with_line_endings(replacement, &source, range.byte_range.start);
        let patch = RangePatch {
            schema_version: FormatVersion,
            base: snapshot.clone(),
            scope_id: record.scope.id,
            operations: vec![RangePatchOperation::Range(RangeOperation::ReplaceRange {
                range_id,
                byte_range: range.byte_range,
                expected_before_hash: ContentHash::of(bytes.as_bytes()),
                left_anchor,
                right_anchor,
                text: replacement,
            })],
        };
        let draft = self.render_pinned_range(chapter, base, &record, &source, &patch)?;
        let stored = StoredRangePatch {
            scope_sha256: scope_sha256.clone(),
            patch,
        };
        let patch_id = self.write_authoring_record("patch", &stored)?;
        Ok(RangeReview {
            patch: stored.patch,
            review: PatchReview {
                schema_version: 2,
                patch_id,
                file_name: chapter.file_name.clone(),
                document_id: chapter.document_id,
                scene_id: Some(record.scene_id),
                base_revision_id: base.id,
                base_revision: base.sha256.clone(),
                result_sha256: ContentHash::of(draft.text.as_bytes()),
                hunks: draft.hunks,
            },
        })
    }

    pub fn apply_range(
        &self,
        patch_id: &ContentHash,
        result_sha256: &ContentHash,
        buffer: &RangeBuffer,
    ) -> Result<PatchApplied> {
        self.apply_range_inner(patch_id, result_sha256, buffer, false, || Ok(()))
    }

    /// Validate session inputs under the write lock and recover an already committed receipt.
    pub fn apply_range_checked<E: From<Error>>(
        &self,
        patch_id: &ContentHash,
        result_sha256: &ContentHash,
        buffer: &RangeBuffer,
        check: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<PatchApplied, E> {
        self.apply_range_inner(patch_id, result_sha256, buffer, true, check)
    }

    fn apply_range_inner<E: From<Error>>(
        &self,
        patch_id: &ContentHash,
        result_sha256: &ContentHash,
        buffer: &RangeBuffer,
        replay_committed: bool,
        check: impl FnOnce() -> std::result::Result<(), E>,
    ) -> std::result::Result<PatchApplied, E> {
        let _lock = self.lock()?;
        let stored: StoredRangePatch = self.read_authoring_record("patch", patch_id)?;
        let record = self.read_range_scope(&stored.scope_sha256)?;
        let (snapshot, _) = record.selection()?;
        if buffer.saved != snapshot.saved || buffer.scene_id != record.view_scene_id {
            return Err(Error::from(PatchError::ChangedRangeBuffer).into());
        }
        let history = self.manifest()?;
        let pinned = history
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == snapshot.saved.document_id)
            .and_then(|chapter| chapter.revision(snapshot.saved.revision_id))
            .filter(|revision| revision.sha256 == snapshot.saved.sha256)
            .ok_or_else(|| Error::from(PatchError::ChangedRangeBuffer))?;
        let saved_text = self.load_snapshot(pinned)?;
        let source = self.load_range_source(&record, &saved_text)?;
        let layout = record.working_revision.as_ref().unwrap_or(pinned);
        if view_text(layout, &source, record.view_scene_id)?.0 != buffer.text {
            return Err(Error::from(PatchError::ChangedRangeBuffer).into());
        }
        if let Some(recovered) = self.recover_write_locked()?
            && recovered.patch_id.as_ref() == Some(patch_id)
            && recovered.revision_sha256 == *result_sha256
        {
            return Ok(PatchApplied {
                patch_id: patch_id.clone(),
                document_id: recovered.document_id,
                revision_id: recovered.revision_id,
                revision_sha256: recovered.revision_sha256,
            });
        }
        let mut manifest = self.manifest()?;
        let index = manifest
            .chapters
            .iter()
            .position(|chapter| chapter.document_id == snapshot.saved.document_id)
            .ok_or(Error::UnknownDocument(snapshot.saved.document_id))?;
        let chapter = &manifest.chapters[index];
        if replay_committed
            && let Some(revision) = chapter.revisions.iter().find(|revision| {
                revision.applied_patch_id.as_ref() == Some(patch_id)
                    && revision.sha256 == *result_sha256
            })
        {
            return Ok(PatchApplied {
                patch_id: patch_id.clone(),
                document_id: chapter.document_id,
                revision_id: revision.id,
                revision_sha256: revision.sha256.clone(),
            });
        }
        check()?;
        let base = self.check_range_base(chapter, &snapshot.saved)?;
        let draft = self.render_pinned_range(chapter, base, &record, &source, &stored.patch)?;
        if ContentHash::of(draft.text.as_bytes()) != *result_sha256 {
            return Err(Error::from(PatchError::InvalidRangeProposal).into());
        }
        if let Some(working) = &record.working_revision {
            self.store_snapshot(working, source.as_bytes())?;
            storage::sync_parent(&self.snapshot_path(&working.sha256)?)?;
        }
        let mut revision = self.new_revision(
            &draft.text,
            Some(layout.id),
            draft.scenes,
            draft.diagnostics,
            draft.manual_scene_starts,
        )?;
        revision.applied_patch_id = Some(patch_id.clone());
        let options = WriteOptions {
            patch_id: Some(patch_id.clone()),
            working_parent: record.working_revision,
            ..WriteOptions::default()
        };
        let receipt =
            self.commit_write_chain_locked(&mut manifest, index, &draft.text, revision, options)?;
        Ok(PatchApplied {
            patch_id: patch_id.clone(),
            document_id: receipt.document_id,
            revision_id: receipt.revision_id,
            revision_sha256: receipt.revision_sha256,
        })
    }

    fn check_range_base<'a>(
        &self,
        chapter: &'a Chapter,
        expected: &RevisionBinding,
    ) -> Result<&'a Revision> {
        let base = latest(chapter)?;
        if base.id != expected.revision_id || base.sha256 != expected.sha256 {
            return Err(PatchError::Stale(base.id).into());
        }
        self.require_current(chapter, base)?;
        if !base.scene_layout_resolved() {
            return Err(Error::UnresolvedSceneLayout(base.id));
        }
        Ok(base)
    }

    fn range_working_snapshot<'a>(
        &self,
        chapter: &Chapter,
        base: &Revision,
        saved: &'a str,
        buffer: &RangeBuffer,
    ) -> Result<(Cow<'a, str>, Option<Revision>)> {
        if view_text(base, saved, buffer.scene_id)?.0 == buffer.text {
            return Ok((Cow::Borrowed(saved), None));
        }
        if buffer.text.len() as u64 > storage::MAX_SOURCE_BYTES {
            return Err(Error::TooLarge {
                path: self.manuscript_path(&chapter.file_name)?,
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
        let (text, scenes, diagnostics, manual_starts) = if let Some(scene_id) = buffer.scene_id {
            let scene = range_scene(base, scene_id)?;
            let draft = self.render_patch(
                chapter,
                base,
                &StoredPatch {
                    document_id: chapter.document_id,
                    scene_id: Some(scene_id),
                    proposal: Proposal {
                        schema_version: 1,
                        base_revision_id: base.id,
                        base_revision: base.sha256.clone(),
                        operations: vec![Operation::ReplaceScene {
                            scene_id,
                            expected_before_hash: scene.sha256.clone(),
                            text: buffer.text.clone(),
                        }],
                    },
                },
            )?;
            (
                draft.text,
                draft.scenes,
                draft.diagnostics,
                draft.manual_scene_starts,
            )
        } else {
            let starts = base.manual_scene_starts.clone();
            let (scenes, diagnostics) = scene_layout::reconcile(
                &buffer.text,
                &base.scene_separator,
                Some((base, saved)),
                starts.as_deref(),
            )?;
            (buffer.text.clone(), scenes, diagnostics, starts)
        };
        if text.len() as u64 > storage::MAX_SOURCE_BYTES {
            return Err(Error::TooLarge {
                path: self.manuscript_path(&chapter.file_name)?,
                max_bytes: storage::MAX_SOURCE_BYTES,
            });
        }
        let revision =
            self.new_revision(&text, Some(base.id), scenes, diagnostics, manual_starts)?;
        if !revision.scene_layout_resolved() {
            return Err(PatchError::UnresolvedManualStart.into());
        }
        Self::verify_passage_locks(
            &self.protected_blocks(chapter.document_id, base)?,
            &revision.scenes,
        )?;
        Ok((Cow::Owned(text), Some(revision)))
    }

    fn render_pinned_range(
        &self,
        chapter: &Chapter,
        base: &Revision,
        record: &StoredScope,
        source: &str,
        patch: &RangePatch,
    ) -> Result<edit::Draft> {
        let (snapshot, range) = record.selection()?;
        let layout = record.working_revision.as_ref().unwrap_or(base);
        let scene = range_scene(layout, record.scene_id)?;
        let [
            RangePatchOperation::Range(RangeOperation::ReplaceRange {
                range_id,
                byte_range,
                expected_before_hash,
                left_anchor,
                right_anchor,
                text,
            }),
        ] = patch.operations.as_slice()
        else {
            return Err(PatchError::InvalidRangeProposal.into());
        };
        let bounds = range.byte_range;
        let before = bounds.slice(source).ok_or(PatchError::InvalidRange)?;
        if patch.base != *snapshot
            || patch.scope_id != record.scope.id
            || *range_id != range.id
            || *byte_range != bounds
            || bounds.start < scene.byte_range.start
            || bounds.end > scene.byte_range.end
            || ContentHash::of(before.as_bytes()) != *expected_before_hash
        {
            return Err(PatchError::InvalidRangeProposal.into());
        }
        let (expected_left, expected_right) = anchors(source, scene, bounds);
        if expected_left != *left_anchor || expected_right != *right_anchor {
            return Err(PatchError::InvalidRangeProposal.into());
        }
        let path = self.manuscript_path(&chapter.file_name)?;
        let draft = edit::render_range(
            &path,
            chapter.document_id,
            layout,
            source,
            scene.id,
            bounds,
            text,
        )?;
        Self::verify_passage_locks(
            &self.protected_blocks(chapter.document_id, base)?,
            &draft.scenes,
        )?;
        Ok(draft)
    }

    fn read_range_scope(&self, hash: &ContentHash) -> Result<StoredScope> {
        let scope: StoredScope = self.read_authoring_record("scope", hash)?;
        if scope.project_id != self.config.project_id {
            return Err(PatchError::InvalidRangeProposal.into());
        }
        Ok(scope)
    }

    fn load_range_source<'a>(&self, record: &StoredScope, saved: &'a str) -> Result<Cow<'a, str>> {
        let (base, _) = record.selection()?;
        match (&base.working, &record.working_revision) {
            (None, None) => Ok(Cow::Borrowed(saved)),
            (Some(reference), Some(revision))
                if reference.id == revision.id
                    && reference.sha256 == revision.sha256
                    && revision.parent_revision_id == Some(base.saved.revision_id) =>
            {
                let path = self.working_range_path(revision.id)?;
                let bytes = storage::read(&path, storage::MAX_SOURCE_BYTES)?;
                if ContentHash::of(&bytes) != reference.sha256 {
                    return Err(PatchError::CorruptPatch(reference.sha256.clone()).into());
                }
                let text = utf8(&path, &bytes)?;
                crate::validate_ranges(revision, text)?;
                Ok(Cow::Owned(text.to_owned()))
            }
            _ => Err(PatchError::InvalidRangeProposal.into()),
        }
    }

    fn working_range_path(&self, id: Uuid) -> Result<PathBuf> {
        self.path(&format!("{AUTHORING}/working-{id}.md"))
    }
}

fn range_scene(layout: &Revision, scene_id: Uuid) -> Result<&Scene> {
    layout
        .scenes
        .iter()
        .find(|scene| scene.id == scene_id)
        .ok_or_else(|| PatchError::InvalidScope(scene_id).into())
}

fn view_text<'a>(
    layout: &Revision,
    source: &'a str,
    scene_id: Option<Uuid>,
) -> Result<(&'a str, usize)> {
    let Some(scene_id) = scene_id else {
        return Ok((source, 0));
    };
    let range = range_scene(layout, scene_id)?.byte_range;
    let text = range.slice(source).ok_or(PatchError::InvalidRange)?;
    Ok((text, range.start))
}

fn block_at(scene: &Scene, byte: usize) -> Option<Uuid> {
    scene
        .blocks
        .iter()
        .find(|block| (block.byte_range.start..block.byte_range.end).contains(&byte))
        .map(|block| block.id)
}

fn scoped_range(scene: &Scene, byte_range: ByteRange) -> ScopedRange {
    let last_byte = if byte_range.start == byte_range.end {
        byte_range.end
    } else {
        byte_range.end - 1
    };
    ScopedRange {
        id: Uuid::new_v4(),
        byte_range,
        start_block_id: block_at(scene, byte_range.start),
        end_block_id: block_at(scene, last_byte),
    }
}

pub fn utf16_source_offset(original: &str, offset: usize) -> Option<usize> {
    let text = original.strip_prefix('\u{feff}').unwrap_or(original);
    let bom = original.len() - text.len();
    let mut consumed = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, character)) = chars.next() {
        if consumed == offset {
            return Some(bom + index);
        }
        consumed += character.len_utf16();
        if consumed > offset {
            return None;
        }
        if character == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
            chars.next();
        }
    }
    (consumed == offset).then_some(original.len())
}

/// A new text comes with plain line feeds from a model or a text field. Lines
/// that end like those around them keep the manuscript free of mixed endings.
fn with_line_endings(text: String, source: &str, at: usize) -> String {
    let after = source[at..].find('\n').map(|offset| at + offset);
    let windows = after
        .or_else(|| source.find('\n'))
        .is_some_and(|end| source[..end].ends_with('\r'));
    if windows && text.contains('\n') {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text
    }
}

fn anchors(source: &str, scene: &Scene, range: ByteRange) -> (Anchor, Anchor) {
    let mut left = range.start.saturating_sub(32).max(scene.byte_range.start);
    while !source.is_char_boundary(left) {
        left += 1;
    }
    let mut right = (range.end + 32).min(scene.byte_range.end);
    while !source.is_char_boundary(right) {
        right -= 1;
    }
    let anchor = |start, end| Anchor {
        byte_range: ByteRange { start, end },
        sha256: ContentHash::of(&source.as_bytes()[start..end]),
    };
    (anchor(left, range.start), anchor(range.end, right))
}
