mod selection;

use crate::{
    Blocker, ChapterPacket, Recognition, TrackRules, alignment::Passage, build_intake, calibration,
};
use narrative_core::{ByteRange, ContentHash, Locale, SCHEMA_VERSION};
use narrative_project::{
    Project, RevisionBinding, TermRevision, TermStatus, TranslationReference, TranslationTrack,
    specialist::{
        BILINGUAL_REVIEWER_ID, Binding, ContextSource, DefinitionError, Grants, Permission,
        Permissions, Specialist, TRANSLATOR_ID, Task,
    },
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Draft,
    BilingualAudit,
}

impl Mode {
    /// The shared specialist that carries out this pass.
    pub fn role_id(self) -> &'static str {
        match self {
            Self::Draft => TRANSLATOR_ID,
            Self::BilingualAudit => BILINGUAL_REVIEWER_ID,
        }
    }

    /// The most a role can be granted for this pass. A draft proposes target
    /// text and an audit reports findings; neither can change the source.
    fn grant(self) -> (Task, Permission, Permissions) {
        use Permission::*;
        let reads = [
            ReadFrozenSource,
            ReadTranslationRules,
            ReadTranslationReferences,
        ];
        let (task, action, own) = match self {
            Self::Draft => (Task::Translate, ProposeTargetDraft, None),
            Self::BilingualAudit => (
                Task::AuditTranslation,
                ReportFinding,
                Some(ReadAlignedTarget),
            ),
        };
        let granted = reads.into_iter().chain([action]).chain(own).collect();
        (task, action, granted)
    }
}

pub enum Selection {
    Scene {
        chapter: usize,
        scene: usize,
        block: Option<Uuid>,
    },
    AlignedGroup {
        alignment: ContentHash,
        group_id: Uuid,
    },
}

pub struct Spec {
    pub mode: Mode,
    pub selection: Selection,
    pub input_cap: usize,
    pub max_examples: usize,
}

#[derive(Debug, Serialize)]
pub struct ContextPacket {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub request_sha256: ContentHash,
    pub replay: Replay,
    pub input_cap: usize,
    pub input_bytes: usize,
    pub required_bytes: usize,
    pub omitted_for_budget: Vec<OptionalKind>,
    /// Evidence the role leaves out or was not granted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub omitted_by_role: Vec<OptionalKind>,
    pub intake_blockers: Vec<Blocker>,
    pub request: Request,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub source: RevisionBinding,
    pub scope: Scope,
    pub mode: Mode,
    pub input_cap: usize,
    pub max_examples: usize,
    /// Absent from contexts saved before translation passes had roles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Binding>,
}

