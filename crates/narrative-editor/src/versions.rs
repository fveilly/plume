//! The earlier versions of a chapter, for an author who wants an old text back.
use crate::{ChapterBinding, ChapterView, Editor, Error, Result, chapter_file_error, latest};
use narrative_core::ContentHash;
use narrative_project::Revision;
use serde::Serialize;
use uuid::Uuid;

/// Plume saves after each short pause. A version is worth showing when the author stopped for this
/// long, and at least this often while they write without a stop.
const PAUSE_MS: u64 = 10 * 60 * 1000;
const STRETCH_MS: u64 = 30 * 60 * 1000;
/// The bytes that disappear before the text that had them is shown, about one paragraph.
const CUT_BYTES: usize = 400;

/// What happened to the text right after a version.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionEnd {
    Pause,
    /// The author accepted a proposal.
    Proposal,
    /// A passage was removed.
    Cut,
    /// Another version came back.
    Return,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ChapterVersion {
    pub revision_id: Uuid,
    pub recorded_at_unix_ms: u64,
    pub end: VersionEnd,
}

/// What the choice needs from a revision. A text is known by its hash, so no snapshot is read.
struct Saved<'a> {
    id: Uuid,
    at: u64,
    length: usize,
    sha256: &'a ContentHash,
    proposal: bool,
    returned: bool,
}

impl<'a> From<&'a Revision> for Saved<'a> {
    fn from(revision: &'a Revision) -> Self {
        Self {
            id: revision.id,
            at: revision.recorded_at_unix_ms,
            length: revision
                .scenes
                .outline()
                .last()
                .map_or(0, |scene| scene.byte_range.end),
            sha256: &revision.sha256,
            proposal: revision.applied_patch_id.is_some(),
            returned: revision.restored_from_revision_id.is_some(),
        }
    }
}

/// The versions worth showing, newest first, without the current text.
fn choose(saved: &[Saved]) -> Vec<ChapterVersion> {
    let Some(current) = saved.last() else {
        return Vec::new();
    };
    let mut chosen: Vec<(&Saved, VersionEnd)> = Vec::new();
    // The first version since the last one shown, and the longest.
    let (mut start, mut longest) = (0, 0);
    for next in 1..saved.len() {
        let [here, after] = [&saved[next - 1], &saved[next]];
        if here.length >= saved[longest].length {
            longest = next - 1;
        }
        let shown = if after.returned {
            Some((here, VersionEnd::Return))
        } else if after.proposal {
            Some((here, VersionEnd::Proposal))
        } else if saved[longest].length >= after.length + CUT_BYTES {
            Some((&saved[longest], VersionEnd::Cut))
        } else if after.at.saturating_sub(here.at) >= PAUSE_MS
            || here.at.saturating_sub(saved[start].at) >= STRETCH_MS
        {
            Some((here, VersionEnd::Pause))
        } else {
            None
        };
        if let Some(shown) = shown {
            chosen.push(shown);
            (start, longest) = (next, next);
        }
    }
    let mut versions: Vec<ChapterVersion> = Vec::new();
    let mut last = current.sha256;
    for (version, end) in chosen.into_iter().rev() {
        if version.length == 0 || version.sha256 == current.sha256 || version.sha256 == last {
            continue;
        }
        last = version.sha256;
        versions.push(ChapterVersion {
            revision_id: version.id,
            recorded_at_unix_ms: version.at,
            end,
        });
    }
    versions
}

impl Editor {
    pub fn chapter_versions(&self, document_id: Uuid) -> Result<Vec<ChapterVersion>> {
        let manifest = self.project().reopen()?.manifest()?;
        let chapter = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(narrative_project::Error::UnknownDocument(document_id))?;
        latest(chapter)?;
        Ok(choose(
            &chapter
                .revisions
                .iter()
                .map(|revision| Saved::from(&**revision))
                .collect::<Vec<_>>(),
        ))
    }

