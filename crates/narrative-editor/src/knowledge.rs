use crate::{
    Editor, Error, Result,
    analysis::{
        self, AddedChange, AddedEvent, AddedTrait, ChangeCorrection, EventCorrection,
        TextCorrection,
    },
    outline::Boundary,
    research, sheet,
    storyline::{self, NewEvent},
};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_index::knowledge::{self, ReferenceResults, Scope, Target};
use narrative_project::{
    Project, RevisionBinding,
    analysis::{PlaceRelation, Refusal},
    canon::{CanonRevision, SceneRef, Visibility},
    knowledge::{
        AssertionRef, Branch, Discovery, Disposition, KnowledgeBindings, LiteraryRelation,
        LiteraryUsage, NarrativeScope, Provenance, ReviewBinding, ReviewStatus, ReviewTarget,
        SourceAnchor, StateQuery, StoreError, TimelineQuery, Value,
    },
    storyline::Place,
    utf16_source_offset,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;
use uuid::Uuid;

const AUTHOR_SCOPE: Scope<'static> = Scope::Author {
    branch: Branch::Main,
    include_history: false,
};

/// A place in the words of a scene that is not where the page says.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceApart {
    place: String,
    page: Uuid,
}

#[derive(Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum KnowledgeRequest {
    NarrativeOverview,
    StoryEvents {
        query: TimelineQuery,
    },
    /// Check the recorded dates, order and delays against each other.
    CheckChronology,
    /// Every event for the visual timeline.
    Storyline,
    /// Shows what a new place for an event would change.
    PreviewEventMove {
        event_id: Uuid,
        place: Option<Place>,
    },
    MoveEvent {
        event_id: Uuid,
        place: Option<Place>,
        approval: ContentHash,
    },
    /// Takes an event back with the changes recorded from its passage.
    RemoveEvent {
        event_id: Uuid,
        revision: CanonRevision,
    },
    /// The author stands behind an event the analysis recorded.
    ConfirmEvent {
        event_id: Uuid,
    },
    /// Takes back one change of an event, as shown on a sheet.
    RemoveChange {
        id: Uuid,
    },
    RestoreChange {
        id: Uuid,
        /// What the removal answered.
        refused: Vec<Refusal>,
    },
    /// Writes what the author corrected on a sheet. Everything is checked first.
    CorrectStory {
        events: Vec<EventCorrection>,
        changes: Vec<ChangeCorrection>,
        #[serde(default)]
        added_events: Vec<AddedEvent>,
        #[serde(default)]
        added_changes: Vec<AddedChange>,
        /// What the author says someone or something is, whatever happens.
        #[serde(default)]
        added_traits: Vec<AddedTrait>,
        /// The parts of the text of a page that the author writes themselves.
        #[serde(default)]
        texts: Vec<TextCorrection>,
        /// Places that are no part of the one they were counted in.
        #[serde(default)]
        elsewhere: Vec<PlaceApart>,
    },
    /// The paragraphs an event of a scene can rest on.
    ScenePassages {
        document_id: Uuid,
        scene_id: Uuid,
    },
    /// The paragraphs passages are in, as they read now.
    PassageTexts {
        sources: Vec<SourceRef>,
    },
    /// What the author says a place in the words of a scene is to the place of a page. None
    /// forgets the answer. Answers with the one before.
    LinkPlace {
        place: String,
        page: Uuid,
        relation: Option<PlaceRelation>,
    },
    /// Suggests who and when for an event about the selected passage.
    DraftEvent {
        saved: RevisionBinding,
        scene_id: Option<Uuid>,
        selection_utf16: ByteRange,
    },
    CreateEvent {
        anchor: SourceAnchor,
        event: NewEvent,
    },
    CharacterState {
        query: StateQuery,
    },
    /// What the recorded story says about one page.
    PageSheet {
        id: Uuid,
        /// Where the reading of the book stops. None reads it all.
        #[serde(default)]
        until: Option<Boundary>,
    },
    /// Every page with what identifies it, and how much the chapters name those shown first.
    BibleOutline {
        /// The chapter the author is in.
        #[serde(default)]
        here: Option<Uuid>,
        #[serde(default)]
        until: Option<Boundary>,
    },
    /// The passages of some chapters that name a page, and the events there that concern it.
    PageMentions {
        id: Uuid,
        chapters: Vec<Uuid>,
        #[serde(default)]
        until: Option<Boundary>,
    },
    /// The written pages that the book has changed since.
    OutdatedTexts,
    /// The main pages without a text, the most present first.
    UnwrittenTexts,
    /// What the bible says with these words, on every page and in every book.
    SearchBible {
        query: String,
    },
    /// The people of a scene, as they are when it opens.
    SceneSheet {
        document_id: Uuid,
        scene_id: Uuid,
    },
    List {
        query: String,
    },
    Fact {
        property_id: Uuid,
    },
    Passage {
        saved: RevisionBinding,
        scene_id: Option<Uuid>,
        selection_utf16: ByteRange,
    },
    AddUsage {
        expected: ContentHash,
        property_id: Uuid,
        assertion: Option<AssertionRef>,
        target: SourceAnchor,
        relation: LiteraryRelation,
        rationale: String,
        reader_visible: bool,
    },
    ReviewUsage {
        binding: ReviewBinding,
        disposition: Disposition,
    },
    /// Propose that an approved fact always said something else.
    CorrectFact {
        expected: ContentHash,
        assertion: AssertionRef,
        value: Value,
        note: String,
    },
    /// Approve or reject a proposed correction.
    ReviewCorrection {
        binding: ReviewBinding,
        disposition: Disposition,
    },
}

