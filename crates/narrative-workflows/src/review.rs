use crate::MAX_RESULT_BYTES;
use narrative_context::{TaskPacket, TaskSelection};
use narrative_core::{ByteRange, SCHEMA_VERSION};
use narrative_providers::EvidenceRole;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, ops::Range};

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub schema_version: u32,
    pub selection: TaskSelection,
    pub findings: Vec<Finding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected_findings: Vec<RejectedFinding>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Finding {
    pub byte_range: ByteRange,
    pub quote: String,
    pub comment: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum ReviewFailure {
    ResponseTooLarge,
    UnexpectedFormat,
    SelectionUnavailable,
    NoGroundedFindings {
        rejected_findings: Vec<RejectedFinding>,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RejectedFinding {
    pub index: usize,
    pub reason: RejectionReason,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionReason {
    EmptyQuote,
    EmptyComment,
    QuoteOutsideSelection,
    AmbiguousQuote,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelReview {
    findings: Vec<ModelFinding>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelFinding {
    quote: String,
    comment: String,
}

pub(super) fn validate(packet: &TaskPacket, text: &str) -> Result<Review, ReviewFailure> {
    if text.len() > MAX_RESULT_BYTES {
        return Err(ReviewFailure::ResponseTooLarge);
    }
    let response: ModelReview =
        serde_json::from_str(json_body(text)).map_err(|_| ReviewFailure::UnexpectedFormat)?;
    let scene = &packet
        .request
        .evidence
        .iter()
        .find(|item| matches!(item.role, EvidenceRole::Selection))
        .ok_or(ReviewFailure::SelectionUnavailable)?
        .text;
    let normalized = normalize_crlf(scene);
    let scene_start = packet.selection.scene_byte_range.start;

    let mut findings = Vec::new();
    let mut rejected_findings = Vec::new();
    for (index, model_finding) in response.findings.into_iter().enumerate() {
        match locate_quote(scene, &normalized, &model_finding) {
            Ok(range) => findings.push(Finding {
                byte_range: (scene_start + range.start..scene_start + range.end).into(),
                quote: scene[range].to_owned(),
                comment: model_finding.comment,
            }),
            Err(reason) => rejected_findings.push(RejectedFinding {
                index: index + 1,
                reason,
            }),
        }
    }
    if findings.is_empty() && !rejected_findings.is_empty() {
        return Err(ReviewFailure::NoGroundedFindings { rejected_findings });
    }
    Ok(Review {
        schema_version: SCHEMA_VERSION,
        selection: packet.selection.clone(),
        findings,
        rejected_findings,
    })
}

pub(super) fn json_body(text: &str) -> &str {
    let text = text.trim();
    if let Some((opening, rest)) = text.split_once('\n')
        && matches!(opening.trim_end(), "```json" | "```")
        && let Some(body) = rest.strip_suffix("\n```")
    {
        return body;
    }
    text
}

fn normalize_crlf(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

fn locate_quote(
    scene: &str,
    normalized: &str,
    finding: &ModelFinding,
) -> Result<Range<usize>, RejectionReason> {
    let quote = &finding.quote;
    let Some(first) = quote.chars().next().filter(|_| !quote.trim().is_empty()) else {
        return Err(RejectionReason::EmptyQuote);
    };
    if finding.comment.trim().is_empty() {
        return Err(RejectionReason::EmptyComment);
    }
    ground_quote_with_normalization(scene, normalized, quote, first)
}

pub(super) fn ground_quote(scene: &str, quote: &str) -> Result<Range<usize>, RejectionReason> {
    let Some(first) = quote.chars().next().filter(|_| !quote.trim().is_empty()) else {
        return Err(RejectionReason::EmptyQuote);
    };
    ground_quote_with_normalization(scene, &normalize_crlf(scene), quote, first)
}

fn ground_quote_with_normalization(
    scene: &str,
    normalized: &str,
    quote: &str,
    first: char,
) -> Result<Range<usize>, RejectionReason> {
    if let Some(start) = unique_start(scene, quote, first.len_utf8())? {
        return Ok(start..start + quote.len());
    }
    let normalized_quote = normalize_crlf(quote);
    if normalized.len() == scene.len() && normalized_quote.len() == quote.len() {
        return Err(RejectionReason::QuoteOutsideSelection);
    }
    let start = unique_start(normalized, &normalized_quote, first.len_utf8())?
        .ok_or(RejectionReason::QuoteOutsideSelection)?;
    let end = start + normalized_quote.len();
    Ok(original_offset(scene, start)..original_offset(scene, end))
}

fn unique_start(
    scene: &str,
    quote: &str,
    first_char_width: usize,
) -> Result<Option<usize>, RejectionReason> {
    let Some(start) = scene.find(quote) else {
        return Ok(None);
    };
    if scene[start + first_char_width..].contains(quote) {
        return Err(RejectionReason::AmbiguousQuote);
    }
    Ok(Some(start))
}

// Reverse the CRLF-to-LF projection at a byte boundary without changing the source.
fn original_offset(scene: &str, normalized_offset: usize) -> usize {
    let mut original_offset = normalized_offset;
    for (carriage_return, _) in scene.match_indices("\r\n") {
        if carriage_return >= original_offset {
            break;
        }
        original_offset += 1;
    }
    original_offset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ending_equivalence_does_not_resolve_a_repeated_quote() {
        let scene = "Début\r\nSuite. Début\r\nSuite.";
        let finding = ModelFinding {
            quote: "Début\nSuite.".into(),
            comment: "Review this passage.".into(),
        };
        assert_eq!(
            locate_quote(scene, &normalize_crlf(scene), &finding),
            Err(RejectionReason::AmbiguousQuote)
        );
    }
}
