use crate::{
    Attempt, EditorialRequest, ModelProvider, ModelRequest, OpenAiResponseMetadata, Outcome,
    PauseReason, RateLimitWindow, Route, TokenEstimate, ToolCall, ToolExchange, Transport, Usage,
    execution::response_bytes,
};
use reqwest::{Client, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;
use thiserror::Error;

const ENDPOINT: &str = "https://api.openai.com/v1/responses";
pub(crate) const CONTEXT_RESERVE: usize = 128;

#[derive(Debug, Error)]
pub enum OpenAiError {
    #[error("specify an OpenAI Responses model ID")]
    Model,
    #[error(
        "the context window must leave room for input after the output limit and 128-token overhead reserve"
    )]
    Window,
    #[error("the max output token limit must be at least 16")]
    OutputLimit,
    #[error("choose a supported reasoning effort")]
    Effort,
    #[error("OPENAI_API_KEY must contain a valid bearer token")]
    Credential,
    #[error("could not initialize the HTTPS client")]
    Client,
}

pub struct OpenAiConfig {
    model: String,
    context_window: usize,
    max_output_tokens: usize,
    effort: Option<String>,
}

impl OpenAiConfig {
    pub fn new(
        model: String,
        context_window: usize,
        max_output_tokens: usize,
    ) -> Result<Self, OpenAiError> {
        if !valid_identifier(&model) {
            return Err(OpenAiError::Model);
        }
        if max_output_tokens < 16 {
            return Err(OpenAiError::OutputLimit);
        }
        if context_window
            .saturating_sub(max_output_tokens)
            .saturating_sub(CONTEXT_RESERVE)
            == 0
        {
            return Err(OpenAiError::Window);
        }
        Ok(Self {
            model,
            context_window,
            max_output_tokens,
            effort: None,
        })
    }

    /// Sends `reasoning.effort`; `None` keeps the model's default.
    pub fn with_effort(mut self, effort: Option<String>) -> Result<Self, OpenAiError> {
        if effort
            .as_deref()
            .is_some_and(|effort| !crate::valid_effort(effort))
        {
            return Err(OpenAiError::Effort);
        }
        self.effort = effort;
        Ok(self)
    }

    pub fn input_cap(&self) -> usize {
        self.context_window - self.max_output_tokens - CONTEXT_RESERVE
    }

    pub fn max_output_tokens(&self) -> usize {
        self.max_output_tokens
    }

    pub fn context_window(&self) -> usize {
        self.context_window
    }

    pub fn encode(&self, request: &EditorialRequest) -> Result<Vec<u8>, serde_json::Error> {
        let (shared, prompt) = crate::cache::messages(request)?;
        let Some(shared) = shared else {
            return self.encode_evidence(
                &request.instruction,
                &request.source_locale,
                &request.evidence,
            );
        };
        let (input, key) = crate::cache::responses_input(&self.model, Some(&shared), &prompt);
        let mut body = json!({
            "model": self.model,
            "instructions": request.instruction,
            "input": input,
            "prompt_cache_key": key,
            "store": false,
            "truncation": "disabled",
            "max_output_tokens": self.max_output_tokens,
        });
        if let Some(effort) = &self.effort {
            body["reasoning"] = json!({"effort": effort});
        }
        serde_json::to_vec(&body)
    }

    /// Encodes a request with read-only tools and the calls answered so far,
    /// in the Responses API format.
    pub fn encode_tools(&self, exchange: &ToolExchange<'_>) -> Result<Vec<u8>, serde_json::Error> {
        let (shared, prompt) = exchange.messages()?;
        let (mut input, key) =
            crate::cache::responses_input(&self.model, shared.as_deref(), &prompt);
        input.extend(exchange.response_items());
        if let Some(closing) = exchange.closing() {
            input.push(json!({"role": "user", "content": closing}));
        }
        let mut body = json!({
            "model": self.model,
            "instructions": exchange.request.instruction,
            "input": input,
            "tools": exchange.response_tools(),
            "tool_choice": exchange.choice(),
            "store": false,
            "truncation": "disabled",
            "max_output_tokens": self.max_output_tokens,
        });
        if let Some(key) = key {
            body["prompt_cache_key"] = json!(key);
        }
        if let Some(effort) = &self.effort {
            body["reasoning"] = json!({"effort": effort});
        }
        serde_json::to_vec(&body)
    }