#[derive(Serialize)]
struct FactLabel<'a> {
    id: Uuid,
    subject: &'a str,
    predicate: &'a str,
    argument_key: Option<&'a str>,
    /// Passages that still rest on an earlier value.
    outdated: usize,
}

#[derive(Serialize)]
struct AssertionLabel<'a> {
    assertion: AssertionRef,
    value: &'a Value,
    approved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<Proposal<'a>>,
}

/// A correction the author has not decided on, beside the value in force.
#[derive(Serialize)]
struct Proposal<'a> {
    value: &'a Value,
    note: Option<&'a str>,
    binding: ReviewBinding,
}

impl Editor {
    pub fn knowledge(&self, command: KnowledgeRequest) -> Result<Json> {
        let project = self.project().reopen()?;
        if project.config().project_id != self.project_id() {
            return Err(stale());
        }
        match command {
            KnowledgeRequest::NarrativeOverview => narrative_overview(&project),
            KnowledgeRequest::StoryEvents { query } => Ok(serde_json::to_value(
                project.story_events(query, NarrativeScope::Author)?,
            )?),
            KnowledgeRequest::CheckChronology => Ok(serde_json::to_value(
                project.check_chronology(None, None, NarrativeScope::Author)?,
            )?),
            KnowledgeRequest::Storyline => Ok(serde_json::to_value(&*self.storyline()?)?),
            KnowledgeRequest::PreviewEventMove { event_id, place } => Ok(serde_json::to_value(
                project.preview_event_move(event_id, place)?,
            )?),
            KnowledgeRequest::MoveEvent {
                event_id,
                place,
                approval,
            } => {
                project.move_event(event_id, place, &approval, "author")?;
                crate::analysis::confirm(&project, &[event_id])?;
                Ok(serde_json::to_value(&*self.storyline()?)?)
            }
            KnowledgeRequest::RemoveEvent { event_id, revision } => {
                crate::analysis::remove(&project, event_id, &revision)?;
                Ok(serde_json::to_value(&*self.storyline()?)?)
            }
            KnowledgeRequest::ConfirmEvent { event_id } => {
                crate::analysis::confirm(&project, &[event_id])?;
                Ok(serde_json::to_value(&*self.storyline()?)?)
            }
            KnowledgeRequest::RemoveChange { id } => Ok(json!({
                "refused": crate::analysis::remove_change(project, id)?,
            })),
            KnowledgeRequest::RestoreChange { id, refused } => {
                crate::analysis::restore_change(&project, id, &refused)?;
                Ok(Json::Null)
            }
            KnowledgeRequest::CorrectStory {
                events,
                changes,
                added_events,
                added_changes,
                added_traits,
                texts,
                elsewhere,
            } => {
                let mut apart = Vec::new();
                for PlaceApart { place, page } in elsewhere {
                    apart.push((place, project.catalog_entity(page, None)?.metadata.name));
                }
                let places = project.reopen()?;
                // Nothing else is written when the text cannot be.
                analysis::correct_texts(&project, texts)?;
                analysis::correct(
                    project,
                    &events,
                    &changes,
                    added_events,
                    &added_changes,
                    &added_traits,
                )?;
                for (place, page) in apart {
                    analysis::link_place(&places, &place, &page, Some(PlaceRelation::Other))?;
                }
                Ok(Json::Null)
            }
            KnowledgeRequest::ScenePassages {
                document_id,
                scene_id,
            } => Ok(serde_json::to_value(storyline::passages(
                &project,
                document_id,
                scene_id,
            )?)?),
            KnowledgeRequest::OutdatedTexts => {
                Ok(serde_json::to_value(analysis::outdated_texts(&project)?)?)
            }
            KnowledgeRequest::UnwrittenTexts => {
                Ok(serde_json::to_value(analysis::unwritten_texts(&project)?)?)
            }
            KnowledgeRequest::PassageTexts { sources } => Ok(serde_json::to_value(
                storyline::passage_texts(&project, &sources)?,
            )?),
            KnowledgeRequest::LinkPlace {
                place,
                page,
                relation,
            } => {
                let page = project.catalog_entity(page, None)?.metadata.name;
                let before = analysis::link_place(&project, &place, &page, relation)?;
                Ok(json!({ "before": before }))
            }
            KnowledgeRequest::DraftEvent {
                saved,
                scene_id,
                selection_utf16,
            } => {
                let anchor = selection(&project, &saved, scene_id, selection_utf16)?;
                Ok(serde_json::to_value(storyline::draft(&project, anchor)?)?)
            }
            KnowledgeRequest::CreateEvent { anchor, event } => Ok(json!({
                "event_id": storyline::create(&project, anchor.source, event)?,
            })),
            KnowledgeRequest::CharacterState { query } => Ok(serde_json::to_value(
                project.character_state_at(query, NarrativeScope::Author)?,
            )?),
            KnowledgeRequest::PageSheet { id, until } => self.page_sheet(&project, id, until),
            KnowledgeRequest::BibleOutline { here, until } => {
                self.bible_outline(&project, here, until)
            }
            KnowledgeRequest::PageMentions {
                id,
                chapters,
                until,
            } => self.page_mentions(&project, id, &chapters, until),
            KnowledgeRequest::SearchBible { query } => {
                let found = research::find_in_bible(&project, &query);
                Ok(serde_json::to_value(found.map_err(Error::BibleSearch)?)?)
            }
            KnowledgeRequest::SceneSheet {
                document_id,
                scene_id,
            } => Ok(serde_json::to_value(sheet::scene(
                &project,
                document_id,
                scene_id,
            )?)?),
            KnowledgeRequest::List { query } => list_facts(&project, &query),
            KnowledgeRequest::Fact { property_id } => fact(&project, property_id),
            KnowledgeRequest::Passage {
                saved,
                scene_id,
                selection_utf16,
            } => {
                let anchor = selection(&project, &saved, scene_id, selection_utf16)?;
                let results = references(&project, Target::Passage(&anchor.source))?;
                Ok(json!({"anchor": anchor, "references": results}))
            }
            KnowledgeRequest::AddUsage {
                expected,
                property_id,
                assertion,
                target,
                relation,
                rationale,
                reader_visible,
            } => {
                let mut snapshot = project.load_knowledge()?.ok_or_else(stale)?;
                if snapshot.sha256 != expected {
                    return Err(stale());
                }
                let visibility = if reader_visible {
                    let chapter = project.chapter_by_id(target.source.document_id)?;
                    let revision = chapter.revision();
                    let scene = revision
                        .scenes
                        .iter()
                        .find(|scene| {
                            scene
                                .blocks
                                .iter()
                                .any(|block| block.id == target.source.block_id)
                        })
                        .ok_or(Error::KnowledgeSelection)?;
                    Visibility::Disclosed {
                        reader_from: Some(SceneRef {
                            source: RevisionBinding::new(chapter.chapter().document_id, revision),
                            scene_id: scene.id,
                        }),
                        narrator_from: None,
                        characters: Vec::new(),
                    }
                } else {
                    Visibility::AuthorOnly
                };
                let id = Uuid::new_v4();
                snapshot.records.usages.push(LiteraryUsage {
                    id,
                    property_id,
                    assertion,
                    target,
                    relation,
                    discovery: Discovery::Manual,
                    rationale: rationale.trim().to_owned(),
                    story_scope: Default::default(),
                    review_status: ReviewStatus::Pending,
                    visibility,
                    branch: Branch::Main,
                });
                project.save_knowledge_draft(Some(&expected), &snapshot.records)?;
                Ok(json!({"id": id}))
            }
            KnowledgeRequest::ReviewUsage {
                binding,
                disposition,
            } => {
                let ReviewTarget::LiteraryUsage { usage } = &binding.target else {
                    return Err(stale());
                };
                let snapshot = project.load_knowledge()?.ok_or_else(stale)?;
                if !snapshot
                    .records
                    .usages
                    .iter()
                    .any(|record| record.id == usage.id && reviewable(&record.discovery))
                {
                    return Err(stale());
                }
                Ok(serde_json::to_value(project.review_knowledge(
                    &binding,
                    disposition,
                    "author",
                )?)?)
            }
            KnowledgeRequest::CorrectFact {
                expected,
                assertion,
                value,
                note,
            } => Ok(json!({
                "assertion":
                    project.propose_fact_correction(&expected, &assertion, value, &note)?
            })),
            KnowledgeRequest::ReviewCorrection {
                binding,
                disposition,
            } => {
                let ReviewTarget::Assertion { assertion } = &binding.target else {
                    return Err(stale());
                };
                let facts = project.approved_facts()?;
                let proposed = facts
                    .proposal(assertion.assertion_id)
                    .is_some_and(|(_, candidate)| candidate.revision_id == assertion.revision.id);
                if !proposed || disposition == Disposition::Withdrawn {
                    return Err(stale());
                }
                Ok(serde_json::to_value(project.review_knowledge(
                    &binding,
                    disposition,
                    "author",
                )?)?)
            }
        }
    }
}

