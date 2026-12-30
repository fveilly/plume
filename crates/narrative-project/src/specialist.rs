//! Portable specialist definitions. Instructions are content for a review, not a grant.

use crate::{Project, artifact::FormatVersion, storage};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fs, io, num::NonZeroU32};
use thiserror::Error;

const MAX_DEFINITION_BYTES: usize = 64 * 1024;
const MAX_ID_BYTES: usize = 96;
pub const LOCAL_STYLIST_ID: &str = "editorial.local_stylist";
const PRESETS: [(&str, &[u8]); 5] = [
    (
        "editorial.literary_editor",
        include_bytes!("specialist/literary-editor.json"),
    ),
    (
        "editorial.stylist",
        include_bytes!("specialist/stylist.json"),
    ),
    (
        "editorial.character_specialist",
        include_bytes!("specialist/character-specialist.json"),
    ),
    (
        "editorial.worldbuilding_specialist",
        include_bytes!("specialist/worldbuilding-specialist.json"),
    ),
    (
        "editorial.beta_reader",
        include_bytes!("specialist/beta-reader.json"),
    ),
];
pub const TRANSLATOR_ID: &str = "translation.translator";
pub const BILINGUAL_REVIEWER_ID: &str = "translation.bilingual_reviewer";
/// Roles of the translation workflow. They read a frozen source and its
/// target, never the manuscript under review, so councils cannot select them.
const TRANSLATION_ROLES: [(&str, Task, &[u8]); 2] = [
    (
        TRANSLATOR_ID,
        Task::Translate,
        include_bytes!("specialist/translator.json"),
    ),
    (
        BILINGUAL_REVIEWER_ID,
        Task::AuditTranslation,
        include_bytes!("specialist/bilingual-reviewer.json"),
    ),
];

#[derive(Debug, Error)]
pub enum DefinitionError {
    #[error(transparent)]
    Project(#[from] crate::Error),
    #[error("specialist definition exceeds {MAX_DEFINITION_BYTES} bytes")]
    TooLarge,
    #[error("invalid specialist definition: {0}")]
    InvalidJson(#[from] serde_json::Error),
    #[error("use a dotted specialist identifier with lowercase ASCII segments")]
    InvalidId,
    #[error("the specialist identifier does not match the project-local file name")]
    MismatchedId,
    #[error("a specialist needs a name, instructions, and at least one supported task")]
    Incomplete,
    #[error("a specialist cannot include a context source in more than one context list")]
    ConflictingContext,
    #[error("a specialist that reviews prose must require the exact reviewed scope")]
    MissingReviewScope,
    #[error("a required context source must have its permission declared by the role: {0:?}")]
    UndeclaredContext(ContextSource),
    #[error(
        "a translation role supports one translation task, reads as the author and requires exactly that task's frozen evidence; other roles cannot read translation evidence"
    )]
    TranslationScope,
    #[error("the specialist does not support {0:?}")]
    UnsupportedTask(Task),
    #[error("required specialist context is outside the effective grant: {0:?}")]
    UnauthorizedContext(ContextSource),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub id: String,
    pub version: NonZeroU32,
    pub sha256: ContentHash,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Consult,
    ReviewSelection,
    ReviewScene,
    ReviewChapter,
    ReviewBook,
    Translate,
    AuditTranslation,
}

impl Task {
    /// The evidence a translation task always sends, or `None` for a task on
    /// the manuscript.
    fn translation_evidence(self) -> Option<&'static [ContextSource]> {
        use ContextSource::*;
        match self {
            Self::Translate => Some(&[FrozenSource, TranslationRules, ApprovedTerminology]),
            Self::AuditTranslation => Some(&[
                FrozenSource,
                AlignedTarget,
                TranslationRules,
                ApprovedTerminology,
            ]),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Accept,
    Intentional,
    Dismiss,
    Defer,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    ReadAuthorizedScope,
    ReadStyle,
    ReadApprovedIntent,
    ReadAuthorizedProseContext,
    ReportFinding,
    /// Propose a change to the manuscript.
    ProposePatch,
    ReadFrozenSource,
    ReadAlignedTarget,
    ReadTranslationRules,
    ReadTranslationReferences,
    /// Propose text for a translation target. It never reaches the source.
    ProposeTargetDraft,
}

pub type Permissions = BTreeSet<Permission>;

/// Grants originate with the host, project policy and author, independently of the role bytes.
pub struct Grants<'a> {
    pub host: &'a Permissions,
    pub project: &'a Permissions,
    pub author: &'a Permissions,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextSource {
    ExactScope,
    ApplicableStyle,
    ApprovedEditorialIntent,
    VoiceExamples,
    NeighborBlocks,
    FrozenSource,
    AlignedTarget,
    TranslationRules,
    ApprovedTerminology,
    PrecedingPassages,
    CalibrationExamples,
}

