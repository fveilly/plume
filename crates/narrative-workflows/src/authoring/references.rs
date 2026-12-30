use super::{Error, Result};
use narrative_core::ContentHash;
use narrative_project::{
    CatalogRevision, DecisionRevision, DecisionStatus, DecisionVisibility, EditorialRules,
    NameResolution, Project, RevisionBinding, authoring::ReadScope, canon::SceneRef,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reference {
    Selection {
        sha256: ContentHash,
    },
    Scene {
        scene: SceneRef,
    },
    Style {
        sha256: ContentHash,
    },
    Decision {
        id: Uuid,
        revision: DecisionRevision,
    },
    Entity {
        id: Uuid,
        revision: CatalogRevision,
        surface: String,
    },
}

#[derive(Debug, Serialize)]
pub struct Projection {
    pub reference: String,
    pub text: String,
}

pub(super) fn resolve(
    project: &Project,
    token: &str,
    scope: &ReadScope,
    target: &SceneRef,
    selection_read: &ContentHash,
) -> Result<Reference> {
    let unavailable = || Error::ReferenceUnavailable(token.to_owned());
    match token {
        "@selection" => Ok(Reference::Selection {
            sha256: selection_read.clone(),
        }),
        "@scene" if scope.scenes.contains(target) => Ok(Reference::Scene {
            scene: target.clone(),
        }),
        "@style" => {
            let style = project
                .editorial_rules(EditorialRules::Style)?
                .ok_or_else(unavailable)?;
            Ok(Reference::Style {
                sha256: ContentHash::of(style.as_bytes()),
            })
        }
        _ => {
            let (kind, label) = token.split_once(':').ok_or_else(unavailable)?;
            match kind {
                "@decision" => {
                    let id = label.parse().map_err(|_| unavailable())?;
                    let decision = current_decision(project, scope, id, token)?;
                    Ok(Reference::Decision {
                        id,
                        revision: decision.version.revision,
                    })
                }
                "@character" | "@location" | "@character-id" | "@location-id" => {
                    let id = if kind.ends_with("-id") {
                        label.parse().map_err(|_| unavailable())?
                    } else {
                        match project.catalog_resolve(label, None)? {
                            NameResolution::Unique { entity_id } => entity_id,
                            NameResolution::Missing => return Err(unavailable()),
                            NameResolution::Ambiguous { entity_ids } => {
                                return Err(Error::AmbiguousReference {
                                    token: token.to_owned(),
                                    entity_ids,
                                });
                            }
                        }
                    };
                    let entity = project.catalog_entity(id, None)?;
                    if entity.metadata.kind != kind.trim_start_matches('@').trim_end_matches("-id")
                    {
                        return Err(unavailable());
                    }
                    // Catalog bodies and other names can contain unrevealed identity.
                    Ok(Reference::Entity {
                        id,
                        revision: entity.revision,
                        surface: label.to_owned(),
                    })
                }
                _ => Err(unavailable()),
            }
        }
    }
}

pub(super) fn project_reference(
    project: &Project,
    token: &str,
    reference: &Reference,
    scope: &ReadScope,
    selection_read: &ContentHash,
) -> Result<Option<Projection>> {
    let unavailable = || Error::ReferenceUnavailable(token.to_owned());
    let text = match reference {
        Reference::Selection { sha256 } if sha256 == selection_read => return Ok(None),
        Reference::Scene { scene } if scope.scenes.contains(scene) => return Ok(None),
        Reference::Style { sha256 } => project
            .editorial_rules(EditorialRules::Style)?
            .filter(|text| ContentHash::of(text.as_bytes()) == *sha256)
            .ok_or_else(unavailable)?,
        Reference::Decision { id, revision } => {
            let decision = current_decision(project, scope, *id, token)?;
            if decision.version.revision != *revision {
                return Err(unavailable());
            }
            decision.definition.decision
        }
        Reference::Entity {
            id,
            revision,
            surface,
        } => {
            if project.catalog_entity(*id, None)?.revision != *revision {
                return Err(unavailable());
            }
            surface.clone()
        }
        _ => return Err(unavailable()),
    };
    Ok(Some(Projection {
        reference: token.to_owned(),
        text,
    }))
}

fn current_decision(
    project: &Project,
    scope: &ReadScope,
    id: Uuid,
    token: &str,
) -> Result<narrative_project::Decision> {
    let unavailable = || Error::ReferenceUnavailable(token.to_owned());
    let active = project
        .decisions(false)?
        .into_iter()
        .find(|decision| decision.id == id)
        .and_then(|decision| decision.active_revision)
        .ok_or_else(unavailable)?;
    let decision = project.decision(id, Some(active.id))?;
    if decision.status != DecisionStatus::Approved
        || decision.summary.active_revision.as_ref() != Some(&active)
        || decision.definition.visibility != DecisionVisibility::ReaderVisible
    {
        return Err(unavailable());
    }
    for evidence in &decision.definition.evidence {
        let binding = RevisionBinding {
            document_id: evidence.document_id,
            revision_id: evidence.revision_id,
            sha256: evidence.revision_sha256.clone(),
        };
        let chapter = project.chapter_by_id(evidence.document_id)?;
        let authorized = scope
            .scenes
            .iter()
            .filter(|scene| scene.source == binding)
            .any(|granted| {
                chapter
                    .revision()
                    .scenes
                    .iter()
                    .find(|scene| scene.id == granted.scene_id)
                    .is_some_and(|scene| {
                        scene.blocks.iter().any(|block| {
                            block.id == evidence.block_id
                                && block.byte_range.start <= evidence.byte_range.start
                                && block.byte_range.end >= evidence.byte_range.end
                        })
                    })
            });
        if !authorized {
            return Err(unavailable());
        }
    }
    Ok(decision)
}
