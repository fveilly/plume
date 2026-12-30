//! Prompt caching. Every connection reuses the longest prefix it has seen,
//! so a request puts what changes least first: the instruction, the tools,
//! then the manuscript supplied whole, in its own message, and only then the
//! evidence of the task and the question. Each connection also gets the
//! hint it understands at the end of the manuscript message: Strata's
//! `strata_prefix`, which pins the checkpoint there, or for OpenAI a
//! `prompt_cache_key` and, on models that take them, an explicit
//! `prompt_cache_breakpoint`.

use crate::{EditorialRequest, EvidenceRole, RequestEvidence};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Serialize)]
struct WireInput<'a> {
    source_locale: &'a str,
    evidence: &'a [RequestEvidence],
}

/// The leading manuscript evidence and the rest.
pub(crate) fn split(evidence: &[RequestEvidence]) -> (&[RequestEvidence], &[RequestEvidence]) {
    let shared = evidence
        .iter()
        .take_while(|item| matches!(item.role, EvidenceRole::Manuscript))
        .count();
    evidence.split_at(shared)
}

/// The JSON user message for `evidence`, as every connection sends it.
pub(crate) fn message(
    source_locale: &str,
    evidence: &[RequestEvidence],
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&WireInput {
        source_locale,
        evidence,
    })
}

/// The manuscript message, when the request supplies the manuscript, and
/// the task's message.
pub(crate) fn messages(
    request: &EditorialRequest,
) -> Result<(Option<String>, String), serde_json::Error> {
    let (shared, rest) = split(&request.evidence);
    let shared = (!shared.is_empty())
        .then(|| message(&request.source_locale, shared))
        .transpose()?;
    Ok((shared, message(&request.source_locale, rest)?))
}

/// Strata's pinned prefix: the system message and the manuscript message.
pub(crate) fn strata_prefix(shared: bool) -> Option<Value> {
    shared.then(|| json!({"messages": 2}))
}

/// Responses API input items: the manuscript, marked as a cache boundary
/// on models that take explicit breakpoints, then the task's message.
pub(crate) fn responses_input(
    model: &str,
    shared: Option<&str>,
    prompt: &str,
) -> (Vec<Value>, Option<String>) {
    let mut input = Vec::new();
    let key = shared.map(|shared| {
        if explicit_breakpoints(model) {
            input.push(json!({"role": "user", "content": [{
                "type": "input_text", "text": shared,
                "prompt_cache_breakpoint": {"mode": "explicit"},
            }]}));
        } else {
            input.push(json!({"role": "user", "content": shared}));
        }
        cache_key(model, shared)
    });
    input.push(json!({"role": "user", "content": prompt}));
    (input, key)
}

/// A key that sends requests sharing the manuscript prefix to the same
/// cache: a digest of the model and the manuscript, so it names nothing.
pub(crate) fn cache_key(model: &str, shared: &str) -> String {
    let digest = ring::digest::digest(
        &ring::digest::SHA256,
        format!("{model}\n{shared}").as_bytes(),
    );
    let hex = digest
        .as_ref()
        .iter()
        .take(12)
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("plume-{hex}")
}

/// OpenAI documents explicit breakpoints from GPT-5.6 on; earlier models
/// cache implicitly, and are not sent a field they may refuse.
pub(crate) fn explicit_breakpoints(model: &str) -> bool {
    let Some(version) = model.strip_prefix("gpt-") else {
        return false;
    };
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (5, 6),
        (Some(Ok(major)), _) => major >= 6,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_breakpoints_start_with_gpt_5_6() {
        for model in [
            "gpt-5.6",
            "gpt-5.6-mini",
            "gpt-6",
            "gpt-6.2-sol",
            "gpt-10.0",
        ] {
            assert!(explicit_breakpoints(model), "{model}");
        }
        for model in [
            "gpt-5.5",
            "gpt-5",
            "gpt-4.1",
            "gpt-5.1-codex",
            "o3",
            "fixture",
        ] {
            assert!(!explicit_breakpoints(model), "{model}");
        }
    }

    #[test]
    fn the_manuscript_goes_first_in_its_own_message_with_a_stable_key() {
        let evidence = |role, text: &str| RequestEvidence {
            role,
            text: text.into(),
        };
        let request = EditorialRequest {
            instruction: "i".into(),
            source_locale: "fr-FR".into(),
            evidence: vec![
                evidence(EvidenceRole::Manuscript, "Chapitre 1"),
                evidence(EvidenceRole::Manuscript, "Chapitre 2"),
                evidence(EvidenceRole::AuthorInstruction, "Combien ?"),
            ],
        };
        let (shared, prompt) = messages(&request).unwrap();
        let shared = shared.unwrap();
        assert!(shared.contains("Chapitre 2") && !shared.contains("Combien"));
        assert!(prompt.contains("Combien") && !prompt.contains("Chapitre"));
        let (input, key) = responses_input("gpt-5.6", Some(&shared), &prompt);
        assert_eq!(
            input[0]["content"][0]["prompt_cache_breakpoint"]["mode"],
            "explicit"
        );
        assert_eq!(input[1]["content"], prompt);
        let (old, old_key) = responses_input("gpt-5.5", Some(&shared), &prompt);
        assert_eq!(old[0]["content"], shared.as_str());
        assert_eq!(key.as_deref().unwrap().len(), "plume-".len() + 24);
        assert_ne!(key, old_key);
        assert_eq!(key, responses_input("gpt-5.6", Some(&shared), "autre").1);
        let (plain, none) = responses_input("gpt-5.6", None, &prompt);
        assert_eq!((plain.len(), none), (1, None));
    }
}
