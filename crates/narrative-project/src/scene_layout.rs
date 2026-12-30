use crate::{
    ChapterWrite, Error, IdentityDiagnostic, Manifest, Project, Result, Revision, Scene, identity,
    manuscript::latest, markdown,
};
use narrative_core::ContentHash;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub enum SceneLayoutEdit {
    SplitBefore(Uuid),
    JoinWithPrevious(usize),
    Reset,
}

impl Project {
    pub fn edit_scene_layout(
        &self,
        chapter_number: usize,
        expected: Uuid,
        edit: SceneLayoutEdit,
    ) -> Result<ChapterWrite> {
        let _lock = self.lock()?;
        self.recover_write_locked()?;
        let mut manifest = self.manifest()?;
        let index = chapter_number
            .checked_sub(1)
            .ok_or(Error::UnknownChapter(chapter_number))?;
        let chapter = manifest
            .chapters
            .get(index)
            .ok_or(Error::UnknownChapter(chapter_number))?;
        let base = latest(chapter)?;
        if base.id != expected {
            return Err(Error::StaleRevision {
                requested: expected,
                current: base.id,
            });
        }
        self.require_current(chapter, base)?;
        let source = self.load_snapshot(base)?;
        let starts = match edit {
            SceneLayoutEdit::Reset => None,
            _ if !base.scene_layout_resolved() => {
                return Err(Error::UnresolvedSceneLayout(base.id));
            }
            SceneLayoutEdit::SplitBefore(id) => {
                let scene = base
                    .scenes
                    .iter()
                    .find(|scene| scene.blocks.iter().any(|block| block.id == id))
                    .ok_or(Error::UnknownSceneBlock(id))?;
                if scene.blocks.first().is_some_and(|block| block.id == id) {
                    return Ok(ChapterWrite::unchanged(chapter.document_id, base));
                }
                let mut starts = starts_for(base, None)?;
                starts.push(id);
                let selected: HashSet<_> = starts.into_iter().collect();
                Some(
                    base.scenes
                        .iter()
                        .flat_map(|scene| &scene.blocks)
                        .map(|block| block.id)
                        .filter(|id| selected.contains(id))
                        .collect(),
                )
            }
            SceneLayoutEdit::JoinWithPrevious(scene) => {
                if !(2..=base.scenes.len()).contains(&scene) {
                    return Err(Error::InvalidSceneJoin(scene));
                }
                Some(starts_for(base, Some(scene))?)
            }
        };
        if starts == base.manual_scene_starts {
            return Ok(ChapterWrite::unchanged(chapter.document_id, base));
        }
        let (scenes, diagnostics) = reconcile(
            &source,
            &base.scene_separator,
            Some((base, &source)),
            starts.as_deref(),
        )?;
        let revision = self.new_revision(&source, Some(base.id), scenes, diagnostics, starts)?;
        self.commit_scene_layout_locked(&mut manifest, index, revision)
    }

    // Both sides use the same verified source bytes. Only the manifest needs
    // publication, so this is a single-file metadata transaction.
    pub(super) fn commit_scene_layout_locked(
        &self,
        manifest: &mut Manifest,
        index: usize,
        revision: Revision,
    ) -> Result<ChapterWrite> {
        let chapter = &mut manifest.chapters[index];
        self.require_current(chapter, latest(chapter)?)?;
        let result = ChapterWrite {
            document_id: chapter.document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
            changed: true,
        };
        chapter.revisions.push(revision);
        self.write_manifest(manifest)?;
        Ok(result)
    }
}

fn starts_for(revision: &Revision, omit: Option<usize>) -> Result<Vec<Uuid>> {
    revision
        .scenes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|(index, _)| Some(index + 1) != omit)
        .map(|(index, scene)| {
            scene
                .blocks
                .first()
                .map(|block| block.id)
                .ok_or(Error::SceneWithoutAnchor(index + 1))
        })
        .collect()
}