fn narrative_overview(project: &Project) -> Result<Json> {
    let mut characters: Vec<_> = project
        .catalog_entities(None)?
        .into_iter()
        .filter(|entity| entity.metadata.kind == "character")
        .map(|entity| (entity.metadata.name, entity.id))
        .collect();
    characters.sort();
    let characters: Vec<_> = characters
        .into_iter()
        .map(|(name, id)| json!({"id": id, "name": name}))
        .collect();
    let mut scenes = Vec::new();
    for chapter in project.manifest()?.chapters {
        let Some(revision) = chapter
            .latest()
            .filter(|revision| revision.scene_layout_resolved())
        else {
            continue;
        };
        if project.chapter_file_missing(&chapter.file_name) {
            continue;
        }
        let source = RevisionBinding::new(chapter.document_id, revision);
        for (index, scene) in revision.scenes.iter().enumerate() {
            scenes.push(json!({
                "at": SceneRef { source: source.clone(), scene_id: scene.id },
                "chapter": chapter.file_name, "title": chapter.scene_titles.get(&scene.id), "number": index + 1,
                "byte_range": scene.byte_range,
            }));
        }
    }
    Ok(json!({"characters": characters, "scenes": scenes}))
}

/// The author decides on links they made and on ones a model suggested.
fn reviewable(discovery: &Discovery) -> bool {
    matches!(discovery, Discovery::Manual | Discovery::SemanticCandidate)
}