    fn encode_evidence(
        &self,
        instruction: &str,
        source_locale: &str,
        evidence: &[crate::RequestEvidence],
    ) -> Result<Vec<u8>, serde_json::Error> {
        let input = serde_json::to_string(&WireInput {
            source_locale,
            evidence,
        })?;
        serde_json::to_vec(&WireRequest {
            model: &self.model,
            instructions: instruction,
            input,
            store: false,
            truncation: "disabled",
            max_output_tokens: self.max_output_tokens,
            reasoning: self.effort.as_deref().map(|effort| Reasoning { effort }),
        })
    }
}

impl ModelProvider for OpenAiConfig {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn route(&self) -> Route {
        Transport::OpenAiResponses.route("OPENAI_API_KEY")
    }

    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error> {
        Ok(wire_estimate(
            self.encode_evidence(
                request.instruction,
                request.source_locale,
                &[crate::RequestEvidence {
                    role: crate::EvidenceRole::Selection,
                    text: request.exact_scene.to_owned(),
                }],
            )?
            .len(),
        ))
    }

    fn estimate_editorial_tokens(
        &self,
        request: &EditorialRequest,
    ) -> Result<TokenEstimate, serde_json::Error> {
        Ok(wire_estimate(self.encode(request)?.len()))
    }

    fn encode_editorial_request(
        &self,
        request: &EditorialRequest,
    ) -> Result<Vec<u8>, serde_json::Error> {
        self.encode(request)
    }
}

fn wire_estimate(input_tokens: usize) -> TokenEstimate {
    TokenEstimate {
        input_tokens,
        method: "one_per_responses_json_utf8_byte",
    }
}

#[derive(Serialize)]
struct WireRequest<'a> {
    model: &'a str,
    instructions: &'a str,
    input: String,
    store: bool,
    truncation: &'static str,
    max_output_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<Reasoning<'a>>,
}

#[derive(Serialize)]
struct Reasoning<'a> {
    effort: &'a str,
}

#[derive(Serialize)]
struct WireInput<'a> {
    source_locale: &'a str,
    evidence: &'a [crate::RequestEvidence],
}

pub struct OpenAiProvider {
    client: Client,
    authorization: header::HeaderValue,
}

impl OpenAiProvider {
    pub fn valid_credential(api_key: &str) -> bool {
        !api_key.is_empty() && api_key.bytes().all(|byte| byte.is_ascii_graphic())
    }

    pub fn new(api_key: &str) -> Result<Self, OpenAiError> {
        if !Self::valid_credential(api_key) {
            return Err(OpenAiError::Credential);
        }
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {api_key}"))
            .map_err(|_| OpenAiError::Credential)?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(90))
            .build()
            .map_err(|_| OpenAiError::Client)?;
        Ok(Self {
            client,
            authorization,
        })
    }

    pub async fn send(&self, body: &[u8]) -> Attempt {
        let response = self
            .client
            .post(ENDPOINT)
            .header(header::AUTHORIZATION, self.authorization.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.to_vec())
            .send()
            .await;
        let mut response = match response {
            Ok(response) => response,
            Err(error) if error.is_connect() && !error.is_timeout() => {
                let mut attempt = Attempt::new(Outcome::ConnectionError);
                attempt.retry_after = Some(Duration::ZERO);
                return attempt;
            }
            Err(_) => return Attempt::new(Outcome::TransportError),
        };
        let status = response.status();
        let mut attempt = Attempt::new(Outcome::TransportError);
        attempt.metadata.http_status = Some(status.as_u16());
        attempt.metadata.request_id = identifier(
            response
                .headers()
                .get("x-request-id")
                .and_then(|value| value.to_str().ok()),
        );
        attempt.metadata.openai_response = response_metadata(response.headers());
        let retry_header = response.headers().get(header::RETRY_AFTER).cloned();
        let Some(bytes) = response_bytes(&mut response, &mut attempt, |_| {}).await else {
            return attempt;
        };
        if status.is_success() {
            decode_response(&mut attempt, &bytes);
        } else {
            attempt.metadata.outcome = Outcome::HttpError;
            attempt.metadata.pause_reason = pause_reason(status, &bytes);
            attempt.retry_after = retry_delay(status, retry_header.as_ref(), &bytes);
        }
        attempt
    }
}

