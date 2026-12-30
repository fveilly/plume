pub mod alignment;
pub mod authoring;
pub mod calibration;
pub mod context;
pub mod drafting;
pub mod facts;
mod lexical;
pub mod pilot;
mod terms;
pub mod workbench;

use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION, SourceRef};
use narrative_project::{
    BlockKind, FrozenChapter, GlossaryError, Project, TrackName, TranslationReference,
    TranslationTrack,
};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};
pub use terms::{Recognition, TermInventory, TermOccurrence};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct Intake {
    pub packet_path: PathBuf,
    pub chapter_packet: ChapterPacket,
}

#[derive(Debug, Serialize)]
pub struct ChapterPacket {
    pub schema_version: u32,
    pub pass: &'static str,
    pub track: Locale,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_name: Option<TrackName>,
    pub source: PacketSource,
    pub target_locale: Locale,
    pub policy_revision: Option<ContentHash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_rules: Option<TrackRules>,
    pub sources_consulted: Vec<ConsultedSource>,
    pub scenes: Vec<SceneMap>,
    pub term_inventory: TermInventory,
    pub blockers: Vec<Blocker>,
}

#[derive(Debug, Serialize)]
pub struct PacketSource {
    pub document_id: Uuid,
    pub revision_id: Uuid,
    pub revision_sha256: ContentHash,
    pub locale: Locale,
    pub status: SourceStatus,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceStatus {
    Unknown,
    Approved,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TrackRules {
    pub schema_version: u32,
    pub source_locale: Locale,
    pub target_locale: Locale,
    pub require_native_review: bool,
    pub allow_provisional_terms: bool,
    pub blocking_decision_priorities: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ConsultedSource {
    pub path: String,
    pub sha256: ContentHash,
}

#[derive(Debug, Serialize)]
pub struct SceneMap {
    pub scene_id: Uuid,
    pub byte_range: ByteRange,
    pub blocks: Vec<Segment>,
}

#[derive(Debug, Serialize)]
pub struct Segment {
    pub kind: BlockKind,
    pub source_ref: SourceRef,
}

#[derive(Debug, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum Blocker {
    UnknownSourceApproval,
    MissingTrackReference {
        kind: TranslationReference,
        path: String,
    },
    EmptyTrackReference {
        kind: TranslationReference,
        path: String,
    },
    InvalidTrackRules {
        path: String,
        detail: String,
    },
    InvalidGlossary {
        path: String,
        detail: String,
    },
    UnstructuredNamingDecisions {
        path: String,
    },
    BlockingTermUnapproved {
        entry_id: Uuid,
    },
    AmbiguousTerm {
        source_ref: SourceRef,
        entry_ids: Vec<Uuid>,
    },
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error("the target locale must differ from the source locale")]
    SameLocale,
}

pub fn intake(
    project: &Project,
    chapter: usize,
    track: impl Into<TranslationTrack>,
) -> Result<Intake, Error> {
    let track = track.into();
    let frozen = project.chapter(chapter)?;
    let chapter_packet = build_intake(project, &track, &frozen)?;
    let packet_path = project.save_translation_packet(&track, &chapter_packet)?;
    Ok(Intake {
        packet_path,
        chapter_packet,
    })
}

/// Compile the intake for an already-frozen chapter without saving an artifact.
pub fn build_intake(
    project: &Project,
    track: &TranslationTrack,
    frozen: &FrozenChapter,
) -> Result<ChapterPacket, Error> {
    let source_locale = &project.config().source_locale;
    if track.target == *source_locale {
        return Err(Error::SameLocale);
    }

    let revision = frozen.revision();
    let document_id = frozen.chapter().document_id;
    let mut sources_consulted = vec![ConsultedSource {
        path: format!(".narrative/snapshots/{}.md", revision.sha256),
        sha256: revision.sha256.clone(),
    }];
    let mut blockers = Vec::new();
    let status = match project.translation_source_approval(frozen)? {
        Some((approval, sha256)) => {
            sources_consulted.push(ConsultedSource {
                path: approval.relative_path(),
                sha256,
            });
            SourceStatus::Approved
        }
        None => {
            blockers.push(Blocker::UnknownSourceApproval);
            SourceStatus::Unknown
        }
    };
    let mut policy_revision = None;
    let mut track_rules = None;
    let mut glossary = Vec::new();
    for kind in [
        TranslationReference::TrackRules,
        TranslationReference::Policy,
        TranslationReference::Style,
        TranslationReference::Glossary,
        TranslationReference::Decisions,
    ] {
        let path = track.reference_path(kind);
        let Some(reference) = project.read_translation_reference(track, kind)? else {
            if matches!(kind, TranslationReference::Decisions) {
                continue;
            }
            if matches!(kind, TranslationReference::Glossary) {
                let legacy = TranslationReference::LegacyGlossary;
                if let Some(text) = project.read_translation_reference(track, legacy)? {
                    sources_consulted.push(ConsultedSource {
                        path: track.reference_path(legacy),
                        sha256: ContentHash::of(text.as_bytes()),
                    });
                }
            }
            blockers.push(Blocker::MissingTrackReference { kind, path });
            continue;
        };
        let sha256 = ContentHash::of(reference.as_bytes());
        sources_consulted.push(ConsultedSource {
            path: path.clone(),
            sha256: sha256.clone(),
        });
        let contents = reference.strip_prefix('\u{feff}').unwrap_or(&reference);
        if contents.trim().is_empty() {
            if !matches!(kind, TranslationReference::Decisions) {
                blockers.push(Blocker::EmptyTrackReference { kind, path });
            }
            continue;
        }
        match kind {
            TranslationReference::TrackRules => {
                match decode_rules(contents, source_locale, &track.target) {
                    Ok(rules) => track_rules = Some(rules),
                    Err(detail) => blockers.push(Blocker::InvalidTrackRules { path, detail }),
                }
            }
            TranslationReference::Policy => policy_revision = Some(sha256),
            TranslationReference::Glossary => {
                match project.inspect_translation_terms(track, contents) {
                    Ok(terms) => glossary = terms,
                    Err(narrative_project::Error::Glossary(GlossaryError::Invalid(detail))) => {
                        blockers.push(Blocker::InvalidGlossary { path, detail });
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            TranslationReference::Decisions => {
                blockers.push(Blocker::UnstructuredNamingDecisions { path })
            }
            TranslationReference::Style | TranslationReference::LegacyGlossary => {}
        }
    }
    let mut decision_sources = HashSet::new();
    for term in &glossary {
        if let Some(approval) = &term.approval {
            sources_consulted.push(ConsultedSource {
                path: approval.path.clone(),
                sha256: approval.sha256.clone(),
            });
        }
        if let Some(source) = term
            .decision
            .as_ref()
            .and_then(|decision| decision.source.as_ref())
            && decision_sources.insert((&source.path, &source.sha256))
        {
            sources_consulted.push(ConsultedSource {
                path: source.path.clone(),
                sha256: source.sha256.clone(),
            });
        }
    }
    let term_inventory = terms::inventory(frozen, glossary, track_rules.as_ref(), &mut blockers);
    Ok(ChapterPacket {
        schema_version: SCHEMA_VERSION,
        pass: "INTAKE",
        track: track.target.clone(),
        track_name: track.name.clone(),
        source: PacketSource {
            document_id,
            revision_id: revision.id,
            revision_sha256: revision.sha256.clone(),
            locale: source_locale.clone(),
            status,
        },
        target_locale: track.target.clone(),
        policy_revision,
        track_rules,
        sources_consulted,
        scenes: revision
            .scenes
            .iter()
            .map(|scene| SceneMap {
                scene_id: scene.id,
                byte_range: scene.byte_range,
                blocks: scene
                    .blocks
                    .iter()
                    .map(|block| Segment {
                        kind: block.kind,
                        source_ref: revision.source_ref(document_id, block),
                    })
                    .collect(),
            })
            .collect(),
        term_inventory,
        blockers,
    })
}

fn decode_rules(contents: &str, source: &Locale, target: &Locale) -> Result<TrackRules, String> {
    let rules: TrackRules = serde_json::from_str(contents).map_err(|error| error.to_string())?;
    if rules.schema_version != SCHEMA_VERSION {
        return Err(format!("expected track schema version {SCHEMA_VERSION}"));
    }
    if rules.source_locale != *source || rules.target_locale != *target {
        return Err(format!("track locale pair must be {source} to {target}"));
    }
    let mut unique = HashSet::new();
    if rules.blocking_decision_priorities.iter().any(|priority| {
        priority.is_empty()
            || priority
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || !unique.insert(priority)
    }) {
        return Err(
            "blocking decision priorities must be distinct, nonempty labels without whitespace"
                .to_owned(),
        );
    }
    Ok(rules)
}