fn stale() -> Error {
    narrative_project::Error::from(StoreError::StaleHead).into()
}

fn list_facts(project: &Project, query: &str) -> Result<Json> {
    let Some(snapshot) = project.load_knowledge()? else {
        return Ok(json!({"facts": [], "has_more": false}));
    };
    let entities: BTreeMap<_, _> = project
        .catalog_entities(None)?
        .into_iter()
        .map(|entity| (entity.id, entity.metadata.name))
        .collect();
    let retired = project.retired_pages()?;
    let mut outdated: BTreeMap<Uuid, usize> = BTreeMap::new();
    for passage in project.approved_facts()?.outdated() {
        *outdated.entry(passage.property_id).or_default() += 1;
    }
    let query = narrative_project::normalize_catalog_name(query);
    let mut facts: Vec<_> = snapshot
        .records
        .properties
        .iter()
        .filter_map(|property| {
            let subject = entities.get(&retired.now(property.subject_id)?)?;
            let label = format!(
                "{subject} {} {}",
                property.predicate,
                property.argument_key.as_deref().unwrap_or_default()
            );
            narrative_project::normalize_catalog_name(&label)
                .contains(&query)
                .then_some(FactLabel {
                    id: property.id,
                    subject,
                    predicate: &property.predicate,
                    argument_key: property.argument_key.as_deref(),
                    outdated: outdated.get(&property.id).copied().unwrap_or_default(),
                })
        })
        .collect();
    facts.sort_by_key(|fact| (fact.subject, fact.predicate, fact.argument_key, fact.id));
    let has_more = facts.len() > narrative_index::MAX_LIMIT;
    facts.truncate(narrative_index::MAX_LIMIT);
    Ok(json!({"facts": facts, "has_more": has_more}))
}

