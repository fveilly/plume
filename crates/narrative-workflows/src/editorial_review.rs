//! Portable, revision-bound literary assessments. Findings here confer no editorial authority.
use narrative_core::{ByteRange, ContentHash, SourceRef};
use narrative_project::{FrozenChapter, Project, RevisionBinding, authoring::FormatVersion};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;
use uuid::Uuid;

pub const RUBRIC_VERSION: u8 = 1;
/// Quotes kept from one answer or recommendation; later ones are dropped.
const MAX_QUOTES: usize = 8;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Project(#[from] narrative_project::Error),
    #[error("The connection returned an invalid editorial response: {0}")]
    Json(#[from] serde_json::Error),
    #[error("The editorial response could not be saved: {0}")]
    Invalid(&'static str),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Style,
    Character,
    Dialogue,
    Pacing,
    Structure,
    Consistency,
}

impl Category {
    pub const ALL: [Self; 6] = [
        Self::Style,
        Self::Character,
        Self::Dialogue,
        Self::Pacing,
        Self::Structure,
        Self::Consistency,
    ];

    fn weight(self) -> u16 {
        match self {
            Self::Style | Self::Pacing | Self::Structure => 20,
            Self::Character | Self::Consistency => 15,
            Self::Dialogue => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentStatus {
    Evaluated,
    NotApplicable,
    InsufficientEvidence,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryAssessment {
    pub category: Category,
    pub status: AssessmentStatus,
    /// Integer tenths on a 0–10 scale.
    pub score: Option<u8>,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    High,
    Medium,
    Low,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Chapter,
    Scene { scene_id: Uuid },
    Selection { scene_id: Option<Uuid> },
    Insertion { scene_id: Option<Uuid> },
}

impl Target {
    fn lineage_matches(&self, other: &Self) -> bool {
        // A selection has no stable identity across revisions.
        matches!((self, other), (Self::Chapter, Self::Chapter))
            || matches!((self, other), (Self::Scene { scene_id: a }, Self::Scene { scene_id: b }) if a == b)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewScope {
    pub source: RevisionBinding,
    pub target: Target,
    pub range: ByteRange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluationConfiguration {
    pub focus: Option<Category>,
    pub locale: String,
    pub model: String,
    pub route: serde_json::Value,
    pub policy_version: u8,
    pub output_limit: usize,
    pub style_sha256: Option<ContentHash>,
    pub roles: Vec<narrative_project::specialist::Binding>,
    pub unavailable_roles: Vec<String>,
    #[serde(default)]
    pub include_canon: bool,
    #[serde(default)]
    pub canon_sha256: Option<ContentHash>,
    /// The reasoning effort sent with the request, when the author chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The council whose findings the review weighed, by plan checksum,
    /// and the checksum of the findings it received.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub council: Option<CouncilBasis>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CouncilBasis {
    pub plan_sha256: ContentHash,
    pub findings_sha256: ContentHash,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceReference {
    pub source: SourceRef,
    pub quote: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Answer {
    pub answer: String,
    #[serde(default)]
    pub quotes: Vec<String>,
}

impl Answer {
    /// The answer of a reply cut at the output limit, as a reply of its own, when the answer
    /// itself is whole and only what follows it is missing. Keeps the quotes that are whole too.
    pub fn whole_part(cut: &str) -> Option<String> {
        let cut = &cut[cut.find('{')?..];
        let (mut open, mut in_text, mut escaped) = (Vec::new(), false, false);
        let mut after_last_value = None;
        for (at, character) in cut.char_indices() {
            match character {
                _ if escaped => escaped = false,
                '\\' if in_text => escaped = true,
                '"' => in_text = !in_text,
                _ if in_text => {}
                '{' => open.push('}'),
                '[' => open.push(']'),
                '}' | ']' => {
                    open.pop();
                }
                ',' => after_last_value = Some((at, open.clone())),
                _ => {}
            }
        }
        let close = |text: &str, open: &[char]| -> Option<Self> {
            let closed = text.chars().chain(open.iter().rev().copied());
            serde_json::from_str(&closed.collect::<String>()).ok()
        };
        let reply = Some(())
            .filter(|()| !in_text)
            .and_then(|()| close(cut, &open))
            .or_else(|| after_last_value.and_then(|(at, open)| close(&cut[..at], &open)))
            .filter(|reply| !reply.answer.trim().is_empty())?;
        serde_json::to_string(&reply).ok()
    }

    pub fn parse(
        raw: &str,
        scope: &ReviewScope,
        chapter: &FrozenChapter,
    ) -> Result<(String, Vec<SourceReference>)> {
        let response: Self = serde_json::from_str(json_body(raw)?)?;
        bounded(&response.answer, 4000)?;
        // A model that quotes more than it may keeps its first quotes, and
        // loses a quote that is too long, rather than the whole answer.
        let text = scope
            .range
            .slice(chapter.source())
            .ok_or(Error::Invalid("invalid review range"))?;
        let mut references = Vec::new();
        let mut seen = BTreeSet::new();
        for quote in response.quotes.into_iter().take(MAX_QUOTES) {
            if bounded(&quote, 360).is_ok()
                && seen.insert(quote.clone())
                && let Some(source) = ground(&chapter_blocks(chapter), scope, text, &quote)
            {
                references.push(SourceReference { source, quote });
            }
        }
        Ok((response.answer, references))
    }
}

// Provider replies ignore extra fields: local models add notes beside the
// requested keys, and only the requested keys are validated and stored.
#[derive(Debug, Deserialize)]
struct ProposedRecommendation {
    title: String,
    priority: Priority,
    category: Category,
    summary: String,
    detail: String,
    direction: Option<String>,
    #[serde(default)]
    quotes: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EditorialRecommendation {
    pub id: ContentHash,
    pub title: String,
    pub priority: Priority,
    pub category: Category,
    pub summary: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub other_perspectives: Vec<String>,
    pub direction: Option<String>,
    pub references: Vec<SourceReference>,
    pub unverified_references: usize,
}

#[derive(Debug, Deserialize)]
struct ProposedAssessment {
    category: Category,
    status: AssessmentStatus,
    score: Option<u8>,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct Reply {
    schema_version: FormatVersion<1>,
    overall: String,
    categories: Vec<ProposedAssessment>,
    strengths: Vec<String>,
    recommendations: Vec<ProposedRecommendation>,
    /// Plume derives the global score; a reply that supplies one is refused.
    #[serde(default)]
    global_score: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Assessment {
    pub overall: String,
    pub categories: Vec<CategoryAssessment>,
    pub global_score: Option<u8>,
    pub complete: bool,
    pub strengths: Vec<String>,
    pub recommendations: Vec<EditorialRecommendation>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    pub run_id: Uuid,
    pub request_sha256: ContentHash,
    pub approval: ContentHash,
    pub reply_sha256: ContentHash,
    pub receipt: serde_json::Value,
    /// The provider-independent request (instruction, locale and evidence).
    /// Runs that share it received the same prompt on different settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_sha256: Option<ContentHash>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EditorialReview {
    pub schema_version: FormatVersion<1>,
    pub rubric_version: u8,
    pub id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub created_at_unix_ms: u64,
    pub scope: ReviewScope,
    pub configuration: EvaluationConfiguration,
    pub dependency: ContentHash,
    pub assessment: Assessment,
    pub execution: Execution,
    #[serde(default)]
    pub discussions: Vec<RecommendationDiscussion>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecommendationDiscussion {
    pub recommendation: ContentHash,
    pub question: String,
    pub response: DiscussionResponse,
    pub configuration: EvaluationConfiguration,
    pub execution: Execution,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiscussionResponse {
    pub answer: String,
    pub conclusion: DiscussionConclusion,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscussionConclusion {
    Retained,
    Reconsidered,
    Withdrawn,
}

impl DiscussionResponse {
    pub fn parse(raw: &str) -> Result<Self> {
        let response: Self = serde_json::from_str(json_body(raw)?)?;
        bounded(&response.answer, 1600)?;
        Ok(response)
    }
}

/// The reviewed text and the blocks it spans, copied from the revision so
/// a reply can be grounded later without reading the live chapter.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Grounding {
    pub text: String,
    pub blocks: Vec<GroundingBlock>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GroundingBlock {
    pub id: Uuid,
    pub byte_range: ByteRange,
}

impl Grounding {
    pub fn of(scope: &ReviewScope, chapter: &FrozenChapter) -> Result<Self> {
        if scope.source != RevisionBinding::new(chapter.chapter().document_id, chapter.revision()) {
            return Err(Error::Invalid(
                "source does not match the reviewed revision",
            ));
        }
        let text = scope
            .range
            .slice(chapter.source())
            .ok_or(Error::Invalid("invalid review range"))?;
        let blocks = chapter
            .revision()
            .scenes
            .iter()
            .flat_map(|scene| &scene.blocks)
            .filter(|block| {
                block.byte_range.start < scope.range.end && scope.range.start < block.byte_range.end
            })
            .map(|block| GroundingBlock {
                id: block.id,
                byte_range: block.byte_range,
            })
            .collect();
        Ok(Self {
            text: text.to_owned(),
            blocks,
        })
    }
}

impl Assessment {
    pub fn parse(raw: &str, scope: &ReviewScope, chapter: &FrozenChapter) -> Result<Self> {
        Self::parse_grounded(raw, scope, &Grounding::of(scope, chapter)?)
    }

    /// Parses a reply against a copied text, as a model trial keeps it.
    pub fn parse_grounded(raw: &str, scope: &ReviewScope, grounding: &Grounding) -> Result<Self> {
        let text = grounding.text.as_str();
        let Reply {
            schema_version: FormatVersion,
            overall,
            categories,
            strengths,
            recommendations,
            global_score,
        } = serde_json::from_str(json_body(raw)?)?;
        if global_score.is_some() {
            return Err(Error::Invalid("the reply must not include a global score"));
        }
        bounded(&overall, 1800)?;
        if strengths.len() > 20 || recommendations.len() > 30 {
            return Err(Error::Invalid("too many editorial entries"));
        }
        for strength in &strengths {
            bounded(strength, 600)?;
        }
        let mut by_category = BTreeMap::new();
        for ProposedAssessment {
            category,
            status,
            score,
            reason,
        } in categories
        {
            let item = CategoryAssessment {
                category,
                status,
                score,
                reason,
            };
            bounded(&item.reason, 1000)?;
            if !matches!(
                (item.status, item.score),
                (AssessmentStatus::Evaluated, Some(0..=100))
                    | (
                        AssessmentStatus::NotApplicable | AssessmentStatus::InsufficientEvidence,
                        None
                    )
            ) || by_category.insert(item.category, item).is_some()
            {
                return Err(Error::Invalid("invalid or duplicate category assessment"));
            }
        }
        let categories: Vec<_> = Category::ALL
            .into_iter()
            .map(|category| {
                by_category.remove(&category).unwrap_or(CategoryAssessment {
                    category,
                    status: AssessmentStatus::InsufficientEvidence,
                    score: None,
                    reason: String::new(),
                })
            })
            .collect();
        let (weighted, weights) = categories.iter().fold((0, 0), |(sum, weights), item| {
            if let Some(score) = item.score {
                let weight = item.category.weight();
                (sum + u16::from(score) * weight, weights + weight)
            } else {
                (sum, weights)
            }
        });
        let global_score = (weighted + weights / 2)
            .checked_div(weights)
            .map(|score| score as u8);
        let complete = categories
            .iter()
            .all(|item| item.status != AssessmentStatus::InsufficientEvidence);
        let mut grounded = Vec::new();
        for item in recommendations {
            bounded(&item.title, 160)?;
            bounded(&item.summary, 700)?;
            bounded(&item.detail, 2200)?;
            if let Some(direction) = &item.direction {
                bounded(direction, 1100)?;
            }
            let mut seen = BTreeSet::new();
            let mut references = Vec::new();
            let mut unverified_references = 0;
            for quote in item.quotes.into_iter().take(MAX_QUOTES) {
                bounded(&quote, 360)?;
                if !seen.insert(quote.clone()) {
                    continue;
                }
                if let Some(source) = ground(&grounding.blocks, scope, text, &quote) {
                    references.push(SourceReference { source, quote });
                } else {
                    unverified_references += 1;
                }
            }
            let key = normalized(&item.title);
            let id = ContentHash::of(&serde_json::to_vec(&(item.category, key))?);
            grounded.push(EditorialRecommendation {
                id,
                title: item.title,
                priority: item.priority,
                category: item.category,
                summary: item.summary,
                detail: item.detail,
                other_perspectives: Vec::new(),
                direction: item.direction,
                references,
                unverified_references,
            });
        }
        grounded.sort_by_key(|item| item.priority);
        let mut merged: Vec<EditorialRecommendation> = Vec::new();
        for item in grounded {
            if let Some(existing) = merged.iter_mut().find(|existing| {
                existing.category == item.category
                    && (existing.id == item.id
                        || normalized(&existing.summary) == normalized(&item.summary))
            }) {
                if item.detail != existing.detail
                    && !existing.other_perspectives.contains(&item.detail)
                {
                    existing.other_perspectives.push(item.detail);
                }
                for reference in item.references {
                    if !existing
                        .references
                        .iter()
                        .any(|entry| entry.source == reference.source)
                    {
                        existing.references.push(reference);
                    }
                }
                existing.unverified_references += item.unverified_references;
            } else {
                merged.push(item);
            }
        }
        Ok(Self {
            overall,
            categories,
            global_score,
            complete,
            strengths,
            recommendations: merged,
        })
    }
}

fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

fn chapter_blocks(chapter: &FrozenChapter) -> Vec<GroundingBlock> {
    chapter
        .revision()
        .scenes
        .iter()
        .flat_map(|scene| &scene.blocks)
        .map(|block| GroundingBlock {
            id: block.id,
            byte_range: block.byte_range,
        })
        .collect()
}

fn ground(
    blocks: &[GroundingBlock],
    scope: &ReviewScope,
    text: &str,
    quote: &str,
) -> Option<SourceRef> {
    let start = text.find(quote)?;
    // Check overlapping occurrences too, such as "aa" in "aaa".
    if text[start + quote.chars().next()?.len_utf8()..].contains(quote) {
        return None;
    }
    let start = start + scope.range.start;
    let end = start + quote.len();
    let block = blocks
        .iter()
        .find(|block| block.byte_range.start <= start && end <= block.byte_range.end)?;
    Some(SourceRef {
        document_id: scope.source.document_id,
        revision_id: scope.source.revision_id,
        revision_sha256: scope.source.sha256.clone(),
        block_id: block.id,
        byte_range: (start..end).into(),
    })
}

fn bounded(text: &str, max_chars: usize) -> Result<()> {
    if text.trim().is_empty() || text.chars().count() > max_chars {
        return Err(Error::Invalid(
            "an editorial text field is empty or too long",
        ));
    }
    Ok(())
}

fn json_body(raw: &str) -> Result<&str> {
    if raw.len() > 128 * 1024 {
        return Err(Error::Invalid("response exceeds the size limit"));
    }
    let raw = raw.trim();
    Ok(raw
        .strip_prefix("```json")
        .and_then(|body| body.strip_suffix("```"))
        .unwrap_or(raw)
        .trim())
}

impl EditorialReview {
    pub fn compare_with(&self, previous: &Self) -> bool {
        self.project_id == previous.project_id
            && self.scope.source.document_id == previous.scope.source.document_id
            && (self.scope.target.lineage_matches(&previous.scope.target)
                || self.scope == previous.scope)
            && self.rubric_version == previous.rubric_version
            && self.configuration == previous.configuration
            && self.execution.receipt["actual_model"] == previous.execution.receipt["actual_model"]
    }

    pub fn current_source(&self, project: &Project) -> bool {
        project
            .chapter_by_id(self.scope.source.document_id)
            .is_ok_and(|chapter| {
                self.scope.source
                    == RevisionBinding::new(chapter.chapter().document_id, chapter.revision())
            })
    }

    pub fn create(&self, project: &Project) -> Result<()> {
        let storage = project.editorial_review_storage();
        if !storage.create_checked(self.id, &serde_json::to_vec(self)?, || Ok(()))? {
            return Err(Error::Invalid("review already exists"));
        }
        Ok(())
    }

    pub fn read(project: &Project, id: Uuid) -> Result<Self> {
        let review: Self = serde_json::from_slice(&project.editorial_review_storage().read(id)?)?;
        if review.project_id != project.config().project_id || review.id != id {
            return Err(Error::Invalid("review identity does not match the project"));
        }
        Ok(review)
    }

    pub fn list(project: &Project, document: Uuid) -> Result<Vec<Self>> {
        let mut reviews = Vec::new();
        for id in project.editorial_review_storage().ids()? {
            let review = Self::read(project, id)?;
            if review.scope.source.document_id == document {
                reviews.push(review);
            }
        }
        reviews.sort_by_key(|review| std::cmp::Reverse((review.created_at_unix_ms, review.id)));
        Ok(reviews)
    }

    pub fn add_discussion(
        project: &Project,
        id: Uuid,
        discussion: RecommendationDiscussion,
    ) -> Result<Self> {
        let storage = project.editorial_review_storage();
        let _lock = storage.lock_execution(id)?;
        let bytes = storage.read(id)?;
        let mut review = Self::read(project, id)?;
        if !review
            .assessment
            .recommendations
            .iter()
            .any(|item| item.id == discussion.recommendation)
        {
            return Err(Error::Invalid("the recommendation is unavailable"));
        }
        review.discussions.push(discussion);
        if !storage.replace(id, &ContentHash::of(&bytes), &serde_json::to_vec(&review)?)? {
            return Err(Error::Invalid(
                "the saved review changed during the discussion",
            ));
        }
        Ok(review)
    }
}

#[cfg(test)]
mod tests {
    use super::Answer;

    #[test]
    fn a_cut_reply_gives_its_answer_only_when_the_answer_ends() {
        let kept = |cut: &str| {
            let reply: Answer = serde_json::from_str(&Answer::whole_part(cut)?).unwrap();
            Some((reply.answer, reply.quotes))
        };
        let answer = "Oui, « là », {ici} [et] \"non\".";
        let start = format!(r#"{{"answer":{},"quotes":["#, serde_json::json!(answer));
        for (rest, quotes) in [
            ("", vec![]),
            (r#""Il p"#, vec![]),
            (r#""Il part.""#, vec!["Il part."]),
            (r#""Il part.","Elle"#, vec!["Il part."]),
            (r#""Il part."],"chapters":"1, 2"#, vec!["Il part."]),
        ] {
            let expected = quotes.into_iter().map(str::to_owned).collect();
            let found = kept(&format!("```json\n{start}{rest}"));
            assert_eq!(found, Some((answer.to_owned(), expected)), "{rest}");
        }
        assert!(kept(r#"{"answer":"Oui""#).is_some());
        for cut in [
            "",
            "Oui, il part.",
            r#"{"answer":"Oui, il"#,
            r#"{"answer":"Oui, il\"#,
            r#"{"answer":""}"#,
            r#"{"quotes":["Il part."],"answer":"Oui"#,
        ] {
            assert_eq!(kept(cut), None, "{cut}");
        }
    }
}