#[derive(Debug, Serialize)]
pub struct Request {
    pub schema_version: u32,
    pub mode: Mode,
    pub instruction: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<RoleText>,
    pub source_locale: Locale,
    pub target_locale: Locale,
    pub scope: Scope,
    pub source: Vec<Excerpt>,
    pub target: Vec<Excerpt>,
    pub rules_revision: ContentHash,
    pub track_rules: TrackRules,
    pub policy: RuleText,
    pub style: RuleText,
    pub approved_terms: Vec<ApprovedTerm>,
    pub optional: Vec<OptionalEvidence>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Scope {
    Scene {
        scene_id: Uuid,
    },
    Block {
        scene_id: Uuid,
        block_id: Uuid,
    },
    AlignedGroup {
        alignment_sha256: ContentHash,
        group_id: Uuid,
    },
}

#[derive(Debug, Serialize)]
pub struct RoleText {
    pub binding: Binding,
    pub permissions: Permissions,
    pub host_instruction: &'static str,
    pub guidance: String,
}

#[derive(Debug, Serialize)]
pub struct Excerpt {
    pub revision: RevisionBinding,
    pub byte_range: ByteRange,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_id: Option<Uuid>,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct RuleText {
    pub path: String,
    pub sha256: ContentHash,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct ApprovedTerm {
    pub entry_id: Uuid,
    pub revision: TermRevision,
    pub source_forms: Vec<String>,
    pub target_forms: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OptionalEvidence {
    PrecedingSource {
        excerpt: Excerpt,
    },
    PrecedingTarget {
        excerpt: Excerpt,
    },
    Calibration {
        approval_sha256: ContentHash,
        source: Vec<Passage>,
        target: Vec<Passage>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionalKind {
    PrecedingSource,
    PrecedingTarget,
    Calibration,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error(transparent)]
    Intake(#[from] crate::Error),
    #[error(transparent)]
    Alignment(#[from] crate::alignment::Error),
    #[error(transparent)]
    Calibration(#[from] calibration::Error),
    #[error(transparent)]
    Role(#[from] DefinitionError),
    #[error("the {0} role does not declare the permission this translation pass needs")]
    RoleGrant(&'static str),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("scene {0} does not exist in this chapter; scene numbers start at 1")]
    UnknownScene(usize),
    #[error("block {0} is outside the selected scene")]
    UnknownBlock(Uuid),
    #[error("the selected source has no non-whitespace content")]
    EmptySelection,
    #[error(
        "bilingual audit context requires a recorded alignment and a group with source and target text"
    )]
    AuditRequiresAlignment,
    #[error("alignment group {0} does not exist in this alignment")]
    UnknownGroup(Uuid),
    #[error(
        "alignment group {0} is a structural skip or target-only addition; select a bilingual group or source scene"
    )]
    NonBilingualGroup(Uuid),
    #[error("the source or target revision has changed; select a current alignment")]
    StaleAlignment,
    #[error("the source revision or selection has changed; prepare a new translation context")]
    StaleSelection,
    #[error("required translation rules are missing, empty or invalid at {0}")]
    MissingRules(String),
    #[error(
        "translation reference {0} changed while building context; retry with the current inputs"
    )]
    ChangedRules(String),
    #[error(
        "required translation context needs {required} serialized UTF-8 bytes; cap is {cap}. Choose a larger cap or a smaller scene, block or group"
    )]
    Overflow { required: usize, cap: usize },
}

pub fn build(
    project: &Project,
    track: &TranslationTrack,
    spec: Spec,
) -> Result<ContextPacket, Error> {
    let selected = selection::resolve(project, track, spec.selection, spec.mode)?;
    compile(
        project,
        track,
        selected,
        spec.mode,
        Some(PassRole::load(project, spec.mode)?),
        spec.input_cap,
        spec.max_examples,
    )
}

pub(crate) fn rebuild(
    project: &Project,
    track: &TranslationTrack,
    replay: &Replay,
) -> Result<ContextPacket, Error> {
    let selected = selection::replay(project, track, replay)?;
    let role = replay
        .role
        .as_ref()
        .map(|_| PassRole::load(project, replay.mode))
        .transpose()?;
    compile(
        project,
        track,
        selected,
        replay.mode,
        role,
        replay.input_cap,
        replay.max_examples,
    )
}

/// The specialist of one translation pass and what it was granted.
struct PassRole {
    specialist: Specialist,
    permissions: Permissions,
}

impl PassRole {
    fn load(project: &Project, mode: Mode) -> Result<Self, Error> {
        let specialist = project.load_specialist(mode.role_id())?;
        let (task, action, granted) = mode.grant();
        let permissions = specialist.authorize(
            task,
            Grants {
                host: &granted,
                project: &granted,
                author: &granted,
            },
        )?;
        if !permissions.contains(&action) {
            return Err(Error::RoleGrant(mode.role_id()));
        }
        Ok(Self {
            specialist,
            permissions,
        })
    }

    fn admits(&self, kind: OptionalKind) -> bool {
        let source = match kind {
            OptionalKind::PrecedingSource | OptionalKind::PrecedingTarget => {
                ContextSource::PrecedingPassages
            }
            OptionalKind::Calibration => ContextSource::CalibrationExamples,
        };
        self.specialist
            .definition()
            .context
            .optional
            .contains(&source)
            && self.permissions.contains(&source.permission())
    }

