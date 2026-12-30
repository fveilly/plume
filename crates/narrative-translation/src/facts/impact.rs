//! The aligned groups a knowledge change touches, edition by edition.

use super::{PlacedLink, head, placed_links};
use crate::{
    Recognition,
    alignment::{self, AlignmentRecord, Passage, Passages},
    build_intake,
    pilot::{self, Error},
};
use narrative_core::{ContentHash, SourceRef};
use narrative_project::{
    DraftRevision, Project, RevisionBinding, TranslationArtifact, TranslationTrack,
    change_impact::{Change, Classification, Node, Report, ReviewStatus},
    knowledge::{
        ApprovedFacts, AssertionRef, FactRole, LiteraryRelation, Value, carry_span, overlaps,
    },
};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct TranslationImpact {
    /// The previewed change. None lists what approved corrections left to check.
    pub change_sha256: Option<ContentHash>,
    pub tracks: Vec<TrackImpact>,
}

#[derive(Debug, Serialize)]
pub struct TrackImpact {
    pub track: TranslationTrack,
    /// Every translated chapter, including those the change does not touch.
    pub chapters: Vec<ChapterImpact>,
}

#[derive(Debug, Serialize)]
pub struct ChapterImpact {
    pub document_id: Uuid,
    pub file_name: String,
    pub state: ChapterState,
    pub alignment: Option<ContentHash>,
    /// Approvals recorded for this alignment. The report changes none of them.
    pub approvals: Vec<ContentHash>,
    pub groups: Vec<AffectedGroup>,
    pub unaffected_groups: usize,
    /// Reasons found in a chapter without a current alignment to place them in.
    pub unplaced: Vec<Reason>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChapterState {
    Aligned,
    /// The draft translates the current source, but no alignment was recorded for the pair.
    Unaligned,
    /// The source changed after this draft.
    SourceChanged,
}

#[derive(Debug, Serialize)]
pub struct AffectedGroup {
    pub group_id: Uuid,
    pub source: Vec<Passage>,
    pub target: Vec<Passage>,
    pub reasons: Vec<Reason>,
}

/// Why a group depends on the change, or on a fact.
#[derive(Clone, Debug, Serialize)]
pub struct Reason {
    #[serde(flatten)]
    pub basis: Basis,
    /// The fact's property. None for an entity or decision.
    pub property_id: Option<Uuid>,
    /// The fact, entity or decision, by its display name.
    pub title: String,
    pub quote: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// False for a link the author has not reviewed.
    pub reviewed: bool,
    pub to_check: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "basis", rename_all = "snake_case")]
pub enum Basis {
    /// The group translates a manuscript passage that establishes or uses the fact.
    SourcePassage { id: Uuid, role: FactRole },
    /// The author linked words of this edition to the fact.
    TargetPassage {
        link: ContentHash,
        relation: LiteraryRelation,
    },
    /// The manuscript passage was revised, but its earlier translation stands unchanged.
    UnrevisedTranslation { id: Uuid },
    /// The group uses a glossary term tied to the changed entity or decision.
    Term { entry_id: Uuid },
}

/// The facts recorded in each group of a current pair, for the author.
#[derive(Debug, Serialize)]
pub struct GroupFacts {
    pub facts: Vec<FactLabel>,
    pub groups: BTreeMap<Uuid, Vec<Reason>>,
}

#[derive(Debug, Serialize)]
pub struct FactLabel {
    pub assertion: AssertionRef,
    pub title: String,
    pub value: Value,
}

/// A reason with the block of the pair it stands on.
struct Located {
    side: alignment::Side,
    block: Uuid,
    reason: Reason,
}