fn fact(project: &Project, property_id: Uuid) -> Result<Json> {
    let snapshot = project.load_knowledge()?.ok_or_else(stale)?;
    let property = snapshot
        .records
        .properties
        .iter()
        .find(|property| property.id == property_id)
        .ok_or_else(stale)?;
    let subject = project
        .catalog_entity(
            project
                .retired_pages()?
                .now(property.subject_id)
                .unwrap_or(property.subject_id),
            None,
        )?
        .metadata
        .name;
    let results = references(project, Target::Property(property_id))?;
    let current = project.load_knowledge()?.ok_or_else(stale)?;
    if current.sha256 != snapshot.sha256 {
        return Err(stale());
    }
    let facts = project.approved_facts()?;
    let outdated: Vec<_> = facts
        .outdated()
        .into_iter()
        .filter(|passage| passage.property_id == property_id)
        .collect();
    let mut latest = BTreeMap::new();
    for assertion in snapshot
        .records
        .assertions
        .iter()
        .filter(|record| record.property_id == property_id && record.branch == Branch::Main)
    {
        let previous = latest.entry(assertion.id).or_insert(assertion);
        if assertion.revision_number > previous.revision_number {
            *previous = assertion;
        }
    }
    let reviews = project.knowledge_reviews()?;
    let mut bindings = KnowledgeBindings::new(project)?;
    let assertions = latest
        .values()
        .map(|record| {
            // The approved value stays in force; a pending correction shows beside it.
            let pending = facts.proposal(record.id);
            let record = facts.active(record.id).unwrap_or(record);
            let proposal =
                pending
                    .map(|(_, candidate)| {
                        let note = candidate.supports.iter().find_map(|support| {
                            match &support.provenance {
                                Provenance::Manual { note } => Some(note.as_str()),
                                Provenance::Text { .. } => None,
                            }
                        });
                        Ok::<_, Error>(Proposal {
                            value: &candidate.value,
                            note,
                            binding: snapshot
                                .records
                                .assertion_review_binding(candidate.revision_id)?,
                        })
                    })
                    .transpose()?;
            let binding = snapshot
                .records
                .assertion_review_binding(record.revision_id)?;
            let approved = reviews
                .iter()
                .rev()
                .find(|receipt| receipt.binding == binding)
                .is_some_and(|receipt| receipt.disposition == Disposition::Approved)
                && bindings.assertion_support_is_current(record)?;
            let ReviewTarget::Assertion { assertion } = binding.target else {
                return Err(stale());
            };
            Ok(AssertionLabel {
                assertion,
                value: &record.value,
                approved,
                proposal,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let review_bindings = results
        .hits
        .iter()
        .filter(|hit| {
            hit.review_status == ReviewStatus::Pending
                && matches!(
                    hit.kind,
                    knowledge::ReferenceKind::LiteraryUsage {
                        discovery: Discovery::Manual | Discovery::SemanticCandidate,
                        ..
                    }
                )
        })
        .map(|hit| snapshot.records.usage_review_binding(hit.id))
        .collect::<narrative_project::Result<Vec<_>>>()?;
    Ok(json!({
        "label": FactLabel { id: property.id, subject: &subject, predicate: &property.predicate,
            argument_key: property.argument_key.as_deref(), outdated: outdated.len() },
        "expected": snapshot.sha256, "assertions": assertions, "references": results,
        "review_bindings": review_bindings, "outdated": outdated,
    }))
}

fn references(project: &Project, target: Target<'_>) -> Result<ReferenceResults> {
    Ok(knowledge::author_references(
        project,
        target,
        AUTHOR_SCOPE,
        narrative_index::MAX_LIMIT,
    )?)
}

fn selection(
    project: &Project,
    saved: &RevisionBinding,
    scene_id: Option<Uuid>,
    offsets: ByteRange,
) -> Result<SourceAnchor> {
    let chapter = project.chapter_by_id(saved.document_id)?;
    let revision = chapter.revision();
    if RevisionBinding::new(saved.document_id, revision) != *saved || offsets.start >= offsets.end {
        return Err(Error::KnowledgeSelection);
    }
    let text = chapter.source();
    let (view, base) = if let Some(id) = scene_id {
        let scene = revision
            .scenes
            .iter()
            .find(|scene| scene.id == id)
            .ok_or(Error::KnowledgeSelection)?;
        (
            scene
                .byte_range
                .slice(text)
                .ok_or(Error::KnowledgeSelection)?,
            scene.byte_range.start,
        )
    } else {
        (text, 0)
    };
    let start = base + utf16_source_offset(view, offsets.start).ok_or(Error::KnowledgeSelection)?;
    let end = base + utf16_source_offset(view, offsets.end).ok_or(Error::KnowledgeSelection)?;
    let range = ByteRange { start, end };
    let quote = range
        .slice(text)
        .filter(|quote| !quote.trim().is_empty())
        .ok_or(Error::KnowledgeSelection)?;
    let block = revision
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .find(|block| block.byte_range.start <= start && end <= block.byte_range.end)
        .ok_or(Error::KnowledgeSelection)?;
    let mut source = revision.source_ref(saved.document_id, block);
    source.byte_range = range;
    Ok(SourceAnchor {
        source,
        span_sha256: ContentHash::of(quote.as_bytes()),
        quote: quote.into(),
    })
}