fn response_metadata(headers: &header::HeaderMap) -> Option<OpenAiResponseMetadata> {
    let response_header = |name: &str| {
        let all = headers.get_all(name);
        let mut values = all.iter();
        let value = values.next()?.to_str().ok()?;
        values.next().is_none().then_some(value)
    };
    let window = |scope| {
        let window = RateLimitWindow {
            limit: response_header(&format!("x-ratelimit-limit-{scope}")).and_then(parse_counter),
            remaining: response_header(&format!("x-ratelimit-remaining-{scope}"))
                .and_then(parse_counter),
            reset_after: response_header(&format!("x-ratelimit-reset-{scope}"))
                .filter(|value| valid_reset_duration(value))
                .map(str::to_owned),
        };
        (window != RateLimitWindow::default()).then_some(window)
    };
    let metadata = OpenAiResponseMetadata {
        organization: identifier(response_header("openai-organization")),
        requests: window("requests"),
        tokens: window("tokens"),
        project_tokens: window("project-tokens"),
    };
    (metadata != OpenAiResponseMetadata::default()).then_some(metadata)
}

fn parse_counter(value: &str) -> Option<u64> {
    if value.bytes().all(|byte| byte.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn valid_reset_duration(mut value: &str) -> bool {
    if value.is_empty() || value.len() > 64 {
        return false;
    }
    while !value.is_empty() {
        let units_at = value
            .find(|ch: char| !ch.is_ascii_digit() && ch != '.')
            .unwrap_or(value.len());
        let (amount, rest) = value.split_at(units_at);
        let Some(after_unit) = ["ms", "us", "ns", "d", "h", "m", "s"]
            .iter()
            .find_map(|unit| rest.strip_prefix(unit))
        else {
            return false;
        };
        if amount.parse::<f64>().is_err() {
            return false;
        }
        value = after_unit;
    }
    true
}

pub(crate) fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

pub(crate) fn identifier(value: Option<&str>) -> Option<String> {
    value
        .filter(|value| valid_identifier(value))
        .map(str::to_owned)
}

fn pause_reason(status: StatusCode, bytes: &[u8]) -> Option<PauseReason> {
    match status {
        StatusCode::UNAUTHORIZED => Some(PauseReason::AuthorizationRequired),
        StatusCode::TOO_MANY_REQUESTS => {
            let failure: serde_json::Value = serde_json::from_slice(bytes).ok()?;
            let code = failure
                .pointer("/error/code")
                .and_then(|value| value.as_str());
            let kind = failure
                .pointer("/error/type")
                .and_then(|value| value.as_str());
            if matches!(kind, Some("insufficient_quota"))
                || matches!(
                    code,
                    Some("insufficient_quota" | "billing_hard_limit_reached")
                )
            {
                Some(PauseReason::AllowanceExhausted)
            } else if matches!(code, Some("rate_limit_exceeded" | "slow_down")) {
                Some(PauseReason::RateLimited)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn retry_delay(
    status: StatusCode,
    retry_after: Option<&header::HeaderValue>,
    bytes: &[u8],
) -> Option<Duration> {
    let retryable = match status {
        StatusCode::TOO_MANY_REQUESTS => {
            pause_reason(status, bytes) == Some(PauseReason::RateLimited)
        }
        StatusCode::INTERNAL_SERVER_ERROR
        | StatusCode::BAD_GATEWAY
        | StatusCode::SERVICE_UNAVAILABLE => true,
        _ => false,
    };
    if !retryable {
        return None;
    }
    match retry_after {
        Some(value) => Some(Duration::from_secs(value.to_str().ok()?.parse().ok()?)),
        None => Some(Duration::ZERO),
    }
}

#[derive(Deserialize)]
struct WireResponse {
    id: Option<String>,
    model: Option<String>,
    status: String,
    #[serde(default)]
    output: Vec<OutputItem>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OutputItem {
    Message {
        role: String,
        content: Vec<OutputContent>,
    },
    FunctionCall {
        call_id: String,
        name: String,
        #[serde(default)]
        arguments: String,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum OutputContent {
    OutputText {
        text: String,
    },
    Refusal,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct WireUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    input_tokens_details: Option<InputUsage>,
    output_tokens_details: Option<OutputUsage>,
}

#[derive(Deserialize)]
struct InputUsage {
    cached_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct OutputUsage {
    reasoning_tokens: Option<u64>,
}

pub(crate) fn decode_response(attempt: &mut Attempt, bytes: &[u8]) {
    let Ok(response) = serde_json::from_slice::<WireResponse>(bytes) else {
        attempt.metadata.outcome = Outcome::InvalidResponse;
        return;
    };
    attempt.metadata.response_id = identifier(response.id.as_deref());
    attempt.metadata.actual_model = identifier(response.model.as_deref());
    attempt.metadata.usage = response.usage.map(|usage| Usage {
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        total_tokens: usage.total_tokens,
        cached_input_tokens: usage
            .input_tokens_details
            .as_ref()
            .and_then(|details| details.cached_tokens),
        cache_write_tokens: usage
            .input_tokens_details
            .and_then(|details| details.cache_write_tokens),
        reasoning_output_tokens: usage
            .output_tokens_details
            .and_then(|details| details.reasoning_tokens),
    });
    attempt.metadata.outcome = match response.status.as_str() {
        "completed" => Outcome::Completed,
        "incomplete" => Outcome::Incomplete,
        "cancelled" => Outcome::Cancelled,
        "failed" => Outcome::ProviderFailed,
        _ => Outcome::InvalidResponse,
    };
    if attempt.metadata.outcome == Outcome::Incomplete {
        let mut parts = Vec::new();
        for item in response.output {
            if let OutputItem::Message { role, content } = item
                && role == "assistant"
            {
                parts.extend(content.into_iter().filter_map(|content| match content {
                    OutputContent::OutputText { text } => Some(text),
                    _ => None,
                }));
            }
        }
        attempt.partial = Some(parts.join("\n")).filter(|text| !text.trim().is_empty());
        return;
    }
    if attempt.metadata.outcome != Outcome::Completed {
        return;
    }
    let mut parts = Vec::new();
    for item in response.output {
        if let OutputItem::FunctionCall {
            call_id,
            name,
            arguments,
        } = item
        {
            attempt.tool_calls.push(ToolCall {
                id: call_id,
                name,
                arguments,
            });
        } else if let OutputItem::Message { role, content } = item
            && role == "assistant"
        {
            for content in content {
                match content {
                    OutputContent::OutputText { text } => parts.push(text),
                    OutputContent::Refusal => {
                        attempt.metadata.outcome = Outcome::Refused;
                        return;
                    }
                    OutputContent::Other => {}
                }
            }
        }
    }
    let text = parts.join("\n");
    if text.trim().is_empty() {
        // A turn that only calls tools has no text to return.
        if attempt.tool_calls.is_empty() {
            attempt.metadata.outcome = Outcome::InvalidResponse;
        }
    } else {
        attempt.output = Some(text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EvidenceRole, RequestEvidence};

    #[test]
    fn preview_counts_the_exact_wire_body_and_reserves_output() {
        let config = OpenAiConfig::new("example-model".into(), 4096, 1024).unwrap();
        let request = EditorialRequest {
            instruction: "Proofread the selection.".into(),
            source_locale: "fr-FR".into(),
            evidence: vec![RequestEvidence {
                role: EvidenceRole::Selection,
                text: "« Où ? »\r\n".into(),
            }],
        };
        let body = config.encode(&request).unwrap();
        assert_eq!(config.input_cap(), 2944);
        assert_eq!(
            config
                .estimate_editorial_tokens(&request)
                .unwrap()
                .input_tokens,
            body.len()
        );
        let wire: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(wire["store"], false);
        assert_eq!(wire["truncation"], "disabled");
        assert_eq!(wire["max_output_tokens"], 1024);
        let input: serde_json::Value =
            serde_json::from_str(wire["input"].as_str().unwrap()).unwrap();
        assert_eq!(input["evidence"][0]["text"], "« Où ? »\r\n");
        assert!(wire.get("reasoning").is_none());

        let config = config.with_effort(Some("low".into())).unwrap();
        let wire: serde_json::Value =
            serde_json::from_slice(&config.encode(&request).unwrap()).unwrap();
        assert_eq!(wire["reasoning"]["effort"], "low");
        assert!(matches!(
            config.with_effort(Some(String::new())),
            Err(OpenAiError::Effort)
        ));
    }

    #[test]
    fn usage_keeps_subsets_and_missing_counters_even_when_output_is_incomplete() {
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_response(&mut attempt, br#"{
            "id":"resp_fixture", "model":"fixture-model", "status":"completed",
            "output":[{"type":"reasoning"},{"type":"message", "role":"assistant",
                "content":[{"type":"output_text", "text":"Revised."}]}],
            "usage":{"input_tokens":120, "output_tokens":40, "total_tokens":160,
                "input_tokens_details":{"cached_tokens":60}, "output_tokens_details":{"reasoning_tokens":0}}
        }"#);
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output.as_deref(), Some("Revised."));
        assert_eq!(
            attempt.metadata.actual_model.as_deref(),
            Some("fixture-model")
        );
        assert_eq!(
            attempt.metadata.usage,
            Some(Usage {
                input_tokens: Some(120),
                output_tokens: Some(40),
                total_tokens: Some(160),
                cached_input_tokens: Some(60),
                cache_write_tokens: None,
                reasoning_output_tokens: Some(0),
            })
        );

        let mut failed = Attempt::new(Outcome::TransportError);
        decode_response(&mut failed, br#"{"status":"incomplete","usage":{"output_tokens":16},
            "output":[{"type":"message", "role":"assistant", "content":[{"type":"output_text", "text":"Partial"}]}]}"#);
        assert_eq!(failed.metadata.outcome, Outcome::Incomplete);
        assert!(failed.output.is_none());
        assert_eq!(failed.partial.as_deref(), Some("Partial"));
        assert_eq!(
            failed.metadata.usage,
            Some(Usage {
                output_tokens: Some(16),
                ..Usage::default()
            })
        );
    }

    #[test]
    fn response_headers_keep_organization_and_each_rate_window_independent() {
        let mut headers = header::HeaderMap::new();
        for (name, value) in [
            ("openai-organization", "org-fixture"),
            ("x-ratelimit-limit-requests", "60"),
            ("x-ratelimit-remaining-requests", "0"),
            ("x-ratelimit-reset-requests", "1.25s"),
            ("x-ratelimit-limit-tokens", "150000"),
            ("x-ratelimit-reset-tokens", "6m0s"),
            ("x-ratelimit-remaining-project-tokens", "19"),
            ("x-ratelimit-reset-project-tokens", "250ms"),
            ("authorization", "Bearer synthetic-value"),
        ] {
            headers.insert(name, header::HeaderValue::from_static(value));
        }
        let metadata = response_metadata(&headers).unwrap();
        assert_eq!(
            serde_json::to_value(metadata).unwrap(),
            serde_json::json!({
                "organization": "org-fixture",
                "requests": { "limit": 60, "remaining": 0, "reset_after": "1.25s" },
                "tokens": { "limit": 150000, "remaining": null, "reset_after": "6m0s" },
                "project_tokens": { "limit": null, "remaining": 19, "reset_after": "250ms" },
            })
        );
    }

    #[test]
    fn missing_malformed_overflowing_and_duplicate_headers_stay_unknown() {
        assert_eq!(response_metadata(&header::HeaderMap::new()), None);
        let mut headers = header::HeaderMap::new();
        for (name, value) in [
            ("openai-organization", "unstructured organization"),
            ("x-ratelimit-remaining-tokens", "-1"),
            ("x-ratelimit-reset-tokens", "7 minutes"),
            ("x-ratelimit-limit-project-tokens", "18446744073709551616"),
        ] {
            headers.insert(name, header::HeaderValue::from_static(value));
        }
        headers.append(
            "x-ratelimit-limit-requests",
            header::HeaderValue::from_static("30"),
        );
        headers.append(
            "x-ratelimit-limit-requests",
            header::HeaderValue::from_static("60"),
        );
        assert_eq!(response_metadata(&headers), None);
        let mut attempt = Attempt::new(Outcome::ConnectionError);
        attempt.metadata.openai_response = response_metadata(&headers);
        assert!(
            serde_json::to_value(&attempt.metadata)
                .unwrap()
                .get("openai_response")
                .is_none()
        );
    }

    #[test]
    fn retries_classify_explicit_rate_limit_and_honor_wait_without_retrying_quota() {
        let long = header::HeaderValue::from_static("60");
        let rate_limit = br#"{"error":{"code":"rate_limit_exceeded"}}"#;
        let quota =
            br#"{"error":{"type":"insufficient_quota","code":"billing_hard_limit_reached"}}"#;
        assert_eq!(
            retry_delay(StatusCode::TOO_MANY_REQUESTS, Some(&long), rate_limit),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            retry_delay(StatusCode::TOO_MANY_REQUESTS, None, quota),
            None
        );
        assert_eq!(retry_delay(StatusCode::GATEWAY_TIMEOUT, None, b""), None);
        assert_eq!(
            retry_delay(StatusCode::BAD_GATEWAY, None, b""),
            Some(Duration::ZERO)
        );
        assert_eq!(retry_delay(StatusCode::UNAUTHORIZED, None, b""), None);
        assert_eq!(
            pause_reason(StatusCode::UNAUTHORIZED, b""),
            Some(PauseReason::AuthorizationRequired)
        );
        assert_eq!(
            pause_reason(StatusCode::TOO_MANY_REQUESTS, quota),
            Some(PauseReason::AllowanceExhausted)
        );
        assert_eq!(
            pause_reason(StatusCode::TOO_MANY_REQUESTS, rate_limit),
            Some(PauseReason::RateLimited)
        );
        assert_eq!(pause_reason(StatusCode::TOO_MANY_REQUESTS, b""), None);
        assert_eq!(pause_reason(StatusCode::FORBIDDEN, b""), None);
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    use crate::tools::tests::{request, rounds, tools};
    use serde_json::Value;

    #[test]
    fn tool_requests_use_response_items_and_calls_complete_without_text() {
        let config = OpenAiConfig::new("example-model".into(), 4096, 1024).unwrap();
        let (request, tools, rounds) = (request(), tools(), rounds());
        let body: Value = serde_json::from_slice(
            &config
                .encode_tools(&ToolExchange {
                    request: &request,
                    tools: &tools,
                    rounds: &rounds,
                    allow_calls: true,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["tool_choice"], "auto");
        assert_eq!(body["store"], false);
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["input"][0]["role"], "user");
        assert_eq!(body["input"][1]["type"], "function_call");
        assert_eq!(body["input"].as_array().unwrap().len(), 7);

        let reply = json!({"id": "resp", "model": "example-model", "status": "completed", "output": [
            {"type": "reasoning", "summary": []},
            {"type": "function_call", "id": "fc", "call_id": "call_1", "name": "search_manuscript", "arguments": "{\"query\":\"quai\"}"}
        ]});
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_response(&mut attempt, reply.to_string().as_bytes());
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output, None);
        assert_eq!(attempt.tool_calls[0].id, "call_1");

        let empty = json!({"status": "completed", "output": []});
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_response(&mut attempt, empty.to_string().as_bytes());
        assert_eq!(attempt.metadata.outcome, Outcome::InvalidResponse);
    }
}