pub(super) fn reconcile(
    source: &str,
    separator: &str,
    previous: Option<(&Revision, &str)>,
    starts: Option<&[Uuid]>,
) -> Result<(Vec<Scene>, Vec<IdentityDiagnostic>)> {
    let mut automatic = markdown::parse(source, separator);
    let mut diagnostics = Vec::new();
    if let Some((previous, before)) = previous {
        if previous.sha256 == ContentHash::of(source.as_bytes()) {
            // These are the same source bytes, so even identical paragraphs
            // can be matched unambiguously by their exact ranges.
            let by_range: HashMap<_, _> = previous
                .scenes
                .iter()
                .flat_map(|scene| &scene.blocks)
                .map(|block| (block.byte_range.start, block))
                .collect();
            for block in automatic.iter_mut().flat_map(|scene| &mut scene.blocks) {
                if let Some(old) = by_range.get(&block.byte_range.start)
                    && old.byte_range == block.byte_range
                    && old.kind == block.kind
                    && old.sha256 == block.sha256
                {
                    block.id = old.id;
                }
            }
        } else {
            identity::reconcile_blocks(
                &previous.scenes,
                &mut automatic,
                Some((before, source)),
                &mut diagnostics,
            );
        }
    }
    let mut scenes = if let Some(starts) = starts {
        apply_manual(source, automatic, starts, &mut diagnostics)?
    } else {
        automatic
    };
    if let Some((previous, _)) = previous {
        identity::reconcile_scenes(&previous.scenes, &mut scenes, &mut diagnostics);
    }
    Ok((scenes, diagnostics))
}

fn apply_manual(
    source: &str,
    automatic: Vec<Scene>,
    starts: &[Uuid],
    diagnostics: &mut Vec<IdentityDiagnostic>,
) -> Result<Vec<Scene>> {
    let positions: HashMap<_, _> = automatic
        .iter()
        .flat_map(|scene| &scene.blocks)
        .enumerate()
        .filter(|(index, block)| {
            *index != 0 || markdown::has_scene_text(&source[..block.byte_range.start])
        })
        .map(|(_, block)| (block.id, block.byte_range.start))
        .collect();
    let mut cuts = Vec::new();
    let mut missing = false;
    for id in starts {
        if let Some(&cut) = positions.get(id) {
            cuts.push(cut);
        } else {
            diagnostics.push(IdentityDiagnostic::UnresolvedSceneStart { block_id: *id });
            missing = true;
        }
    }
    if missing {
        return Ok(automatic);
    }
    cuts.sort_unstable();
    cuts.dedup();
    partition(source, automatic, cuts)
}

// Manual spans cover the entire chapter. Markdown still supplies the blocks,
// so a manually projected boundary can never cut through a parsed node.
pub(super) fn partition(
    source: &str,
    parsed: Vec<Scene>,
    cuts: impl IntoIterator<Item = usize>,
) -> Result<Vec<Scene>> {
    let mut blocks = parsed.into_iter().flat_map(|scene| scene.blocks).peekable();
    let mut scenes = Vec::new();
    let mut start = 0;
    for end in cuts.into_iter().chain(std::iter::once(source.len())) {
        let text = source.get(start..end).ok_or(Error::InvalidSceneBoundary)?;
        let mut group = Vec::new();
        while blocks
            .peek()
            .is_some_and(|block| block.byte_range.start < end)
        {
            let block = blocks.next().expect("the next block was just checked");
            if block.byte_range.end > end {
                return Err(Error::InvalidSceneBoundary);
            }
            group.push(block);
        }
        if markdown::has_scene_text(text) {
            scenes.push(markdown::scene(start..end, source, group));
        }
        start = end;
    }
    if scenes.is_empty() {
        scenes.push(markdown::scene(0..source.len(), source, Vec::new()));
    }
    Ok(scenes)
}

// Scoped patches already verified their projected ranges. If an accepted edit
// changed the first block, anchor the boundary to its new first block.
pub(super) fn refresh_starts(source: &str, scenes: Vec<Scene>) -> Result<(Vec<Scene>, Vec<Uuid>)> {
    let anchors: Vec<_> = scenes
        .iter()
        .enumerate()
        .filter_map(|(index, scene)| {
            scene
                .blocks
                .first()
                .map(|block| (index, block.id, block.byte_range.start, scene.id))
        })
        .collect();
    let at_cuts = anchors.iter().filter(|(index, ..)| *index != 0);
    let cuts = at_cuts.clone().map(|(_, _, start, _)| *start);
    let ids: HashMap<_, _> = anchors
        .iter()
        .map(|(_, block, _, scene)| (*block, *scene))
        .collect();
    let mut rebuilt = partition(source, scenes, cuts)?;
    for scene in &mut rebuilt {
        if let Some(id) = scene.blocks.first().and_then(|block| ids.get(&block.id)) {
            scene.id = *id;
        }
    }
    let starts = at_cuts.map(|(_, block, _, _)| *block).collect();
    Ok((rebuilt, starts))
}
