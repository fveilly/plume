use super::{
    Error,
    release::{self, Candidate, ChapterApproval, Publication},
    verify_binding,
};
pub use crate::lexical::MatchKind;
use crate::{
    alignment::{self, Pair, Passage, Passages},
    lexical::{Match, Query},
};
use narrative_core::ContentHash;
use narrative_project::{Project, RevisionBinding, TranslationArtifact, TranslationTrack};
use serde::Serialize;
use std::collections::{HashMap, hash_map::Entry};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct MemoryHit {
    pub match_kind: MatchKind,
    pub similarity_per_mille: usize,
    pub alignment_sha256: ContentHash,
    pub group_id: Uuid,
    pub source: RevisionBinding,
    pub target: RevisionBinding,
    pub source_passages: Vec<Passage>,
    pub target_passages: Vec<Passage>,
    pub publications: Vec<PublicationReference>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PublicationReference {
    pub sha256: ContentHash,
    pub approval_sha256: ContentHash,
    pub stale_reasons: Vec<StaleReason>,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StaleReason {
    SourceChanged,
    TargetChanged,
    ReviewChanged,
}

pub fn search(
    project: &Project,
    track: &TranslationTrack,
    text: &str,
    limit: usize,
    include_stale: bool,
) -> Result<Vec<MemoryHit>, Error> {
    let query = Query::new(text).ok_or(Error::EmptyMemoryQuery)?;
    if limit == 0 {
        return Ok(Vec::new());
    }
    let batches = publication_batches(project, track)?;
    let mut ranked = Vec::new();
    for (alignment_sha256, publications) in batches {
        let alignment = alignment::load(project, track, &alignment_sha256)?;
        let plan = &alignment.plan;
        if publications.iter().any(|(_, publication)| {
            publication.binding.source != plan.source || publication.binding.target != plan.target
        }) {
            return Err(Error::InvalidArtifact("publication"));
        }
        let pair = alignment::load_pair(project, track, plan)?;
        if !include_stale && (!pair.source_current || !pair.target_current) {
            continue;
        }
        let source = Passages::new(&pair.source, &pair.source_text, plan.source.document_id);
        let target = Passages::new(&pair.target, &pair.target_text, plan.target.document_id);
        let mut matches = Vec::new();
        for group in plan
            .groups
            .iter()
            .filter(|group| !group.source_blocks.is_empty() && !group.target_blocks.is_empty())
        {
            let texts = group
                .source_blocks
                .iter()
                .map(|&id| source.get(id).map(|(_, text)| text))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(score) = query.score(texts, true) {
                matches.push((score, group));
            }
        }
        if matches.is_empty() {
            continue;
        }
        let review = alignment::validate(project, track, plan, &pair)?;
        if !review.issues.is_empty() {
            return Err(alignment::Error::InvalidPlan(review.issues.len()).into());
        }
        let provenance = eligible_publications(project, track, &pair, publications, include_stale)?;
        if provenance.is_empty() {
            continue;
        }
        for (score, group) in matches {
            ranked.push((
                score,
                MemoryHit {
                    match_kind: score.kind,
                    similarity_per_mille: score.similarity_per_mille,
                    alignment_sha256: alignment_sha256.clone(),
                    group_id: group.group_id,
                    source: alignment.plan.source.clone(),
                    target: alignment.plan.target.clone(),
                    source_passages: source.collect(&group.source_blocks)?,
                    target_passages: target.collect(&group.target_blocks)?,
                    publications: provenance.clone(),
                },
            ));
        }
    }
    rank(project, ranked, limit)
}

type PublicationBatch = Vec<(ContentHash, Publication)>;

fn publication_batches(
    project: &Project,
    track: &TranslationTrack,
) -> Result<HashMap<ContentHash, PublicationBatch>, Error> {
    let mut batches = HashMap::<_, Vec<_>>::new();
    for sha256 in project.translation_artifact_ids(track, TranslationArtifact::Publication)? {
        let publication: Publication =
            project.load_translation_artifact(track, TranslationArtifact::Publication, &sha256)?;
        verify_binding(project, track, &publication.binding, "publication")?;
        batches
            .entry(publication.binding.alignment_sha256.clone())
            .or_default()
            .push((sha256, publication));
    }
    Ok(batches)
}

fn eligible_publications(
    project: &Project,
    track: &TranslationTrack,
    pair: &Pair,
    publications: PublicationBatch,
    include_stale: bool,
) -> Result<Vec<PublicationReference>, Error> {
    let mut approvals = HashMap::<ContentHash, (ChapterApproval, Candidate)>::new();
    let mut current_candidates = HashMap::<ContentHash, bool>::new();
    let mut eligible = Vec::new();
    for (sha256, publication) in publications {
        let (approval, candidate) = match approvals.entry(publication.approval_sha256.clone()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(release::load_approval(
                project,
                track,
                &publication.approval_sha256,
            )?),
        };
        if publication.binding != approval.binding {
            return Err(Error::InvalidArtifact("publication"));
        }
        let mut stale_reasons = Vec::new();
        if !pair.source_current {
            stale_reasons.push(StaleReason::SourceChanged);
        }
        if !pair.target_current {
            stale_reasons.push(StaleReason::TargetChanged);
        }
        if stale_reasons.is_empty() {
            let current = match current_candidates.entry(approval.candidate_sha256.clone()) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => *entry.insert(
                    match release::require_current_candidate(project, track, candidate) {
                        Ok(_) => true,
                        Err(Error::StaleCandidate) => false,
                        Err(error) => return Err(error),
                    },
                ),
            };
            if !current {
                stale_reasons.push(StaleReason::ReviewChanged);
            }
        }
        if include_stale || stale_reasons.is_empty() {
            eligible.push(PublicationReference {
                sha256,
                approval_sha256: publication.approval_sha256,
                stale_reasons,
            });
        }
    }
    Ok(eligible)
}

fn rank(
    project: &Project,
    mut ranked: Vec<(Match, MemoryHit)>,
    limit: usize,
) -> Result<Vec<MemoryHit>, Error> {
    if ranked.is_empty() {
        return Ok(Vec::new());
    }
    let chapter_order: HashMap<_, _> = project
        .manifest()?
        .chapters
        .iter()
        .enumerate()
        .map(|(index, chapter)| (chapter.document_id, index))
        .collect();
    ranked.sort_unstable_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| right.current().cmp(&left.current()))
            .then_with(|| {
                chapter_order
                    .get(&left.source.document_id)
                    .cmp(&chapter_order.get(&right.source.document_id))
            })
            .then_with(|| left.source_start().cmp(&right.source_start()))
            .then_with(|| {
                left.alignment_sha256
                    .as_str()
                    .cmp(right.alignment_sha256.as_str())
            })
            .then_with(|| left.group_id.cmp(&right.group_id))
    });
    Ok(ranked.into_iter().take(limit).map(|(_, hit)| hit).collect())
}

impl MemoryHit {
    fn current(&self) -> bool {
        self.publications
            .iter()
            .any(|publication| publication.stale_reasons.is_empty())
    }

    fn source_start(&self) -> usize {
        self.source_passages[0].reference.byte_range.start
    }
}
