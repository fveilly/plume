//! Links between approved facts and the wording of one edition. A link names the fact, the edition
//! and the alignment it was made on. It never stands in for evidence from the manuscript.

mod impact;

pub use impact::{
    AffectedGroup, Basis, ChapterImpact, ChapterState, FactLabel, GroupFacts, Reason, TrackImpact,
    TranslationImpact, group_facts, impact,
};

use crate::{
    alignment::{self, Passages},
    pilot::contains_reference,
};
use narrative_core::{ByteRange, ContentHash, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    DraftRevision, Project, TranslationArtifact, TranslationDraftError, TranslationReference,
    TranslationTrack,
    knowledge::{
        ApprovedFacts, AssertionRef, LiteraryRelation, SourceAnchor, Value, carry_span, overlaps,
        same_statement,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Alignment(#[from] alignment::Error),
    #[error("the source or target revision changed. Reload the pair before linking a fact")]
    StalePair,
    #[error("link the fact as the author approved it; its current revision is different")]
    StaleFact,
    #[error("select words within one paragraph of the group's target text")]
    TargetScope,
    #[error("the quoted words must appear exactly once in the group's target text")]
    AmbiguousQuote,
    #[error("a fact link requires a reason and an author label")]
    MissingReason,
    #[error("stored fact link has inconsistent project or track provenance")]
    InvalidLink,
    #[error("this fact link was already withdrawn")]
    Withdrawn,
}

/// The author's statement that words of one edition rest on an approved fact.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FactLink {
    pub schema_version: u32,
    pub id: Uuid,
    pub project_id: Uuid,
    pub track_reference: String,
    pub alignment_sha256: ContentHash,
    pub group_id: Uuid,
    pub assertion: AssertionRef,
    pub relation: LiteraryRelation,
    /// Words of the target draft, never of the manuscript.
    pub target: SourceAnchor,
    pub rationale: String,
    pub linked_by: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FactLinkWithdrawal {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub track_reference: String,
    pub link_sha256: ContentHash,
    pub withdrawn_by: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct StoredLink {
    pub sha256: ContentHash,
    pub link: FactLink,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSpan {
    /// Words that appear once in the group's target text.
    Quote(String),
    /// A byte range of the target revision.
    Range(ByteRange),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRequest {
    pub alignment: ContentHash,
    pub group_id: Uuid,
    pub assertion: AssertionRef,
    pub relation: LiteraryRelation,
    pub target: TargetSpan,
    pub rationale: String,
}

pub fn link(
    project: &Project,
    track: &TranslationTrack,
    request: LinkRequest,
    actor: &str,
) -> Result<StoredLink, Error> {
    let (rationale, actor) = (request.rationale.trim(), actor.trim());
    if rationale.is_empty() || actor.is_empty() {
        return Err(Error::MissingReason);
    }
    if let Some(existing) = matching(project, track, &request)? {
        return Ok(existing);
    }
    let (_, sha256, link) =
        project.store_translation_release(track, TranslationArtifact::FactLink, || {
            let target = anchor(project, track, &request)?;
            let facts = project.approved_facts()?;
            if facts
                .active(request.assertion.assertion_id)
                .and_then(|active| active.reference().ok())
                .as_ref()
                != Some(&request.assertion)
            {
                return Err(Error::StaleFact);
            }
            Ok(FactLink {
                schema_version: SCHEMA_VERSION,
                id: Uuid::new_v4(),
                project_id: project.config().project_id,
                track_reference: track.reference_path(TranslationReference::TrackRules),
                alignment_sha256: request.alignment.clone(),
                group_id: request.group_id,
                assertion: request.assertion.clone(),
                relation: request.relation,
                target,
                rationale: rationale.to_owned(),
                linked_by: actor.to_owned(),
            })
        })?;
    Ok(StoredLink { sha256, link })
}

pub fn withdraw(
    project: &Project,
    track: &TranslationTrack,
    sha256: &ContentHash,
    actor: &str,
) -> Result<ContentHash, Error> {
    let actor = actor.trim();
    if actor.is_empty() {
        return Err(Error::MissingReason);
    }
    load(project, track, sha256)?;
    let (_, stored, _) = project.store_translation_release(
        track,
        TranslationArtifact::FactLinkWithdrawal,
        || {
            if withdrawn(project, track)?.contains(sha256) {
                return Err(Error::Withdrawn);
            }
            Ok(FactLinkWithdrawal {
                schema_version: SCHEMA_VERSION,
                project_id: project.config().project_id,
                track_reference: track.reference_path(TranslationReference::TrackRules),
                link_sha256: sha256.clone(),
                withdrawn_by: actor.to_owned(),
            })
        },
    )?;
    Ok(stored)
}

/// The links in force in this edition.
pub fn links(project: &Project, track: &TranslationTrack) -> Result<Vec<StoredLink>, Error> {
    let withdrawn = withdrawn(project, track)?;
    let mut links = Vec::new();
    for sha256 in project.translation_artifact_ids(track, TranslationArtifact::FactLink)? {
        if !withdrawn.contains(&sha256) {
            links.push(StoredLink {
                link: load(project, track, &sha256)?,
                sha256,
            });
        }
    }
    links.sort_by_key(|stored| {
        let source = &stored.link.target.source;
        (source.document_id, source.byte_range.start, stored.link.id)
    });
    Ok(links)
}

fn matching(
    project: &Project,
    track: &TranslationTrack,
    request: &LinkRequest,
) -> Result<Option<StoredLink>, Error> {
    let target = anchor(project, track, request)?;
    Ok(links(project, track)?.into_iter().find(|stored| {
        let link = &stored.link;
        link.alignment_sha256 == request.alignment
            && link.group_id == request.group_id
            && link.assertion == request.assertion
            && link.relation == request.relation
            && link.target == target
    }))
}

fn load(
    project: &Project,
    track: &TranslationTrack,
    sha256: &ContentHash,
) -> Result<FactLink, Error> {
    let link: FactLink =
        project.load_translation_artifact(track, TranslationArtifact::FactLink, sha256)?;
    if link.schema_version != SCHEMA_VERSION
        || link.project_id != project.config().project_id
        || link.track_reference != track.reference_path(TranslationReference::TrackRules)
        || link.target.span_sha256 != ContentHash::of(link.target.quote.as_bytes())
        || link.rationale.trim().is_empty()
        || link.linked_by.trim().is_empty()
    {
        return Err(Error::InvalidLink);
    }
    Ok(link)
}

fn withdrawn(project: &Project, track: &TranslationTrack) -> Result<HashSet<ContentHash>, Error> {
    project
        .translation_artifact_ids(track, TranslationArtifact::FactLinkWithdrawal)?
        .iter()
        .map(|id| {
            let record: FactLinkWithdrawal = project.load_translation_artifact(
                track,
                TranslationArtifact::FactLinkWithdrawal,
                id,
            )?;
            if record.schema_version != SCHEMA_VERSION
                || record.project_id != project.config().project_id
                || record.track_reference != track.reference_path(TranslationReference::TrackRules)
            {
                return Err(Error::InvalidLink);
            }
            Ok(record.link_sha256)
        })
        .collect()
}

/// The exact words of the group's current target text that a request names.
fn anchor(
    project: &Project,
    track: &TranslationTrack,
    request: &LinkRequest,
) -> Result<SourceAnchor, Error> {
    let record = alignment::load(project, track, &request.alignment)?;
    let pair = alignment::load_pair(project, track, &record.plan)?;
    if !pair.source_current || !pair.target_current {
        return Err(Error::StalePair);
    }
    let group = record
        .plan
        .groups
        .iter()
        .find(|group| group.group_id == request.group_id)
        .ok_or(Error::TargetScope)?;
    let passages = Passages::new(
        &pair.target,
        &pair.target_text,
        record.plan.target.document_id,
    );
    let mut found = Vec::new();
    for &id in &group.target_blocks {
        let (block, text) = passages.get(id)?;
        match &request.target {
            TargetSpan::Quote(quote) => {
                let quote = quote.trim();
                if quote.is_empty() {
                    return Err(Error::TargetScope);
                }
                for (at, _) in text.match_indices(quote) {
                    let start = block.byte_range.start + at;
                    let mut source = block.clone();
                    source.byte_range = (start..start + quote.len()).into();
                    found.push(source);
                }
            }
            TargetSpan::Range(range) => {
                let words = range.slice(&pair.target_text).ok_or(Error::TargetScope)?;
                let start = range.start + words.len() - words.trim_start().len();
                let mut source = block.clone();
                source.byte_range = (start..start + words.trim().len()).into();
                if contains_reference(&passages, &group.target_blocks, &source) {
                    found.push(source);
                }
            }
        }
    }
    let [source] = &found[..] else {
        return Err(match request.target {
            TargetSpan::Quote(_) => Error::AmbiguousQuote,
            TargetSpan::Range(_) => Error::TargetScope,
        });
    };
    let quote = source
        .byte_range
        .slice(&pair.target_text)
        .ok_or(Error::TargetScope)?;
    Ok(SourceAnchor {
        source: source.clone(),
        span_sha256: ContentHash::of(quote.as_bytes()),
        quote: quote.to_owned(),
    })
}

/// A link whose words stand unchanged in the latest target draft.
pub(crate) struct PlacedLink {
    pub stored: StoredLink,
    pub source: SourceRef,
    /// What the fact stated when the words were linked, if it states something else now.
    pub earlier: Option<Value>,
    pub current: Option<Value>,
    /// The words rest on an earlier statement and no link to the current one covers them.
    pub outdated: bool,
}

pub(crate) fn placed_links(
    project: &Project,
    track: &TranslationTrack,
    facts: &ApprovedFacts,
    head: &DraftRevision,
) -> Result<Vec<PlacedLink>, Error> {
    let mut drafts = HashMap::new();
    let mut placed = Vec::new();
    for stored in links(project, track)? {
        let anchor = &stored.link.target.source;
        if anchor.document_id != head.target.document_id {
            continue;
        }
        let before = match drafts.entry(anchor.revision_id) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let (draft, _, _) = project.translation_draft(
                    track,
                    head.source.document_id,
                    Some(anchor.revision_id),
                )?;
                entry.insert(draft.revision)
            }
        };
        let Some(source) = carry_span(before, &head.revision, anchor) else {
            continue;
        };
        let compared = facts.compare(&stored.link.assertion);
        placed.push(PlacedLink {
            source,
            earlier: compared
                .filter(|(pinned, active)| !same_statement(pinned, active))
                .map(|(pinned, _)| pinned.value.clone()),
            current: compared.map(|(_, active)| active.value.clone()),
            outdated: false,
            stored,
        });
    }
    let settled: Vec<_> = placed
        .iter()
        .filter(|item| item.earlier.is_none() && item.current.is_some())
        .map(|item| (item.stored.link.assertion.assertion_id, item.source.clone()))
        .collect();
    for item in &mut placed {
        item.outdated = item.earlier.is_some()
            && !settled.iter().any(|(id, source)| {
                *id == item.stored.link.assertion.assertion_id && overlaps(source, &item.source)
            });
    }
    Ok(placed)
}

/// Whether this edition's latest draft of a chapter still words what a fact said before.
pub(crate) fn outdated_link(
    project: &Project,
    track: &TranslationTrack,
    document: Uuid,
) -> Result<bool, Error> {
    let Some(head) = head(project, track, document)? else {
        return Ok(false);
    };
    let facts = project.approved_facts()?;
    Ok(placed_links(project, track, &facts, &head)?
        .iter()
        .any(|item| item.outdated))
}

fn head(
    project: &Project,
    track: &TranslationTrack,
    document: Uuid,
) -> Result<Option<DraftRevision>, Error> {
    match project.translation_draft(track, document, None) {
        Ok((draft, _, _)) => Ok(Some(draft)),
        Err(narrative_project::Error::TranslationDraft(TranslationDraftError::MissingDraft(_))) => {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}