/// Lists the groups a previewed change touches, or without one the groups that still rest on
/// what an approved fact said before. Reads only.
pub fn impact(
    project: &Project,
    change_sha256: Option<&ContentHash>,
    track: Option<&TranslationTrack>,
) -> Result<TranslationImpact, Error> {
    let names = Names::read(project)?;
    let change = match change_sha256 {
        Some(sha256) => {
            let review = project.review_change_impact(sha256)?;
            if review.status == ReviewStatus::Stale {
                return Err(Error::StaleChange);
            }
            Some(Previewed::new(&review.report, &names))
        }
        None => None,
    };
    let chapters = project.manifest()?.chapters;
    let tracks = match track {
        Some(track) => vec![track.clone()],
        None => project.translation_tracks()?,
    };
    let mut report = TranslationImpact {
        change_sha256: change_sha256.cloned(),
        tracks: Vec::new(),
    };
    for track in tracks {
        let translated: HashSet<_> = project.translated_documents(&track)?.into_iter().collect();
        let mut found = Vec::new();
        for chapter in &chapters {
            if !translated.contains(&chapter.document_id) {
                continue;
            }
            let Some(state) = Pair::read(project, &track, &names, chapter.document_id)? else {
                continue;
            };
            let located = match &change {
                Some(change) => state.touched(project, &track, &names, change)?,
                None => {
                    let mut located = state.recorded(&names);
                    located.retain(|item| item.reason.to_check);
                    located
                }
            };
            state.report(project, &track, &chapter.file_name, located, &mut found)?;
        }
        report.tracks.push(TrackImpact {
            track,
            chapters: found,
        });
    }
    Ok(report)
}