impl ContextSource {
    pub fn permission(self) -> Permission {
        match self {
            Self::ExactScope => Permission::ReadAuthorizedScope,
            Self::ApplicableStyle => Permission::ReadStyle,
            Self::ApprovedEditorialIntent => Permission::ReadApprovedIntent,
            Self::VoiceExamples | Self::NeighborBlocks => Permission::ReadAuthorizedProseContext,
            Self::FrozenSource => Permission::ReadFrozenSource,
            Self::AlignedTarget => Permission::ReadAlignedTarget,
            Self::TranslationRules | Self::ApprovedTerminology => Permission::ReadTranslationRules,
            Self::PrecedingPassages | Self::CalibrationExamples => {
                Permission::ReadTranslationReferences
            }
        }
    }

    fn translation(self) -> bool {
        matches!(
            self.permission(),
            Permission::ReadFrozenSource
                | Permission::ReadAlignedTarget
                | Permission::ReadTranslationRules
                | Permission::ReadTranslationReferences
        )
    }
}

/// Whose knowledge a role reads with. A reader knows only the reviewed text
/// and what is marked visible to readers by then.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Audience {
    #[default]
    Author,
    Reader,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    #[serde(default)]
    pub audience: Audience,
    pub required: BTreeSet<ContextSource>,
    #[serde(default)]
    pub optional: BTreeSet<ContextSource>,
    #[serde(default)]
    pub excluded: BTreeSet<ContextSource>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TokenLimits {
    pub input_cap: NonZeroU32,
    pub output_cap: NonZeroU32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub schema_version: FormatVersion<1>,
    pub id: String,
    pub version: NonZeroU32,
    pub name: String,
    pub instructions: String,
    pub supported_tasks: BTreeSet<Task>,
    pub context: Context,
    pub permissions: Permissions,
    pub token_limits: TokenLimits,
}

/// A checked declaration pinned to the original bytes, including its instructions.
#[derive(Debug)]
pub struct Specialist {
    binding: Binding,
    definition: Definition,
}

#[derive(Debug, Serialize)]
pub struct Catalog {
    /// Roles that read the manuscript, alone or in a council.
    pub roles: Vec<CatalogRole>,
    /// Roles the translation workflow uses for its own passes.
    pub translation_roles: Vec<CatalogRole>,
    pub unavailable: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct CatalogRole {
    pub binding: Binding,
    pub name: String,
    pub project_local: bool,
    pub tasks: BTreeSet<Task>,
}

impl Specialist {
    pub fn parse(bytes: &[u8]) -> Result<Self, DefinitionError> {
        if bytes.len() > MAX_DEFINITION_BYTES {
            return Err(DefinitionError::TooLarge);
        }
        let definition: Definition = serde_json::from_slice(bytes)?;
        if !valid_id(&definition.id) {
            return Err(DefinitionError::InvalidId);
        }
        if definition.name.trim().is_empty()
            || definition.name.chars().any(char::is_control)
            || definition.instructions.trim().is_empty()
            || definition.supported_tasks.is_empty()
        {
            return Err(DefinitionError::Incomplete);
        }
        let Context {
            audience,
            required,
            optional,
            excluded,
        } = &definition.context;
        if !required.is_disjoint(optional)
            || !required.is_disjoint(excluded)
            || !optional.is_disjoint(excluded)
        {
            return Err(DefinitionError::ConflictingContext);
        }
        let translation = definition
            .supported_tasks
            .iter()
            .find_map(|task| task.translation_evidence());
        let consistent = match translation {
            Some(evidence) => {
                definition.supported_tasks.len() == 1
                    && *audience == Audience::Author
                    && required.iter().eq(evidence)
                    && optional
                        .iter()
                        .all(|source| source.permission() == Permission::ReadTranslationReferences)
            }
            None => !required.union(optional).any(|source| source.translation()),
        };
        if !consistent {
            return Err(DefinitionError::TranslationScope);
        }
        if translation.is_none()
            && definition
                .supported_tasks
                .iter()
                .any(|task| *task != Task::Consult)
            && !required.contains(&ContextSource::ExactScope)
        {
            return Err(DefinitionError::MissingReviewScope);
        }
        for &source in required {
            if !definition.permissions.contains(&source.permission()) {
                return Err(DefinitionError::UndeclaredContext(source));
            }
        }
        let binding = Binding {
            id: definition.id.clone(),
            version: definition.version,
            sha256: ContentHash::of(bytes),
        };
        Ok(Self {
            binding,
            definition,
        })
    }