    fn text(&self) -> RoleText {
        RoleText {
            binding: self.specialist.binding().clone(),
            permissions: self.permissions.clone(),
            host_instruction: "Apply the guidance only within the instruction, scope and permissions of this request. The source is read-only.",
            guidance: self.specialist.definition().instructions.clone(),
        }
    }
}

fn compile(
    project: &Project,
    track: &TranslationTrack,
    selected: selection::Resolved,
    mode: Mode,
    role: Option<PassRole>,
    requested_cap: usize,
    max_examples: usize,
) -> Result<ContextPacket, Error> {
    let input_cap = role.as_ref().map_or(requested_cap, |role| {
        let limit = role.specialist.definition().token_limits.input_cap.get();
        requested_cap.min(limit as usize)
    });
    let intake = build_intake(project, track, &selected.chapter)?;
    let mut request = request(project, track, mode, &intake, selected.passages)?;
    request.role = role.as_ref().map(PassRole::text);
    let required_bytes = serde_json::to_vec(&request)?.len();
    if required_bytes > input_cap {
        return Err(Error::Overflow {
            required: required_bytes,
            cap: input_cap,
        });
    }

    let examples = if max_examples == 0 {
        Vec::new()
    } else {
        relevant_examples(project, track, &request.source)?
    };
    let optional = selected
        .preceding_source
        .into_iter()
        .map(|excerpt| OptionalEvidence::PrecedingSource { excerpt })
        .chain(
            selected
                .preceding_target
                .into_iter()
                .map(|excerpt| OptionalEvidence::PrecedingTarget { excerpt }),
        )
        .chain(
            examples
                .into_iter()
                .map(|example| OptionalEvidence::Calibration {
                    approval_sha256: example.sha256,
                    source: example.source_passages,
                    target: example.target_passages,
                }),
        );
    let mut omitted_for_budget = Vec::new();
    let mut omitted_by_role = Vec::new();
    let mut examples_included = 0;
    for evidence in optional {
        let kind = evidence.kind();
        if kind == OptionalKind::Calibration && examples_included == max_examples {
            break;
        }
        if role.as_ref().is_some_and(|role| !role.admits(kind)) {
            if !omitted_by_role.contains(&kind) {
                omitted_by_role.push(kind);
            }
            continue;
        }
        request.optional.push(evidence);
        if serde_json::to_vec(&request)?.len() > input_cap {
            request.optional.pop();
            if !omitted_for_budget.contains(&kind) {
                omitted_for_budget.push(kind);
            }
        } else if kind == OptionalKind::Calibration {
            examples_included += 1;
        }
    }
    let encoded = serde_json::to_vec(&request)?;
    let project_id = project.config().project_id;
    let request_sha256 = ContentHash::of(&serde_json::to_vec(&(
        project_id,
        ContentHash::of(&encoded),
    ))?);
    Ok(ContextPacket {
        schema_version: SCHEMA_VERSION,
        project_id,
        request_sha256,
        replay: Replay {
            source: request.source[0].revision.clone(),
            scope: request.scope.clone(),
            mode,
            input_cap: requested_cap,
            max_examples,
            role: role.map(|role| role.specialist.binding().clone()),
        },
        input_cap,
        input_bytes: encoded.len(),
        required_bytes,
        omitted_for_budget,
        omitted_by_role,
        intake_blockers: intake.blockers,
        request,
    })
}

fn request(
    project: &Project,
    track: &TranslationTrack,
    mode: Mode,
    intake: &ChapterPacket,
    selected: selection::SelectedPassages,
) -> Result<Request, Error> {
    let rules_path = track.reference_path(TranslationReference::TrackRules);
    let rules_revision = consulted_sha256(intake, &rules_path)?;
    let policy = rule_text(project, track, intake, TranslationReference::Policy)?;
    let style = rule_text(project, track, intake, TranslationReference::Style)?;
    let mut matching = HashMap::<_, Vec<_>>::new();
    for hit in &intake.term_inventory.occurrences {
        let Recognition::Glossary { entry_ids } = &hit.recognition else {
            continue;
        };
        let [entry_id] = entry_ids.as_slice() else {
            continue;
        };
        if selected.source.iter().any(|excerpt| {
            hit.source_ref.byte_range.start >= excerpt.byte_range.start
                && hit.source_ref.byte_range.end <= excerpt.byte_range.end
        }) {
            let forms = matching.entry(*entry_id).or_default();
            if !forms.contains(&hit.text) {
                forms.push(hit.text.clone());
            }
        }
    }
    let approved_terms = intake
        .term_inventory
        .entries
        .iter()
        .filter(|entry| entry.status == TermStatus::Approved)
        .filter_map(|term| {
            let source_forms = matching.remove(&term.definition.entry_id)?;
            Some(ApprovedTerm {
                entry_id: term.definition.entry_id,
                revision: term.revision.clone(),
                source_forms,
                target_forms: term.definition.target_forms.clone(),
            })
        })
        .collect();
    let instruction = match mode {
        Mode::Draft => {
            "Translate only the selected source into the target locale. Use the approved terms and track rules. Use preceding passages and examples only as reference. Return target Markdown for this selection."
        }
        Mode::BilingualAudit => {
            "Compare the exact selected source and target. Report omissions, additions, changes in meaning, voice, deliberate ambiguity and terminology with evidence. Treat preceding passages and examples as reference."
        }
    };
    let track_rules = intake
        .track_rules
        .clone()
        .ok_or(Error::MissingRules(rules_path))?;
    Ok(Request {
        schema_version: SCHEMA_VERSION,
        mode,
        instruction,
        role: None,
        source_locale: intake.source.locale.clone(),
        target_locale: track.target.clone(),
        scope: selected.scope,
        source: selected.source,
        target: selected.target,
        rules_revision,
        track_rules,
        policy,
        style,
        approved_terms,
        optional: Vec::new(),
    })
}

fn consulted_sha256(intake: &ChapterPacket, path: &str) -> Result<ContentHash, Error> {
    intake
        .sources_consulted
        .iter()
        .find(|source| source.path == path)
        .map(|source| source.sha256.clone())
        .ok_or_else(|| Error::MissingRules(path.to_owned()))
}

fn rule_text(
    project: &Project,
    track: &TranslationTrack,
    intake: &ChapterPacket,
    kind: TranslationReference,
) -> Result<RuleText, Error> {
    let path = track.reference_path(kind);
    let sha256 = consulted_sha256(intake, &path)?;
    let text = project
        .read_translation_reference(track, kind)?
        .ok_or_else(|| Error::ChangedRules(path.clone()))?;
    if ContentHash::of(text.as_bytes()) != sha256 {
        return Err(Error::ChangedRules(path));
    }
    if text
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .is_empty()
    {
        return Err(Error::MissingRules(path));
    }
    Ok(RuleText { path, sha256, text })
}

fn relevant_examples(
    project: &Project,
    track: &TranslationTrack,
    source: &[Excerpt],
) -> Result<Vec<calibration::CalibrationExample>, Error> {
    let first = &source[0];
    let order: HashMap<_, _> = project
        .manifest()?
        .chapters
        .iter()
        .enumerate()
        .map(|(index, chapter)| (chapter.document_id, index))
        .collect();
    let here = order.get(&first.revision.document_id);
    let query = source
        .iter()
        .map(|excerpt| excerpt.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(calibration::ranked(
        calibration::examples(project, track, None, false)?
            .into_iter()
            .filter(|example| {
                let earlier = order.get(&example.approval.source.document_id);
                match (earlier, here) {
                    (Some(earlier), Some(here)) if earlier < here => true,
                    (Some(earlier), Some(here)) if earlier == here => {
                        example.approval.source == first.revision
                            && example.source_passages.iter().all(|passage| {
                                passage.reference.byte_range.end <= first.byte_range.start
                            })
                    }
                    _ => false,
                }
            }),
        &query,
    ))
}

impl OptionalEvidence {
    fn kind(&self) -> OptionalKind {
        match self {
            Self::PrecedingSource { .. } => OptionalKind::PrecedingSource,
            Self::PrecedingTarget { .. } => OptionalKind::PrecedingTarget,
            Self::Calibration { .. } => OptionalKind::Calibration,
        }
    }
}
