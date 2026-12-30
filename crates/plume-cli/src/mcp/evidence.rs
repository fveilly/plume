use super::{Grants, candidates, canon, consistency, translation};
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{FrozenChapter, Project, RevisionBinding, TranslationTrack, term_words};
use narrative_providers::MockProvider;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

const MAX_HITS: usize = 20;
const MAX_QUERY_BYTES: usize = 1024;

#[derive(Clone, Copy)]
pub(super) enum Tool {
    Search,
    Scene,
    Context,
    Canon,
    Patch,
    Issue,
    TranslationStatus,
    PrepareTranslation,
    GetTerm,
    PrepareAuthoring,
    AuthoringSession,
    SubmitDraft,
    PrepareExtraction,
    ExtractionCoverage,
    SubmitExtraction,
    ListSpecialists,
    PrepareSpecialistReview,
    SubmitEditorialFindings,
    FactReferences,
    KnowledgeCoverage,
    CharacterState,
    StoryEvents,
    TemporalConstraints,
    CheckConsistency,
    AnalyzeChangeImpact,
    GetCouncilReport,
}

impl Tool {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name {
            "search_manuscript" => Some(Self::Search),
            "get_scene" => Some(Self::Scene),
            "build_context" => Some(Self::Context),
            "query_canon" => Some(Self::Canon),
            "propose_patch" => Some(Self::Patch),
            "report_issue" => Some(Self::Issue),
            "translation_status" => Some(Self::TranslationStatus),
            "prepare_translation" => Some(Self::PrepareTranslation),
            "get_term" => Some(Self::GetTerm),
            "prepare_authoring" => Some(Self::PrepareAuthoring),
            "get_authoring_session" => Some(Self::AuthoringSession),
            "submit_draft_proposal" => Some(Self::SubmitDraft),
            "prepare_extraction" => Some(Self::PrepareExtraction),
            "get_extraction_coverage" => Some(Self::ExtractionCoverage),
            "submit_extraction_candidates" => Some(Self::SubmitExtraction),
            "list_specialists" => Some(Self::ListSpecialists),
            "prepare_specialist_review" => Some(Self::PrepareSpecialistReview),
            "submit_editorial_findings" => Some(Self::SubmitEditorialFindings),
            "get_fact_references" => Some(Self::FactReferences),
            "get_knowledge_coverage" => Some(Self::KnowledgeCoverage),
            "get_character_state" => Some(Self::CharacterState),
            "list_story_events" => Some(Self::StoryEvents),
            "check_temporal_constraints" => Some(Self::TemporalConstraints),
            "check_consistency" => Some(Self::CheckConsistency),
            "analyze_change_impact" => Some(Self::AnalyzeChangeImpact),
            "get_council_report" => Some(Self::GetCouncilReport),
            _ => None,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Search => "search_manuscript",
            Self::Scene => "get_scene",
            Self::Context => "build_context",
            Self::Canon => "query_canon",
            Self::Patch => "propose_patch",
            Self::Issue => "report_issue",
            Self::TranslationStatus => "translation_status",
            Self::PrepareTranslation => "prepare_translation",
            Self::GetTerm => "get_term",
            Self::PrepareAuthoring => "prepare_authoring",
            Self::AuthoringSession => "get_authoring_session",
            Self::SubmitDraft => "submit_draft_proposal",
            Self::PrepareExtraction => "prepare_extraction",
            Self::ExtractionCoverage => "get_extraction_coverage",
            Self::SubmitExtraction => "submit_extraction_candidates",
            Self::ListSpecialists => "list_specialists",
            Self::PrepareSpecialistReview => "prepare_specialist_review",
            Self::SubmitEditorialFindings => "submit_editorial_findings",
            Self::FactReferences => "get_fact_references",
            Self::KnowledgeCoverage => "get_knowledge_coverage",
            Self::CharacterState => "get_character_state",
            Self::StoryEvents => "list_story_events",
            Self::TemporalConstraints => "check_temporal_constraints",
            Self::CheckConsistency => "check_consistency",
            Self::AnalyzeChangeImpact => "analyze_change_impact",
            Self::GetCouncilReport => "get_council_report",
        }
    }

    pub(super) fn definitions(access: &Access<'_>) -> Vec<Value> {
        let cap = json!({"type": "integer", "minimum": 1, "maximum": access.budget, "description": "Optional lower byte budget for this result."});
        let mut definitions = vec![
            json!({
                "name": Self::Search.name(),
                "description": "Search the granted scene for a literal sequence of normalized words. Return the first exact matching span in each matching block.",
                "inputSchema": {"type": "object", "required": ["query"], "additionalProperties": false,
                    "properties": {"query": {"type": "string", "minLength": 1, "maxLength": MAX_QUERY_BYTES},
                    "cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned block cursor."},
                    "limit": {"type": "integer", "minimum": 1, "maximum": MAX_HITS}, "max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
            json!({
                "name": Self::Scene.name(),
                "description": "Read an exact UTF-8 page from the granted scene. Byte ranges are absolute within the source revision.",
                "inputSchema": {"type": "object", "additionalProperties": false,
                    "properties": {"cursor": {"type": "integer", "minimum": 0, "description": "Resume at the returned scene-relative byte cursor."}, "max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
            json!({
                "name": Self::Context.name(),
                "description": "Compile a bounded scene-review packet for the granted scene. Use get_scene for paginated evidence if the whole packet exceeds the cap.",
                "inputSchema": {"type": "object", "additionalProperties": false, "properties": {"max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}
            }),
        ];
        if access.permits(Self::Canon) {
            definitions.push(json!({"name": Self::Canon.name(),
                "description": "Read canon explicitly granted for this scene. Returns pinned approved entity metadata and reader-visible decision text.",
                "inputSchema": canon::schema(&cap), "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
        }
        if access.permits(Self::CheckConsistency) {
            definitions.push(json!({"name": Self::CheckConsistency.name(),
                "description": "Run local deterministic consistency checks on the granted scene: names of granted entities written in another form, and whether approved canon has a confirmed conflict grounded in this chapter revision. No model is called.",
                "inputSchema": consistency::schema(&cap), "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
        }
        if access.permits(Self::Patch) {
            definitions.push(json!({"name": Self::Patch.name(),
                "description": "Submit a scene-scoped patch candidate for author review. Use expected before-hashes returned by get_scene or search_manuscript.",
                "inputSchema": candidates::patch_schema(&cap), "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}));
        }
        if access.permits(Self::Issue) {
            definitions.push(json!({"name": Self::Issue.name(),
                "description": "Submit one issue candidate anchored to an exact span in the granted scene. Use a source_ref from search_manuscript.",
                "inputSchema": candidates::issue_schema(&cap), "annotations": {"readOnlyHint": false, "destructiveHint": false, "idempotentHint": true, "openWorldHint": false}}));
        }
        if access.permits(Self::TranslationStatus) {
            definitions.push(json!({"name": Self::TranslationStatus.name(),
                "description": "Read translation readiness and the chapter workflow stage for the granted scene and track.",
                "inputSchema": {"type": "object", "additionalProperties": false, "properties": {"max_bytes": cap}},
                "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
            definitions.push(json!({"name": Self::PrepareTranslation.name(),
                "description": "Inspect a page of the frozen structural intake for the granted scene and track.",
                "inputSchema": translation::schema(&cap), "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
            definitions.push(json!({"name": Self::GetTerm.name(),
                "description": "Look up approved target forms and exact unambiguous source occurrences in the granted scene and translation track.",
                "inputSchema": translation::term_schema(&cap), "annotations": {"readOnlyHint": true, "openWorldHint": false}}));
        }
        definitions
    }
}

#[derive(Serialize)]
pub(super) struct ScopeBinding {
    project_id: Uuid,
    pub(super) document_id: Uuid,
    pub(super) revision_id: Uuid,
    pub(super) revision_sha256: ContentHash,
    pub(super) scene_id: Uuid,
}

pub(super) struct Access<'a> {
    project: &'a Project,
    binding: ScopeBinding,
    budget: usize,
    pub(super) grants: ScopeGrants,
}

pub(super) struct ScopeGrants {
    pub(super) canon: Vec<canon::CanonGrant>,
    patch: bool,
    issue: bool,
    consistency: bool,
    pub(super) translation: Option<translation::Grant>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(
        "the authorized project, scene, or exact revision is unavailable or has changed; restart with a current grant"
    )]
    StaleScope,
    #[error("tool arguments do not match the authorized schema or requested limits")]
    Arguments,
    #[error(
        "required result exceeds the evidence byte budget; use smaller pages or have the author raise the budget"
    )]
    Budget,
    #[error("scene evidence is unavailable")]
    Evidence,
    #[error(
        "canon grants require distinct approved entities or approved reader-visible decisions, up to 32 entries"
    )]
    CanonGrant,
    #[error("an approved canon revision in this grant has changed; restart with a current grant")]
    StaleCanon,
    #[error("candidate could not be validated against the granted scene, revision and protections")]
    Candidate,
    #[error("the authorized translation intake could not be prepared for this scene and track")]
    TranslationUnavailable,
    #[error("the translation intake inputs have changed; restart with a current grant")]
    StaleTranslation,
    #[error(
        "no approved, unambiguous term is available for this lookup in the granted scene and track"
    )]
    TermUnavailable,
    #[error(
        "the authorized authoring preview changed or is unavailable; restart with a current grant"
    )]
    StaleAuthoring,
    #[error(
        "the authorized extraction packet changed or is unavailable; restart with a current grant"
    )]
    StaleExtraction,
    #[error(
        "the authorized specialist preview changed or is unavailable; restart with a current grant"
    )]
    StaleSpecialist,
    #[error("the authorized knowledge scene or reference is unavailable; check the current grant")]
    KnowledgeUnavailable,
    #[error("the granted change impact report is unavailable or does not match this project")]
    ImpactUnavailable,
    #[error(
        "the granted council report is unavailable, does not match this project or failed its evidence check"
    )]
    CouncilUnavailable,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
    #[serde(default)]
    cursor: usize,
    limit: Option<usize>,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SceneArgs {
    #[serde(default)]
    cursor: usize,
    max_bytes: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextArgs {
    max_bytes: Option<usize>,
}

#[derive(Serialize)]
struct ScenePage<'a> {
    scope: &'a ScopeBinding,
    scene_byte_range: ByteRange,
    byte_range: ByteRange,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    scene_sha256: Option<&'a ContentHash>,
    next_cursor: Option<usize>,
}

#[derive(Serialize)]
struct SearchPage<'a> {
    scope: &'a ScopeBinding,
    hits: Vec<SearchHit<'a>>,
    next_cursor: Option<usize>,
}

#[derive(Serialize)]
struct SearchHit<'a> {
    source_ref: SourceRef,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    block_sha256: Option<&'a ContentHash>,
    #[serde(skip_serializing_if = "Option::is_none")]
    block_byte_range: Option<ByteRange>,
}

impl<'a> Access<'a> {
    pub(super) fn new(
        project: &'a Project,
        revision: RevisionBinding,
        scene_id: Uuid,
        budget: usize,
        options: Grants,
    ) -> Result<Self, Error> {
        let mut access = Self {
            project,
            binding: ScopeBinding {
                project_id: project.config().project_id,
                document_id: revision.document_id,
                revision_id: revision.revision_id,
                revision_sha256: revision.sha256,
                scene_id,
            },
            budget,
            grants: ScopeGrants {
                canon: Vec::new(),
                patch: options.allow_patch,
                issue: options.allow_issue,
                consistency: options.allow_consistency,
                translation: None,
            },
        };
        let (frozen, scene) = access.open_scene()?;
        let project = access.open_project()?;
        access.grants.canon = canon::pin(&project, options.entities, options.decisions)?;
        if let Some(target) = options.allow_translation {
            let track = TranslationTrack {
                target,
                name: options.translation_edition,
            };
            access.grants.translation =
                Some(translation::Grant::pin(&project, &frozen, scene, track)?);
        }
        Ok(access)
    }

    pub(super) fn binding(&self) -> &ScopeBinding {
        &self.binding
    }

    pub(super) fn permits(&self, tool: Tool) -> bool {
        match tool {
            Tool::Canon => !self.grants.canon.is_empty(),
            Tool::Patch => self.grants.patch,
            Tool::Issue => self.grants.issue,
            Tool::CheckConsistency => self.grants.consistency,
            Tool::TranslationStatus | Tool::PrepareTranslation | Tool::GetTerm => {
                self.grants.translation.is_some()
            }
            Tool::Search | Tool::Scene | Tool::Context => true,
            _ => false,
        }
    }

    pub(super) fn invoke(&self, tool: Tool, arguments: Value) -> Result<Value, Error> {
        match tool {
            Tool::Search => self.search(decode(arguments)?),
            Tool::Scene => self.scene(decode(arguments)?),
            Tool::Context => self.context(decode(arguments)?),
            Tool::Canon => canon::query(self, decode(arguments)?),
            Tool::Patch => candidates::patch(self, decode(arguments)?),
            Tool::Issue => candidates::issue(self, decode(arguments)?),
            Tool::TranslationStatus => translation::status(self, decode(arguments)?),
            Tool::PrepareTranslation => translation::prepare(self, decode(arguments)?),
            Tool::GetTerm => translation::get_term(self, decode(arguments)?),
            Tool::CheckConsistency => consistency::check(self, decode(arguments)?),
            Tool::PrepareAuthoring
            | Tool::AuthoringSession
            | Tool::SubmitDraft
            | Tool::PrepareExtraction
            | Tool::ExtractionCoverage
            | Tool::SubmitExtraction
            | Tool::ListSpecialists
            | Tool::PrepareSpecialistReview
            | Tool::SubmitEditorialFindings
            | Tool::FactReferences
            | Tool::KnowledgeCoverage
            | Tool::CharacterState
            | Tool::StoryEvents
            | Tool::TemporalConstraints
            | Tool::AnalyzeChangeImpact
            | Tool::GetCouncilReport => Err(Error::Arguments),
        }
    }

    pub(super) fn open_scene(&self) -> Result<(FrozenChapter, usize), Error> {
        let project = self.open_project()?;
        let frozen = project
            .chapter_by_id(self.binding.document_id)
            .map_err(|_| Error::StaleScope)?;
        let revision = frozen.revision();
        if revision.id != self.binding.revision_id
            || revision.sha256 != self.binding.revision_sha256
        {
            return Err(Error::StaleScope);
        }
        let index = revision
            .scenes
            .iter()
            .position(|scene| scene.id == self.binding.scene_id)
            .ok_or(Error::StaleScope)?;
        Ok((frozen, index))
    }

    pub(super) fn open_project(&self) -> Result<Project, Error> {
        let project = self.project.reopen().map_err(|_| Error::StaleScope)?;
        if project.config().project_id != self.binding.project_id
            || project.config().source_locale != self.project.config().source_locale
        {
            return Err(Error::StaleScope);
        }
        Ok(project)
    }

    pub(super) fn cap(&self, requested: Option<usize>) -> Result<usize, Error> {
        let cap = requested.unwrap_or(self.budget);
        if !(1..=self.budget).contains(&cap) {
            return Err(Error::Arguments);
        }
        Ok(cap)
    }

    fn scene(&self, args: SceneArgs) -> Result<Value, Error> {
        let cap = self.cap(args.max_bytes)?;
        let (frozen, index) = self.open_scene()?;
        let scene = &frozen.revision().scenes[index];
        let range = scene.byte_range;
        let text = range.slice(frozen.source()).ok_or(Error::Evidence)?;
        let rest = text.get(args.cursor..).ok_or(Error::Arguments)?;
        let page = |end: usize| ScenePage {
            scope: &self.binding,
            scene_byte_range: range,
            byte_range: (range.start + args.cursor..range.start + end).into(),
            text: &text[args.cursor..end],
            scene_sha256: self.grants.patch.then_some(&scene.sha256),
            next_cursor: (end < text.len()).then_some(end),
        };
        if rest.len() <= cap && fits(&page(text.len()), cap)? {
            return to_value(page(text.len()));
        }
        let mut boundaries = Vec::new();
        for (start, ch) in rest.char_indices() {
            let end = start + ch.len_utf8();
            if end > cap {
                break;
            }
            boundaries.push(args.cursor + end);
        }
        // The entire remainder was considered above. Intermediate pages have a numeric cursor.
        if boundaries.last() == Some(&text.len()) {
            boundaries.pop();
        }
        let mut first = 0;
        let mut last = boundaries.len();
        while first < last {
            let middle = first + (last - first) / 2;
            if fits(&page(boundaries[middle]), cap)? {
                first = middle + 1;
            } else {
                last = middle;
            }
        }
        let end = first
            .checked_sub(1)
            .map(|index| boundaries[index])
            .ok_or(Error::Budget)?;
        to_value(page(end))
    }

    fn search(&self, args: SearchArgs) -> Result<Value, Error> {
        let cap = self.cap(args.max_bytes)?;
        let limit = args.limit.unwrap_or(5);
        if args.query.len() > MAX_QUERY_BYTES || !(1..=MAX_HITS).contains(&limit) {
            return Err(Error::Arguments);
        }
        let query = term_words(&args.query);
        if query.is_empty() {
            return Err(Error::Arguments);
        }
        let (frozen, index) = self.open_scene()?;
        let revision = frozen.revision();
        let scene = &revision.scenes[index];
        if args.cursor > scene.blocks.len() {
            return Err(Error::Arguments);
        }
        let mut page = SearchPage {
            scope: &self.binding,
            hits: Vec::new(),
            next_cursor: None,
        };
        for (index, block) in scene.blocks.iter().enumerate().skip(args.cursor) {
            let text = block
                .byte_range
                .slice(frozen.source())
                .ok_or(Error::Evidence)?;
            let words = term_words(text);
            let Some(found) = words.windows(query.len()).find(|window| {
                window
                    .iter()
                    .zip(&query)
                    .all(|(word, key)| word.key == key.key)
            }) else {
                continue;
            };
            if page.hits.len() == limit {
                page.next_cursor = Some(index);
                break;
            }
            let start = found[0].range.start;
            let end = found[found.len() - 1].range.end;
            let mut reference = revision.source_ref(self.binding.document_id, block);
            reference.byte_range =
                (block.byte_range.start + start..block.byte_range.start + end).into();
            page.hits.push(SearchHit {
                source_ref: reference,
                text: &text[start..end],
                block_sha256: self.grants.patch.then_some(&block.sha256),
                block_byte_range: self.grants.patch.then_some(block.byte_range),
            });
            // Reserve enough digits for any valid continuation or the final null.
            page.next_cursor = Some(scene.blocks.len().max(1000));
            if !fits(&page, cap)? {
                page.hits.pop();
                if page.hits.is_empty() {
                    return Err(Error::Budget);
                }
                page.next_cursor = Some(index);
                break;
            }
            page.next_cursor = None;
        }
        bounded(page, cap)
    }

    fn context(&self, args: ContextArgs) -> Result<Value, Error> {
        let cap = self.cap(args.max_bytes)?;
        let (frozen, index) = self.open_scene()?;
        let provider = MockProvider;
        let packet = narrative_context::build_scene_preview(
            &frozen,
            &self.project.config().source_locale,
            index + 1,
            cap,
            &provider,
        )
        .map_err(|error| match error {
            narrative_context::Error::BudgetExceeded { .. } => Error::Budget,
            _ => Error::Evidence,
        })?;
        bounded(
            json!({
                "scope": &self.binding, "scene_byte_range": packet.scene_byte_range,
                "estimate": packet.estimate, "request": packet.request,
            }),
            cap,
        )
    }
}

pub(super) fn decode<T: serde::de::DeserializeOwned>(arguments: Value) -> Result<T, Error> {
    serde_json::from_value(arguments).map_err(|_| Error::Arguments)
}

pub(super) fn fits(value: &impl Serialize, cap: usize) -> Result<bool, Error> {
    serde_json::to_vec(value)
        .map(|encoded| encoded.len() <= cap)
        .map_err(|_| Error::Evidence)
}

fn to_value(value: impl Serialize) -> Result<Value, Error> {
    serde_json::to_value(value).map_err(|_| Error::Evidence)
}

/// One page of `items` from `cursor`, at most `limit` items and `cap`
/// bytes once added to the fields of `head`, with the cursor of the next
/// item when more remain.
pub(super) fn page(
    head: Value,
    items: &[Value],
    cursor: usize,
    limit: usize,
    cap: usize,
) -> Result<Value, Error> {
    if cursor > items.len() {
        return Err(Error::Arguments);
    }
    let build = |slice: &[Value], next_cursor: Option<usize>| {
        let mut page = head.clone();
        page["total"] = json!(items.len());
        page["items"] = json!(slice);
        page["next_cursor"] = json!(next_cursor);
        page
    };
    let mut taken = Vec::new();
    let mut next_cursor = None;
    for (position, item) in items.iter().enumerate().skip(cursor) {
        if taken.len() == limit {
            next_cursor = Some(position);
            break;
        }
        taken.push(item.clone());
        if !fits(&build(&taken, Some(items.len().max(1000))), cap)? {
            taken.pop();
            if taken.is_empty() {
                return Err(Error::Budget);
            }
            next_cursor = Some(position);
            break;
        }
    }
    bounded(build(&taken, next_cursor), cap)
}

pub(super) fn bounded(value: impl Serialize, cap: usize) -> Result<Value, Error> {
    if !fits(&value, cap)? {
        return Err(Error::Budget);
    }
    to_value(value)
}