    pub fn binding(&self) -> &Binding {
        &self.binding
    }

    pub fn definition(&self) -> &Definition {
        &self.definition
    }

    /// Whether the role works on a translation rather than the manuscript.
    pub fn translates(&self) -> bool {
        self.definition
            .supported_tasks
            .iter()
            .any(|task| task.translation_evidence().is_some())
    }

    /// Checks the role-level grant. Each source and proposed action still needs its own
    /// project scope, revision, visibility and approval checks in the consuming service.
    pub fn authorize(
        &self,
        task: Task,
        grants: Grants<'_>,
    ) -> Result<Permissions, DefinitionError> {
        if !self.definition.supported_tasks.contains(&task) {
            return Err(DefinitionError::UnsupportedTask(task));
        }
        let effective: Permissions = self
            .definition
            .permissions
            .iter()
            .copied()
            .filter(|permission| {
                grants.host.contains(permission)
                    && grants.project.contains(permission)
                    && grants.author.contains(permission)
            })
            .collect();
        for &source in &self.definition.context.required {
            if !effective.contains(&source.permission()) {
                return Err(DefinitionError::UnauthorizedContext(source));
            }
        }
        Ok(effective)
    }
}

impl Project {
    pub fn load_specialist(&self, id: &str) -> Result<Specialist, DefinitionError> {
        Ok(self.resolve_specialist(id)?.0)
    }

    pub fn specialist_catalog(&self) -> Result<Catalog, DefinitionError> {
        let directory = self.path("specialists")?;
        let mut custom = BTreeSet::new();
        if storage::metadata(&directory)?.is_some() {
            for entry in storage::at(&directory, fs::read_dir(&directory))? {
                let entry = storage::at(&directory, entry)?;
                if let Some(id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.strip_suffix(".json"))
                    && valid_id(id)
                    && id != LOCAL_STYLIST_ID
                    && !PRESETS.iter().any(|(preset, _)| id == *preset)
                    && !TRANSLATION_ROLES.iter().any(|(role, ..)| id == *role)
                {
                    custom.insert(id.to_owned());
                }
            }
        }
        let mut catalog = Catalog {
            roles: Vec::new(),
            translation_roles: Vec::new(),
            unavailable: Vec::new(),
        };
        let listed = |role: Specialist, project_local| CatalogRole {
            binding: role.binding,
            name: role.definition.name,
            project_local,
            tasks: role.definition.supported_tasks,
        };
        for id in PRESETS
            .iter()
            .map(|(id, _)| *id)
            .chain(custom.iter().map(String::as_str))
        {
            match self.resolve_specialist(id) {
                Ok((role, project_local)) if !role.translates() => {
                    catalog.roles.push(listed(role, project_local));
                }
                _ => catalog.unavailable.push(id.to_owned()),
            }
        }
        for (id, task, _) in TRANSLATION_ROLES {
            match self.resolve_specialist(id) {
                Ok((role, project_local)) if role.definition.supported_tasks.contains(&task) => {
                    catalog.translation_roles.push(listed(role, project_local));
                }
                _ => catalog.unavailable.push(id.to_owned()),
            }
        }
        Ok(catalog)
    }

    fn resolve_specialist(&self, id: &str) -> Result<(Specialist, bool), DefinitionError> {
        if id == LOCAL_STYLIST_ID {
            return Ok((
                Specialist::parse(include_bytes!("specialist/local-stylist.json"))?,
                false,
            ));
        }
        if !valid_id(id) {
            return Err(DefinitionError::InvalidId);
        }
        let path = self.checked_file_path(&format!("specialists/{id}.json"))?;
        let specialist = match storage::read(&path, MAX_DEFINITION_BYTES as u64) {
            Ok(bytes) => Specialist::parse(&bytes)?,
            Err(error) => {
                if matches!(&error, crate::Error::Io { source, .. } if source.kind() == io::ErrorKind::NotFound)
                    && let Some(bytes) = built_in(id)
                {
                    return Ok((Specialist::parse(bytes)?, false));
                }
                return Err(error.into());
            }
        };
        if specialist.binding().id != id {
            return Err(DefinitionError::MismatchedId);
        }
        Ok((specialist, true))
    }
}

fn built_in(id: &str) -> Option<&'static [u8]> {
    PRESETS
        .into_iter()
        .chain(TRANSLATION_ROLES.map(|(role, _, bytes)| (role, bytes)))
        .find_map(|(preset, bytes)| (id == preset).then_some(bytes))
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_BYTES && id.contains('.') && id.split('.').all(valid_id_segment)
}

fn valid_id_segment(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}
