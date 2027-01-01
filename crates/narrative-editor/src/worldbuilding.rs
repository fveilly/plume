use crate::{Editor, Error, Result, markdown_preview::image_source};
use base64::{Engine, engine::general_purpose::STANDARD};
use narrative_project::{
    CandidateStatus, CatalogError, CatalogRevision, DecisionDependency, DecisionRevision,
    DecisionStatus, ImageEdit, ImageSource, bible_view::BibleViewChange, normalize_catalog_name,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

const LOCAL_AUTHOR: &str = "author";

#[derive(Debug, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum WorldbuildingRequest {
    ListEntities {
        query: Option<String>,
    },
    Entity {
        id: Uuid,
        revision: Option<Uuid>,
    },
    WikiPage {
        id: Uuid,
        revision: Option<Uuid>,
    },
    ProposeWikiPage {
        name: String,
        kind: String,
        body: String,
        base: Option<EntityBase>,
    },
    /// Takes a page out of the Story Bible, or gives all it has to another one.
    RetirePage {
        id: Uuid,
        expected: CatalogRevision,
        into: Option<Uuid>,
    },
    RestorePage {
        id: Uuid,
    },
    ListRetiredPages,
    /// What the author puts first, their favourites and their own categories. No page changes.
    ArrangeBible {
        changes: Vec<BibleViewChange>,
    },
    /// The images of a page, without their bytes.
    PageImages {
        id: Uuid,
    },
    /// One image, ready to be shown.
    PageImage {
        file: String,
    },
    /// Leaves a page with these images. `shown` are the files the author saw on it.
    SetPageImages {
        id: Uuid,
        shown: Vec<String>,
        images: Vec<ImageInput>,
    },
    ListCandidates,
    Candidate {
        id: Uuid,
        revision: Option<Uuid>,
    },
    ProposeEntity {
        base: Option<EntityBase>,
    },
    ReviseCandidate {
        id: Uuid,
        expected: CatalogRevision,
    },
    ReviewCandidate {
        id: Uuid,
        expected: CatalogRevision,
        disposition: CandidateDisposition,
    },
    ListDecisions,
    Decision {
        id: Uuid,
        revision: Option<Uuid>,
    },
    ProposeDecision,
    ReopenDecision {
        id: Uuid,
        expected: DecisionRevision,
    },
    ReviseDecision {
        id: Uuid,
        expected: DecisionRevision,
    },
    ReviewDecision {
        id: Uuid,
        expected: DecisionRevision,
        disposition: DecisionDisposition,
    },
    Impact {
        id: Uuid,
        expected: DecisionRevision,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityBase {
    id: Uuid,
    revision: CatalogRevision,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageInput {
    image: ImageData,
    caption: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ImageData {
    /// One the page shows already.
    File(String),
    /// The bytes of a new one, in base64.
    Data(String),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateDisposition {
    Approve,
    Defer,
    Reject,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionDisposition {
    Approve,
    Provisional,
    Reject,
}

impl ImageInput {
    fn edit(self) -> Result<ImageEdit> {
        let image = match self.image {
            ImageData::File(file) => ImageSource::Kept(file),
            ImageData::Data(data) => {
                let bytes = STANDARD.decode(data);
                let invalid = |_| narrative_project::Error::from(CatalogError::InvalidImage);
                ImageSource::New(bytes.map_err(invalid)?)
            }
        };
        Ok(ImageEdit {
            image,
            caption: self.caption,
        })
    }
}

pub enum WorldbuildingSource {
    EntityMarkdown,
    DecisionJson,
}

impl WorldbuildingRequest {
    pub fn source(&self) -> Option<WorldbuildingSource> {
        match self {
            Self::ProposeEntity { .. } | Self::ReviseCandidate { .. } => {
                Some(WorldbuildingSource::EntityMarkdown)
            }
            Self::ProposeDecision | Self::ReviseDecision { .. } => {
                Some(WorldbuildingSource::DecisionJson)
            }
            _ => None,
        }
    }
}

#[derive(Serialize)]
struct EntityRow {
    id: Uuid,
    name: String,
    kind: String,
}

#[derive(Serialize)]
struct RetiredRow {
    #[serde(flatten)]
    entry: EntityRow,
    /// The name of the page it joined.
    joined: Option<String>,
}

#[derive(Serialize)]
struct CandidateRow {
    #[serde(flatten)]
    entry: EntityRow,
    status: CandidateStatus,
}

#[derive(Serialize)]
struct DecisionRow {
    id: Uuid,
    /// The pages it depends on.
    entities: Vec<Uuid>,
    decision: String,
    status: DecisionStatus,
    candidate_open: bool,
}

impl Editor {
    pub fn worldbuilding(
        &self,
        operation: WorldbuildingRequest,
        source: Option<&Path>,
    ) -> Result<serde_json::Value> {
        let project = self.project().reopen()?;
        let source = || source.ok_or(Error::MissingWorldbuildingSource);
        let retired = project.retired_pages()?;
        match operation {
            WorldbuildingRequest::ListEntities { query } => output(
                project
                    .catalog_entities(query.as_deref())?
                    .into_iter()
                    .map(|entity| EntityRow {
                        id: entity.id,
                        name: entity.metadata.name,
                        kind: entity.metadata.kind,
                    })
                    .collect::<Vec<_>>(),
            ),
            WorldbuildingRequest::Entity { id, revision } => {
                output(project.catalog_entity(id, revision)?)
            }
            WorldbuildingRequest::WikiPage { id, revision } => {
                output(self.wiki_page(id, revision)?)
            }
            WorldbuildingRequest::ProposeWikiPage {
                name,
                kind,
                body,
                base,
            } => output(project.propose_wiki_page(
                name,
                kind,
                &body,
                base.map(|base| (base.id, base.revision)),
            )?),
            WorldbuildingRequest::RetirePage { id, expected, into } => {
                output(project.retire_entity(id, &expected, into)?)
            }
            WorldbuildingRequest::RestorePage { id } => output(project.restore_entity(id)?),
            WorldbuildingRequest::ListRetiredPages => {
                let entities = project.catalog_entities(None)?;
                let name = |id: Uuid| {
                    let page = entities.iter().find(|page| page.id == id);
                    page.map(|page| page.metadata.name.clone())
                        .or_else(|| Some(retired.get(id)?.name.clone()))
                };
                let mut rows: Vec<_> = retired
                    .iter()
                    .map(|page| RetiredRow {
                        entry: EntityRow {
                            id: page.id,
                            name: page.name.clone(),
                            kind: page.kind.clone(),
                        },
                        joined: page.joined.and_then(name),
                    })
                    .collect();
                rows.sort_by_cached_key(|row| normalize_catalog_name(&row.entry.name));
                output(rows)
            }
            WorldbuildingRequest::ArrangeBible { changes } => {
                output(project.arrange_bible(changes)?)
            }
            WorldbuildingRequest::PageImages { id } => output(project.page_images(id)?),
            WorldbuildingRequest::PageImage { file } => output(
                project
                    .page_image(&file)?
                    .and_then(|bytes| image_source(&bytes)),
            ),
            WorldbuildingRequest::SetPageImages { id, shown, images } => {
                let images = images
                    .into_iter()
                    .map(ImageInput::edit)
                    .collect::<Result<_>>()?;
                output(project.set_page_images(id, &shown, images)?)
            }
            WorldbuildingRequest::ListCandidates => output(
                project
                    .catalog_candidates()?
                    .into_iter()
                    // A proposal for a page that is gone waits until the page is back.
                    .filter(|candidate| retired.get(candidate.entity_id).is_none())
                    .map(|candidate| CandidateRow {
                        entry: EntityRow {
                            id: candidate.id,
                            name: candidate.metadata.name,
                            kind: candidate.metadata.kind,
                        },
                        status: candidate.status,
                    })
                    .collect::<Vec<_>>(),
            ),
            WorldbuildingRequest::Candidate { id, revision } => {
                output(project.catalog_candidate(id, revision)?)
            }
            WorldbuildingRequest::ProposeEntity { base } => output(
                project.propose_entity(source()?, base.map(|base| (base.id, base.revision)))?,
            ),
            WorldbuildingRequest::ReviseCandidate { id, expected } => {
                output(project.revise_entity_candidate(id, &expected, source()?)?)
            }
            WorldbuildingRequest::ReviewCandidate {
                id,
                expected,
                disposition,
            } => match disposition {
                CandidateDisposition::Approve => {
                    project.approve_entity_candidate(id, &expected)?;
                    output(project.catalog_candidate(id, None)?)
                }
                CandidateDisposition::Defer => {
                    output(project.defer_entity_candidate(id, &expected)?)
                }
                CandidateDisposition::Reject => {
                    output(project.reject_entity_candidate(id, &expected)?)
                }
            },
            WorldbuildingRequest::ListDecisions => output(
                project
                    .decision_entries()?
                    .into_iter()
                    .map(|decision| DecisionRow {
                        id: decision.summary.id,
                        entities: decision
                            .definition
                            .dependencies
                            .iter()
                            .filter_map(|dependency| match dependency {
                                DecisionDependency::Entity { entity_id, .. } => {
                                    retired.now(*entity_id)
                                }
                                DecisionDependency::Decision { .. } => None,
                            })
                            .collect(),
                        decision: decision.definition.decision,
                        status: decision.status,
                        candidate_open: decision.summary.candidate_revision.is_some(),
                    })
                    .collect::<Vec<_>>(),
            ),
            WorldbuildingRequest::Decision { id, revision } => {
                output(project.decision(id, revision)?)
            }
            WorldbuildingRequest::ProposeDecision => {
                output(project.propose_decision(source()?, None, LOCAL_AUTHOR)?)
            }
            WorldbuildingRequest::ReopenDecision { id, expected } => {
                output(project.reopen_decision(id, &expected, LOCAL_AUTHOR)?)
            }
            WorldbuildingRequest::ReviseDecision { id, expected } => {
                output(project.revise_decision(id, &expected, source()?, LOCAL_AUTHOR)?)
            }
            WorldbuildingRequest::ReviewDecision {
                id,
                expected,
                disposition,
            } => output(match disposition {
                DecisionDisposition::Approve => {
                    project.approve_decision(id, &expected, LOCAL_AUTHOR)?
                }
                DecisionDisposition::Provisional => {
                    project.mark_decision_provisional(id, &expected, LOCAL_AUTHOR)?
                }
                DecisionDisposition::Reject => {
                    project.reject_decision(id, &expected, LOCAL_AUTHOR)?
                }
            }),
            WorldbuildingRequest::Impact { id, expected } => {
                output(project.preview_decision_impact(id, &expected)?)
            }
        }
    }
}

fn output(value: impl Serialize) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(value)?)
}