    /// The text of a chapter as it was saved in one of its revisions.
    pub fn version_text(&self, document_id: Uuid, revision_id: Uuid) -> Result<String> {
        let project = self.project().reopen()?;
        let manifest = project.manifest()?;
        let revision = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document_id)
            .ok_or(narrative_project::Error::UnknownDocument(document_id))?
            .revision(revision_id)
            .ok_or(narrative_project::Error::UnknownRevision(revision_id))?;
        Ok(project.load_snapshot(revision)?)
    }

    /// Brings the text of an earlier revision back as a new one. Nothing is erased.
    pub fn restore_version(
        &self,
        binding: &ChapterBinding,
        revision_id: Uuid,
    ) -> Result<ChapterView> {
        let project = self.project().reopen()?;
        project
            .restore_chapter_bound(&binding.revision(), revision_id)
            .map_err(
                |error| match chapter_file_error(&project, binding.document_id, error) {
                    Error::Project(
                        narrative_project::Error::StaleRevision { .. }
                        | narrative_project::Error::UnindexedChapter(_),
                    ) => Error::ChangedChapter,
                    error => error,
                },
            )?;
        self.chapter(binding.document_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60 * 1000;

    struct Draft(Vec<(u64, usize, bool, bool, ContentHash, Uuid)>);

    impl Draft {
        /// Each save: its minute, its length, and "p" for a proposal or "r" for a return.
        fn new(saves: &[(u64, usize, &str)]) -> Self {
            Self(
                saves
                    .iter()
                    .map(|&(minute, length, kind)| {
                        let hash = ContentHash::of(length.to_string().as_bytes());
                        let (proposal, returned) = (kind == "p", kind == "r");
                        (
                            minute * MINUTE,
                            length,
                            proposal,
                            returned,
                            hash,
                            Uuid::new_v4(),
                        )
                    })
                    .collect(),
            )
        }

        /// The length and the end of each version shown, newest first.
        fn shown(&self) -> Vec<(usize, VersionEnd)> {
            let saved: Vec<_> = self
                .0
                .iter()
                .map(|(at, length, proposal, returned, sha256, id)| Saved {
                    id: *id,
                    at: *at,
                    length: *length,
                    sha256,
                    proposal: *proposal,
                    returned: *returned,
                })
                .collect();
            choose(&saved)
                .into_iter()
                .map(|version| {
                    let save = self.0.iter().find(|save| save.5 == version.revision_id);
                    (save.unwrap().1, version.end)
                })
                .collect()
        }
    }

    #[test]
    fn many_saves_make_one_version_until_the_author_stops() {
        let draft = Draft::new(&[
            (0, 0, ""),
            (1, 100, ""),
            (2, 200, ""),
            (3, 300, ""),
            (60, 310, ""),
            (61, 320, ""),
        ]);
        assert_eq!(draft.shown(), [(300, VersionEnd::Pause)]);
        assert!(Draft::new(&[]).shown().is_empty());
        assert!(Draft::new(&[(0, 50, "")]).shown().is_empty());
    }

    #[test]
    fn writing_without_a_stop_still_leaves_versions() {
        let saves: Vec<_> = (0..70)
            .map(|minute| (minute, 100 + minute as usize, ""))
            .collect();
        assert_eq!(
            Draft::new(&saves).shown(),
            [(161, VersionEnd::Pause), (130, VersionEnd::Pause)]
        );
    }

    #[test]
    fn the_text_before_a_loss_is_shown_even_when_it_goes_little_by_little() {
        let draft = Draft::new(&[
            (0, 1000, ""),
            (1, 1500, ""),
            (2, 1300, ""),
            (3, 1050, ""),
            (4, 1100, ""),
        ]);
        assert_eq!(draft.shown(), [(1500, VersionEnd::Cut)]);
    }

    #[test]
    fn a_proposal_and_a_return_keep_the_text_they_replaced() {
        let draft = Draft::new(&[(0, 500, ""), (1, 600, "p"), (2, 610, ""), (3, 500, "r")]);
        // The first text is the current one again.
        assert_eq!(draft.shown(), [(610, VersionEnd::Return)]);
        let draft = Draft::new(&[(0, 500, ""), (1, 600, "p")]);
        assert_eq!(draft.shown(), [(500, VersionEnd::Proposal)]);
    }
}