/// The facts recorded in each group, and the approved facts words can be linked to.
pub fn group_facts(
    project: &Project,
    track: &TranslationTrack,
    alignment: &ContentHash,
) -> Result<GroupFacts, Error> {
    let names = Names::read(project)?;
    let record = alignment::load(project, track, alignment)?;
    let pair = Pair::read(project, track, &names, record.plan.source.document_id)?
        .filter(|pair| pair.current.iter().any(|(id, _)| id == alignment))
        .ok_or(Error::StalePair)?;
    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for item in pair.recorded(&names) {
        if let Some(id) = group_of(&record, &item) {
            groups.entry(id).or_default().push(item.reason);
        }
    }
    let mut facts = names
        .facts
        .all_active()
        .map(|active| {
            Ok(FactLabel {
                assertion: active
                    .reference()
                    .map_err(narrative_project::knowledge::StoreError::from)
                    .map_err(narrative_project::Error::from)?,
                title: names.title(active.property_id),
                value: active.value.clone(),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    facts.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(GroupFacts { facts, groups })
}

fn group_of(record: &AlignmentRecord, item: &Located) -> Option<Uuid> {
    record
        .plan
        .groups
        .iter()
        .find(|group| {
            match item.side {
                alignment::Side::Source => &group.source_blocks,
                alignment::Side::Target => &group.target_blocks,
            }
            .contains(&item.block)
        })
        .map(|group| group.group_id)
}

struct Names {
    facts: ApprovedFacts,
    entities: HashMap<Uuid, String>,
}

impl Names {
    fn read(project: &Project) -> Result<Self, Error> {
        Ok(Self {
            facts: project.approved_facts()?,
            entities: project
                .catalog_entities(None)?
                .into_iter()
                .map(|entity| (entity.id, entity.metadata.name))
                .collect(),
        })
    }

    fn title(&self, property_id: Uuid) -> String {
        let Some(property) = self.facts.property(property_id) else {
            return property_id.to_string();
        };
        [
            self.entities.get(&property.subject_id).map(String::as_str),
            Some(property.predicate.as_str()),
            property.argument_key.as_deref(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

/// What a previewed change reaches, by source passage and by stable identity.
struct Previewed {
    passages: Vec<(SourceRef, Reason)>,
    facts: HashMap<Uuid, (String, Option<(Value, Value)>)>,
    /// Changed or reached entities and decisions, which glossary terms can name.
    named: HashMap<Uuid, String>,
}

impl Previewed {
    fn new(report: &Report, names: &Names) -> Self {
        let mut values = HashMap::new();
        for overlay in &report.overlay {
            for change in &overlay.changes {
                if let (Node::Fact(id), Change::Fact { before, after }) =
                    (overlay.active.node, change)
                {
                    values.insert(id, (before.value.clone(), after.value.clone()));
                }
            }
        }
        let title = |node: Node| {
            report
                .labels
                .iter()
                .find(|label| label.node == node)
                .map(|label| label.title.clone())
        };
        let mut facts = HashMap::new();
        let mut named = HashMap::new();
        for node in report
            .overlay
            .iter()
            .map(|overlay| overlay.active.node)
            .chain(
                report
                    .dependencies
                    .records
                    .iter()
                    .map(|record| record.affected.node),
            )
        {
            match node {
                Node::Fact(id) => {
                    let title = title(node).unwrap_or_else(|| {
                        names
                            .facts
                            .active(id)
                            .map_or_else(|| id.to_string(), |fact| names.title(fact.property_id))
                    });
                    facts.insert(id, (title, values.get(&id).cloned()));
                }
                Node::Entity(id) | Node::Decision(id) => {
                    named.insert(id, title(node).unwrap_or_else(|| id.to_string()));
                }
                Node::Record(_) => {}
            }
        }
        let passages = report
            .facts
            .iter()
            .flat_map(|facts| &facts.uses)
            .filter_map(|item| {
                let Node::Fact(id) = item.fact else {
                    return None;
                };
                let (title, change) = facts.get(&id).cloned()?;
                let (before, after) = change.unzip();
                Some((
                    item.current.clone()?,
                    Reason {
                        basis: Basis::SourcePassage {
                            id: item.id,
                            role: item.role,
                        },
                        property_id: names.facts.active(id).map(|fact| fact.property_id),
                        title,
                        quote: item.quote.clone(),
                        before,
                        after,
                        reviewed: matches!(item.classification, Classification::ReviewOnly),
                        to_check: true,
                    },
                ))
            })
            .collect();
        Self {
            passages,
            facts,
            named,
        }
    }
}

/// The latest draft of one chapter in one edition.
struct Pair {
    head: DraftRevision,
    source_current: bool,
    /// The chapter's latest recorded text, which may be newer than the text translated.
    latest: RevisionBinding,
    /// Alignments recorded for exactly this source and target.
    current: Vec<(ContentHash, AlignmentRecord)>,
    earlier: Vec<AlignmentRecord>,
    links: Vec<PlacedLink>,
    /// The target revisions of the earlier alignments.
    drafts: HashMap<Uuid, narrative_project::Revision>,
}

impl Pair {
    fn read(
        project: &Project,
        track: &TranslationTrack,
        names: &Names,
        document: Uuid,
    ) -> Result<Option<Self>, Error> {
        let Some(head) = head(project, track, document)? else {
            return Ok(None);
        };
        let source_current = match project.translation_source_revision(&head.source) {
            Ok((_, current)) => current,
            Err(narrative_project::Error::UnresolvedSceneLayout(_)) => false,
            Err(error) => return Err(error.into()),
        };
        let manifest = project.manifest()?;
        let Some(latest) = manifest
            .chapters
            .iter()
            .find(|chapter| chapter.document_id == document)
            .and_then(|chapter| Some(RevisionBinding::new(document, chapter.latest()?)))
        else {
            return Ok(None);
        };
        let mut current = Vec::new();
        let mut earlier = Vec::new();
        let mut drafts = HashMap::new();
        for sha256 in project.translation_artifact_ids(track, TranslationArtifact::Alignment)? {
            let record = alignment::load(project, track, &sha256)?;
            if record.plan.source.document_id != document {
                continue;
            }
            if source_current
                && record.plan.source == head.source
                && record.plan.target == head.target
            {
                current.push((sha256, record));
                continue;
            }
            let id = record.plan.target.revision_id;
            if let std::collections::hash_map::Entry::Vacant(entry) = drafts.entry(id) {
                entry.insert(
                    project
                        .translation_draft(track, document, Some(id))?
                        .0
                        .revision,
                );
            }
            earlier.push(record);
        }
        let links = placed_links(project, track, &names.facts, &head)?;
        Ok(Some(Self {
            head,
            source_current,
            latest,
            current,
            earlier,
            links,
            drafts,
        }))
    }

    /// Every fact recorded in the pair, with the ones to check marked.
    fn recorded(&self, names: &Names) -> Vec<Located> {
        let mut located = Vec::new();
        let outdated: HashSet<_> = names
            .facts
            .outdated()
            .into_iter()
            .map(|passage| passage.id)
            .collect();
        for passage in names.facts.recorded_in(&self.head.source) {
            located.push(Located {
                side: alignment::Side::Source,
                block: passage.source.block_id,
                reason: Reason {
                    basis: Basis::SourcePassage {
                        id: passage.id,
                        role: passage.role,
                    },
                    property_id: Some(passage.property_id),
                    title: names.title(passage.property_id),
                    quote: passage.quote,
                    to_check: outdated.contains(&passage.id),
                    before: passage.earlier,
                    after: Some(passage.current),
                    reviewed: true,
                },
            });
        }
        for item in &self.links {
            located.push(self.linked(
                item,
                names,
                (item.earlier.clone(), item.current.clone()),
                item.outdated,
            ));
        }
        self.unrevised(names, &mut located);
        located
    }

    fn linked(
        &self,
        item: &PlacedLink,
        names: &Names,
        (before, after): (Option<Value>, Option<Value>),
        to_check: bool,
    ) -> Located {
        let link = &item.stored.link;
        let property_id = names
            .facts
            .active(link.assertion.assertion_id)
            .map(|fact| fact.property_id);
        let title = property_id.map_or_else(
            || link.assertion.assertion_id.to_string(),
            |id| names.title(id),
        );
        Located {
            side: alignment::Side::Target,
            block: item.source.block_id,
            reason: Reason {
                basis: Basis::TargetPassage {
                    link: item.stored.sha256.clone(),
                    relation: link.relation,
                },
                property_id,
                title,
                quote: link.target.quote.clone(),
                before,
                after,
                reviewed: true,
                to_check,
            },
        }
    }

    /// Target paragraphs kept from an earlier alignment although the manuscript passage they
    /// translate rested on what a fact said before and was revised since.
    fn unrevised(&self, names: &Names, located: &mut Vec<Located>) {
        let standing: HashSet<_> = names
            .facts
            .recorded_in(&self.latest)
            .into_iter()
            .map(|passage| passage.id)
            .collect();
        let mut seen = HashSet::new();
        for record in &self.earlier {
            let recorded = names.facts.recorded_in(&record.plan.source);
            for passage in recorded.iter().filter(|passage| {
                passage.earlier.is_some()
                    && !standing.contains(&passage.id)
                    && !recorded.iter().any(|other| {
                        other.earlier.is_none()
                            && other.assertion_id == passage.assertion_id
                            && overlaps(&other.source, &passage.source)
                    })
            }) {
                let before = &self.drafts[&record.plan.target.revision_id];
                let blocks = record
                    .plan
                    .groups
                    .iter()
                    .filter(|group| group.source_blocks.contains(&passage.source.block_id))
                    .flat_map(|group| &group.target_blocks);
                for id in blocks {
                    let Some(kept) = before
                        .scenes
                        .iter()
                        .flat_map(|scene| &scene.blocks)
                        .find(|block| block.id == *id)
                        .and_then(|block| {
                            let source = before.source_ref(record.plan.target.document_id, block);
                            carry_span(before, &self.head.revision, &source)
                        })
                    else {
                        continue;
                    };
                    let settled = self.links.iter().any(|item| {
                        item.stored.link.assertion.assertion_id == passage.assertion_id
                            && item.earlier.is_none()
                            && item.source.block_id == kept.block_id
                    });
                    if settled || !seen.insert((passage.id, kept.block_id)) {
                        continue;
                    }
                    located.push(Located {
                        side: alignment::Side::Target,
                        block: kept.block_id,
                        reason: Reason {
                            basis: Basis::UnrevisedTranslation { id: passage.id },
                            property_id: Some(passage.property_id),
                            title: names.title(passage.property_id),
                            quote: passage.quote.clone(),
                            before: passage.earlier.clone(),
                            after: Some(passage.current.clone()),
                            reviewed: true,
                            to_check: true,
                        },
                    });
                }
            }
        }
    }

    /// What a previewed change reaches in the pair.
    fn touched(
        &self,
        project: &Project,
        track: &TranslationTrack,
        names: &Names,
        change: &Previewed,
    ) -> Result<Vec<Located>, Error> {
        let mut located: Vec<_> = change
            .passages
            .iter()
            .filter(|(source, _)| source.document_id == self.head.source.document_id)
            .map(|(source, reason)| Located {
                side: alignment::Side::Source,
                block: source.block_id,
                reason: reason.clone(),
            })
            .collect();
        for item in &self.links {
            if let Some((_, values)) = change.facts.get(&item.stored.link.assertion.assertion_id) {
                located.push(self.linked(item, names, values.clone().unzip(), true));
            }
        }
        if !change.named.is_empty() && !self.current.is_empty() {
            self.terms(project, track, change, &mut located)?;
        }
        Ok(located)
    }

    fn terms(
        &self,
        project: &Project,
        track: &TranslationTrack,
        change: &Previewed,
        located: &mut Vec<Located>,
    ) -> Result<(), Error> {
        let frozen = project.chapter_by_id(self.head.source.document_id)?;
        if RevisionBinding::new(frozen.chapter().document_id, frozen.revision()) != self.head.source
        {
            return Err(Error::StalePair);
        }
        let inventory = build_intake(project, track, &frozen)?.term_inventory;
        let titles: HashMap<_, _> = inventory
            .entries
            .iter()
            .filter_map(|term| {
                let definition = &term.definition;
                let decision = definition
                    .naming_decision
                    .as_ref()
                    .map(|link| link.decision_id);
                [definition.entity_id, decision]
                    .into_iter()
                    .flatten()
                    .find_map(|id| change.named.get(&id))
                    .map(|title| (definition.entry_id, title))
            })
            .collect();
        for occurrence in &inventory.occurrences {
            let Recognition::Glossary { entry_ids } = &occurrence.recognition else {
                continue;
            };
            for entry_id in entry_ids {
                if let Some(title) = titles.get(entry_id) {
                    located.push(Located {
                        side: alignment::Side::Source,
                        block: occurrence.source_ref.block_id,
                        reason: Reason {
                            basis: Basis::Term {
                                entry_id: *entry_id,
                            },
                            property_id: None,
                            title: (*title).clone(),
                            quote: occurrence.text.clone(),
                            before: None,
                            after: None,
                            // Several entries can match the same words.
                            reviewed: entry_ids.len() == 1,
                            to_check: true,
                        },
                    });
                }
            }
        }
        Ok(())
    }

    fn report(
        &self,
        project: &Project,
        track: &TranslationTrack,
        file_name: &str,
        located: Vec<Located>,
        chapters: &mut Vec<ChapterImpact>,
    ) -> Result<(), Error> {
        let document_id = self.head.source.document_id;
        if self.current.is_empty() {
            chapters.push(ChapterImpact {
                document_id,
                file_name: file_name.to_owned(),
                state: if self.source_current {
                    ChapterState::Unaligned
                } else {
                    ChapterState::SourceChanged
                },
                alignment: None,
                approvals: Vec::new(),
                groups: Vec::new(),
                unaffected_groups: 0,
                unplaced: located.into_iter().map(|item| item.reason).collect(),
            });
            return Ok(());
        }
        for (sha256, record) in &self.current {
            let pair = alignment::load_pair(project, track, &record.plan)?;
            let source = Passages::new(&pair.source, &pair.source_text, document_id);
            let target = Passages::new(
                &pair.target,
                &pair.target_text,
                record.plan.target.document_id,
            );
            let mut reasons: HashMap<_, Vec<_>> = HashMap::new();
            for item in &located {
                if let Some(id) = group_of(record, item) {
                    reasons.entry(id).or_default().push(item.reason.clone());
                }
            }
            let mut groups = Vec::new();
            for group in &record.plan.groups {
                if let Some(reasons) = reasons.remove(&group.group_id) {
                    groups.push(AffectedGroup {
                        group_id: group.group_id,
                        source: source.collect(&group.source_blocks)?,
                        target: target.collect(&group.target_blocks)?,
                        reasons,
                    });
                }
            }
            chapters.push(ChapterImpact {
                document_id,
                file_name: file_name.to_owned(),
                state: ChapterState::Aligned,
                approvals: pilot::approvals(project, track, sha256)?,
                alignment: Some(sha256.clone()),
                unaffected_groups: record.plan.groups.len() - groups.len(),
                groups,
                unplaced: Vec::new(),
            });
        }
        Ok(())
    }
}
