//! OpenAI's ChatGPT plan route for open-source and locally hosted apps.
//! <https://developers.openai.com/siwc/token-sharing-open-source>

use super::{
    ClientRegistration, Distribution, OAuth, PlanProvider, Transport as Wire, error::PlanError,
};
use crate::{
    Attempt, EditorialRequest, ModelProvider, ModelRequest, Outcome, PauseReason, RequestEvidence,
    Route, StreamProgress, TokenEstimate, ToolCall, ToolExchange, Transport,
    execution::{EventLines, response_bytes},
    openai::{CONTEXT_RESERVE, decode_response, identifier, valid_identifier},
};
use reqwest::{Client, StatusCode, header};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;

const RESPONSES: &str = "https://api.openai.com/v1/responses";
/// The group of the tools that consult the book.
const NAMESPACE: &str = "book";
const MODELS: &str = "https://api.openai.com/v1/models";
/// Model entries can carry long instructions, so the list gets a larger cap
/// than other metadata.
const MAX_MODELS_BYTES: usize = 16 * 1024 * 1024;

/// Sign in with ChatGPT. OpenAI documents plan usage for open-source and
/// locally hosted apps; paid or remotely hosted apps need its separate
/// commercial process, so `Commercial` is not listed.
pub static OPENAI: PlanProvider = PlanProvider {
    id: "openai",
    name: "ChatGPT",
    connection: "chatgpt_plan",
    manage_usage_url: "https://chatgpt.com/settings/usage",
    distributions: &[Distribution::OpenSourceLocal],
    oauth: OAuth {
        issuer: "https://auth.openai.com",
        discovery: "https://auth.openai.com/.well-known/openid-configuration",
        authorize: "https://auth.openai.com/api/accounts/authorize",
        token: "https://auth.openai.com/api/accounts/oauth/token",
        resource: Some("https://api.openai.com/v1"),
        scopes: "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct",
        plan_scope: "chatgpt.tokens.use.direct",
        client: ClientRegistration::Dynamic {
            dynamic_client_id: "dynamic_agent_client",
            client_name_param: "agent_name_hint",
            host_id_param: "ext_agent_host_id",
        },
        callback_path: "/auth/callback",
        preferred_port: 1455,
        terminal_refresh: &[
            "invalid_grant",
            "invalid_refresh_token",
            "token_expired",
            "refresh_token_expired",
            "refresh_token_invalidated",
            "refresh_token_reused",
        ],
    },
    transport: Wire::OpenAiResponses,
};

/// A plan-funded request. The OpenAI plan route rejects `max_output_tokens`
/// and `truncation`, so the output reserve only bounds the input budget; it is
/// not sent as an enforced output cap.
pub struct PlanConfig {
    provider: &'static PlanProvider,
    model: String,
    context_window: usize,
    output_reserve: usize,
    /// The reasoning effort to request, or `None` for the model default.
    effort: Option<String>,
}

/// Effort levels are short lowercase words such as `low` or `high`.
pub(crate) fn valid_effort(effort: &str) -> bool {
    (1..=16).contains(&effort.len()) && effort.bytes().all(|byte| byte.is_ascii_lowercase())
}

impl PlanConfig {
    pub fn new(
        provider: &'static PlanProvider,
        model: String,
        context_window: usize,
        output_reserve: usize,
    ) -> Result<Self, PlanError> {
        if !valid_identifier(&model) {
            return Err(PlanError::Model);
        }
        if output_reserve < 16 {
            return Err(PlanError::OutputLimit);
        }
        if context_window
            .saturating_sub(output_reserve)
            .saturating_sub(CONTEXT_RESERVE)
            == 0
        {
            return Err(PlanError::Window);
        }
        Ok(Self {
            provider,
            model,
            context_window,
            output_reserve,
            effort: None,
        })
    }

    /// Requests a reasoning effort instead of the model default.
    pub fn with_effort(mut self, effort: Option<String>) -> Result<Self, PlanError> {
        if effort
            .as_deref()
            .is_some_and(|effort| !valid_effort(effort))
        {
            return Err(PlanError::Effort);
        }
        self.effort = effort;
        Ok(self)
    }

    pub fn input_cap(&self) -> usize {
        self.context_window - self.output_reserve - CONTEXT_RESERVE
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
        // The plainest form the plan documents: this request also goes out when it refused the
        // one with tools and a cache key.
        let Wire::OpenAiResponses = self.provider.transport;
        let mut body = json!({
            "model": self.model,
            "instructions": request.instruction,
            "input": [
                {"role": "user", "content": shared},
                {"role": "user", "content": prompt},
            ],
            "store": false,
            "stream": true,
        });
        if let Some(effort) = &self.effort {
            body["reasoning"] = json!({"effort": effort});
        }
        serde_json::to_vec(&body)
    }

    /// Encodes a request with read-only tools and the calls answered so far,
    /// in the streamed Responses format the plan expects: tools grouped in a namespace, and no
    /// explicit cache breakpoint, which its documentation does not name.
    pub fn encode_tools(&self, exchange: &ToolExchange<'_>) -> Result<Vec<u8>, serde_json::Error> {
        let Wire::OpenAiResponses = self.provider.transport;
        let (shared, prompt) = exchange.messages()?;
        let mut input = Vec::new();
        if let Some(shared) = &shared {
            input.push(json!({"role": "user", "content": shared}));
        }
        input.push(json!({"role": "user", "content": prompt}));
        input.extend(exchange.response_items().into_iter().map(|mut item| {
            if item["type"] == "function_call" {
                item["namespace"] = json!(NAMESPACE);
            }
            item
        }));
        if let Some(closing) = exchange.closing() {
            input.push(json!({"role": "user", "content": closing}));
        }
        let mut body = json!({
            "model": self.model,
            "instructions": exchange.request.instruction,
            "input": input,
            "tools": [{
                "type": "namespace",
                "name": NAMESPACE,
                "description": "Read-only tools that consult the author's book.",
                "tools": exchange.response_tools(),
            }],
            "tool_choice": exchange.choice(),
            "store": false,
            "stream": true,
        });
        if let Some(shared) = &shared {
            body["prompt_cache_key"] = json!(crate::cache::cache_key(&self.model, shared));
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
        evidence: &[RequestEvidence],
    ) -> Result<Vec<u8>, serde_json::Error> {
        let Wire::OpenAiResponses = self.provider.transport;
        let content = serde_json::to_string(&WireInput {
            source_locale,
            evidence,
        })?;
        serde_json::to_vec(&WireRequest {
            model: &self.model,
            instructions: instruction,
            input: [WireMessage {
                role: "user",
                content,
            }],
            store: false,
            stream: true,
            reasoning: self
                .effort
                .as_deref()
                .map(|effort| WireReasoning { effort }),
        })
    }
}

#[derive(Serialize)]
struct WireRequest<'a> {
    model: &'a str,
    instructions: &'a str,
    input: [WireMessage; 1],
    store: bool,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<WireReasoning<'a>>,
}

#[derive(Serialize)]
struct WireReasoning<'a> {
    effort: &'a str,
}

#[derive(Serialize)]
struct WireMessage {
    role: &'static str,
    content: String,
}

#[derive(Serialize)]
struct WireInput<'a> {
    source_locale: &'a str,
    evidence: &'a [RequestEvidence],
}

fn wire_estimate(input_tokens: usize) -> TokenEstimate {
    TokenEstimate {
        input_tokens,
        method: "one_per_responses_json_utf8_byte",
    }
}

impl ModelProvider for PlanConfig {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn route(&self) -> Route {
        Transport::Subscription.route(self.provider.connection)
    }

    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error> {
        Ok(wire_estimate(
            self.encode_evidence(
                request.instruction,
                request.source_locale,
                &[RequestEvidence {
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

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PlanModel {
    pub slug: String,
    pub display_name: String,
    /// The context window the provider reports for the model, if any.
    pub context_window: Option<usize>,
    /// Effort levels the provider reports for the model, in its order.
    pub reasoning_levels: Vec<String>,
    /// The model's default effort, when reported.
    pub default_reasoning: Option<String>,
}

/// An authorized client for a provider's plan route.
pub struct PlanClient {
    provider: &'static PlanProvider,
    client: Client,
    authorization: header::HeaderValue,
}

impl PlanClient {
    pub fn new(provider: &'static PlanProvider, access_token: &str) -> Result<Self, PlanError> {
        if access_token.is_empty() || !access_token.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(PlanError::SignInRequired(provider.name));
        }
        let mut authorization = header::HeaderValue::from_str(&format!("Bearer {access_token}"))
            .map_err(|_| PlanError::SignInRequired(provider.name))?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|_| PlanError::Client)?;
        Ok(Self {
            provider,
            client,
            authorization,
        })
    }

    pub async fn send(&self, body: &[u8]) -> Attempt {
        self.send_observed(body, &StreamProgress::default()).await
    }

    /// Sends a request and counts reasoning and answer deltas in `progress`
    /// as the event stream arrives.
    pub async fn send_observed(&self, body: &[u8], progress: &StreamProgress) -> Attempt {
        let Wire::OpenAiResponses = self.provider.transport;
        let response = self
            .client
            .post(RESPONSES)
            .header(header::AUTHORIZATION, self.authorization.clone())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "text/event-stream")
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
        let retry_header = response
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
            .map(Duration::from_secs);
        let mut events = EventLines::default();
        let observe = |chunk: &[u8]| {
            events.feed(chunk, |event| {
                match event.get("type").and_then(Value::as_str) {
                    Some(
                        "response.output_text.delta" | "response.function_call_arguments.delta",
                    ) => progress.add_output(),
                    Some(
                        "response.reasoning_text.delta" | "response.reasoning_summary_text.delta",
                    ) => progress.add_reasoning(),
                    _ => {}
                }
            });
        };
        let Some(bytes) = response_bytes(&mut response, &mut attempt, observe).await else {
            return attempt;
        };
        if status.is_success() {
            decode_stream(&mut attempt, &bytes);
        } else {
            attempt.metadata.outcome = Outcome::HttpError;
            let value = serde_json::from_slice(&bytes).unwrap_or_default();
            apply_failure(&mut attempt, &value, Some(status), retry_header);
        }
        attempt
    }

    pub async fn models(&self) -> Result<Vec<PlanModel>, PlanError> {
        let Wire::OpenAiResponses = self.provider.transport;
        let mut response = self
            .client
            .get(MODELS)
            .header(header::AUTHORIZATION, self.authorization.clone())
            .send()
            .await
            .map_err(|_| PlanError::Network)?;
        match response.status() {
            status if status.is_success() => {}
            StatusCode::UNAUTHORIZED => return Err(PlanError::SignInRequired(self.provider.name)),
            status if status.is_server_error() => return Err(PlanError::Network),
            status => return Err(PlanError::ModelsRefused(status.as_u16())),
        }
        let bytes = super::auth::read_limited(&mut response, MAX_MODELS_BYTES)
            .await
            .map_err(|error| match error {
                PlanError::Network => PlanError::Network,
                _ => PlanError::Models("response too large"),
            })?;
        decode_models(&bytes)
    }
}

/// Reads the documented `models` array and skips entries it cannot use, so
/// unrelated fields or new entry shapes do not hide the usable models.
fn decode_models(bytes: &[u8]) -> Result<Vec<PlanModel>, PlanError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| PlanError::Models("not JSON"))?;
    let entries = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or(PlanError::Models("no models array"))?;
    Ok(entries
        .iter()
        .filter(|entry| entry.get("visibility").and_then(Value::as_str) == Some("list"))
        .filter_map(|entry| {
            let slug = entry.get("slug").and_then(Value::as_str)?;
            if !valid_identifier(slug) {
                return None;
            }
            let display_name = entry
                .get("display_name")
                .and_then(Value::as_str)
                .filter(|name| !name.trim().is_empty() && name.len() <= 200)
                .unwrap_or(slug);
            let context_window = entry
                .get("context_window")
                .and_then(Value::as_u64)
                .and_then(|window| usize::try_from(window).ok())
                .filter(|window| *window > 0);
            let reasoning_levels = entry
                .get("supported_reasoning_levels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|level| {
                    level
                        .as_str()
                        .or_else(|| level.get("effort").and_then(Value::as_str))
                })
                .filter(|level| valid_effort(level))
                .map(str::to_owned)
                .collect();
            let default_reasoning = entry
                .get("default_reasoning_level")
                .and_then(Value::as_str)
                .filter(|level| valid_effort(level))
                .map(str::to_owned);
            Some(PlanModel {
                slug: slug.to_owned(),
                display_name: display_name.to_owned(),
                context_window,
                reasoning_levels,
                default_reasoning,
            })
        })
        .collect())
}

fn error_code(value: &Value) -> Option<String> {
    value
        .pointer("/error/code")
        .or_else(|| value.pointer("/response/error/code"))
        .or_else(|| value.get("code"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Maps documented plan errors to pauses and retries. Plan usage errors never
/// fall back to another billing route.
fn apply_failure(
    attempt: &mut Attempt,
    error: &Value,
    status: Option<StatusCode>,
    retry_after: Option<Duration>,
) {
    let code = error_code(error);
    // The name of a field, never the provider's text, which could quote the request.
    let is_field = |name: &&str| {
        let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"_.[]-".contains(&byte);
        (1..=120).contains(&name.len()) && name.bytes().all(is_plain)
    };
    attempt.metadata.rejected_param = error
        .pointer("/error/param")
        .or_else(|| error.pointer("/response/error/param"))
        .or_else(|| error.get("param"))
        .and_then(Value::as_str)
        .filter(is_field)
        .map(str::to_owned);
    let (pause, retry) = match code.as_deref() {
        Some("subscription_sharing_usage_limit_exceeded") => {
            (Some(PauseReason::AllowanceExhausted), false)
        }
        Some("subscription_sharing_user_not_eligible") => {
            (Some(PauseReason::EntitlementUnavailable), false)
        }
        Some(
            "subscription_sharing_invalid_user"
            | "chatpass_v2_scope_not_authorized"
            | "chatpass_v2_invalid_authorization_context",
        ) => (Some(PauseReason::AuthorizationRequired), false),
        Some(
            "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable",
        ) => (None, true),
        Some(
            "subscription_sharing_unsupported_capability"
            | "subscription_sharing_route_not_supported",
        ) => (None, false),
        _ => match status {
            Some(StatusCode::UNAUTHORIZED) => (Some(PauseReason::AuthorizationRequired), false),
            Some(StatusCode::FORBIDDEN) => (Some(PauseReason::EntitlementUnavailable), false),
            Some(StatusCode::TOO_MANY_REQUESTS) => (Some(PauseReason::RateLimited), false),
            Some(
                StatusCode::INTERNAL_SERVER_ERROR
                | StatusCode::BAD_GATEWAY
                | StatusCode::SERVICE_UNAVAILABLE,
            ) => (None, true),
            _ => (None, false),
        },
    };
    attempt.metadata.pause_reason = pause;
    if retry {
        attempt.retry_after = Some(retry_after.unwrap_or(Duration::ZERO));
    }
}

/// Decodes a complete server-sent event stream. Only `response.completed`
/// counts as success; a stream that ends without a terminal event fails.
fn decode_stream(attempt: &mut Attempt, bytes: &[u8]) {
    let Ok(text) = std::str::from_utf8(bytes) else {
        attempt.metadata.outcome = Outcome::InvalidResponse;
        return;
    };
    let text = text.replace("\r\n", "\n");
    let mut deltas = String::new();
    // The plan may close the stream with an empty output list, so calls are
    // read from the items as they finish.
    let mut calls = Vec::new();
    for event in text.split("\n\n") {
        let data = event
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(|data| data.strip_prefix(' ').unwrap_or(data))
            .collect::<Vec<_>>()
            .join("\n");
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(&data) else {
            attempt.metadata.outcome = Outcome::InvalidResponse;
            return;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("response.output_item.done") => {
                let item = value.get("item");
                let field = |key| item.and_then(|item| item.get(key)).and_then(Value::as_str);
                if field("type") == Some("function_call")
                    && let (Some(id), Some(name)) = (field("call_id"), field("name"))
                {
                    calls.push(ToolCall {
                        id: id.to_owned(),
                        name: name.to_owned(),
                        arguments: field("arguments").unwrap_or_default().to_owned(),
                    });
                }
            }
            Some("response.output_text.delta") => {
                if let Some(delta) = value.get("delta").and_then(Value::as_str) {
                    deltas.push_str(delta);
                }
            }
            Some("response.completed" | "response.incomplete") => {
                let Some(response) = value.get("response") else {
                    attempt.metadata.outcome = Outcome::InvalidResponse;
                    return;
                };
                let completed = response.get("status").and_then(Value::as_str) == Some("completed");
                decode_response(attempt, response.to_string().as_bytes());
                if attempt.metadata.outcome == Outcome::Incomplete
                    && attempt.partial.is_none()
                    && !deltas.trim().is_empty()
                {
                    attempt.partial = Some(std::mem::take(&mut deltas));
                }
                if completed && attempt.tool_calls.is_empty() && !calls.is_empty() {
                    attempt.tool_calls = calls;
                    if attempt.metadata.outcome == Outcome::InvalidResponse
                        && deltas.trim().is_empty()
                    {
                        attempt.metadata.outcome = Outcome::Completed;
                    }
                }
                if completed
                    && attempt.metadata.outcome == Outcome::InvalidResponse
                    && !deltas.trim().is_empty()
                {
                    attempt.metadata.outcome = Outcome::Completed;
                    attempt.output = Some(deltas);
                }
                return;
            }
            Some("response.failed") => {
                let response = value.get("response");
                if let Some(response) = response {
                    decode_response(attempt, response.to_string().as_bytes());
                }
                attempt.metadata.outcome = Outcome::ProviderFailed;
                attempt.output = None;
                apply_failure(attempt, &value, None, None);
                return;
            }
            Some("error") => {
                attempt.metadata.outcome = Outcome::ProviderFailed;
                apply_failure(attempt, &value, None, None);
                return;
            }
            _ => {}
        }
    }
    attempt.metadata.outcome = Outcome::TransportError;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EvidenceRole, Usage};

    fn event(value: Value) -> String {
        format!(
            "event: {}\ndata: {value}\n\n",
            value["type"].as_str().unwrap()
        )
    }

    fn completed(output: Value) -> String {
        event(serde_json::json!({
            "type": "response.completed",
            "response": {
                "id": "resp_fixture",
                "model": "gpt-fixture",
                "status": "completed",
                "output": output,
                "usage": {
                    "input_tokens": 40,
                    "output_tokens": 7,
                    "total_tokens": 47,
                    "input_tokens_details": { "cached_tokens": 8, "cache_write_tokens": 30 },
                    "output_tokens_details": { "reasoning_tokens": 2 }
                }
            }
        }))
    }

    fn delta(text: &str) -> String {
        event(serde_json::json!({ "type": "response.output_text.delta", "delta": text }))
    }

    fn decoded(stream: &str) -> Attempt {
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_stream(&mut attempt, stream.as_bytes());
        attempt
    }

    #[test]
    fn plan_request_streams_without_storage_or_rejected_fields() {
        let config = PlanConfig::new(&OPENAI, "gpt-fixture".into(), 8192, 1024).unwrap();
        let request = EditorialRequest {
            instruction: "Revise the selection.".into(),
            source_locale: "fr-FR".into(),
            evidence: vec![RequestEvidence {
                role: EvidenceRole::Selection,
                text: "« Où ? »".into(),
            }],
        };
        let wire: Value = serde_json::from_slice(&config.encode(&request).unwrap()).unwrap();
        assert_eq!(wire["store"], false);
        assert_eq!(wire["stream"], true);
        assert_eq!(wire["model"], "gpt-fixture");
        assert_eq!(wire["instructions"], "Revise the selection.");
        assert_eq!(wire["input"][0]["role"], "user");
        assert!(
            wire["input"][0]["content"]
                .as_str()
                .unwrap()
                .contains("« Où ? »")
        );
        for rejected in [
            "max_output_tokens",
            "truncation",
            "temperature",
            "metadata",
            "user",
            "previous_response_id",
            "background",
        ] {
            assert!(wire.get(rejected).is_none(), "{rejected}");
        }
        assert_eq!(config.input_cap(), 8192 - 1024 - 128);
        let route = config.route();
        assert_eq!(
            route.billing_mode,
            crate::BillingMode::SubscriptionAllowance
        );
        assert_eq!(route.auth_mode, crate::AuthMode::OfficialOAuth);
        assert_eq!(route.connection, "chatgpt_plan");
        assert!(matches!(
            PlanConfig::new(&OPENAI, "bad model".into(), 8192, 1024),
            Err(PlanError::Model)
        ));
    }

    #[test]
    fn completed_stream_returns_text_and_usage() {
        let output = serde_json::json!([{
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "output_text", "text": "{\"replacement\":\"Bonjour\"}" }]
        }]);
        let attempt = decoded(&format!(
            "{}{}{}data: [DONE]\n\n",
            delta("{\"replacement\":"),
            delta("\"Bonjour\"}"),
            completed(output)
        ));
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(
            attempt.output.as_deref(),
            Some("{\"replacement\":\"Bonjour\"}")
        );
        assert_eq!(
            attempt.metadata.response_id.as_deref(),
            Some("resp_fixture")
        );
        assert_eq!(
            attempt.metadata.actual_model.as_deref(),
            Some("gpt-fixture")
        );
        assert_eq!(
            attempt.metadata.usage,
            Some(Usage {
                input_tokens: Some(40),
                output_tokens: Some(7),
                cached_input_tokens: Some(8),
                cache_write_tokens: Some(30),
                reasoning_output_tokens: Some(2),
                total_tokens: Some(47),
            })
        );
    }

    #[test]
    fn deltas_cover_a_completed_event_without_output_items() {
        let attempt = decoded(&format!(
            "{}{}",
            delta("Bon").replace('\n', "\r\n"),
            completed(serde_json::json!([])).replace("\n", "\r\n")
        ));
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output.as_deref(), Some("Bon"));
    }

    #[test]
    fn interrupted_or_refused_streams_do_not_complete() {
        let interrupted = decoded(&delta("partial"));
        assert_eq!(interrupted.metadata.outcome, Outcome::TransportError);
        assert!(interrupted.output.is_none());
        assert!(interrupted.retry_after.is_none());
        let refused = decoded(&completed(serde_json::json!([{
            "type": "message",
            "role": "assistant",
            "content": [{ "type": "refusal", "refusal": "No." }]
        }])));
        assert_eq!(refused.metadata.outcome, Outcome::Refused);
        assert_eq!(
            decoded("data: {not json}\n\n").metadata.outcome,
            Outcome::InvalidResponse
        );
        let cut = event(serde_json::json!({
            "type": "response.incomplete",
            "response": { "status": "incomplete", "output": [] }
        }));
        let incomplete = decoded(&(delta("partial") + &cut));
        assert_eq!(incomplete.metadata.outcome, Outcome::Incomplete);
        assert!(incomplete.output.is_none());
        assert_eq!(incomplete.partial.as_deref(), Some("partial"));
    }

    #[test]
    fn mid_stream_plan_errors_pause_or_retry_without_fallback() {
        let failed = |code: &str| {
            decoded(&format!(
                "{}{}",
                delta("partial"),
                event(serde_json::json!({
                    "type": "response.failed",
                    "response": { "status": "failed", "output": [], "error": { "code": code } }
                }))
            ))
        };
        let exhausted = failed("subscription_sharing_usage_limit_exceeded");
        assert_eq!(exhausted.metadata.outcome, Outcome::ProviderFailed);
        assert_eq!(
            exhausted.metadata.pause_reason,
            Some(PauseReason::AllowanceExhausted)
        );
        assert!(exhausted.retry_after.is_none());
        assert!(exhausted.output.is_none());
        let unavailable = failed("subscription_sharing_usage_unavailable");
        assert_eq!(unavailable.metadata.pause_reason, None);
        assert_eq!(unavailable.retry_after, Some(Duration::ZERO));
        let error = decoded(&event(serde_json::json!({
            "type": "error",
            "code": "subscription_sharing_user_not_eligible"
        })));
        assert_eq!(error.metadata.outcome, Outcome::ProviderFailed);
        assert_eq!(
            error.metadata.pause_reason,
            Some(PauseReason::EntitlementUnavailable)
        );
    }

    #[test]
    fn admission_errors_follow_the_documented_codes_then_status() {
        let mapped = |code: Option<&str>, status: StatusCode| {
            let mut attempt = Attempt::new(Outcome::HttpError);
            apply_failure(
                &mut attempt,
                &code.map_or(
                    Value::Null,
                    |code| serde_json::json!({ "error": { "code": code } }),
                ),
                Some(status),
                Some(Duration::from_secs(2)),
            );
            (attempt.metadata.pause_reason, attempt.retry_after)
        };
        assert_eq!(
            mapped(
                Some("subscription_sharing_usage_limit_exceeded"),
                StatusCode::TOO_MANY_REQUESTS
            ),
            (Some(PauseReason::AllowanceExhausted), None)
        );
        assert_eq!(
            mapped(
                Some("subscription_sharing_invalid_user"),
                StatusCode::UNAUTHORIZED
            ),
            (Some(PauseReason::AuthorizationRequired), None)
        );
        assert_eq!(
            mapped(
                Some("subscription_sharing_unsupported_capability"),
                StatusCode::BAD_REQUEST
            ),
            (None, None)
        );
        assert_eq!(
            mapped(None, StatusCode::FORBIDDEN),
            (Some(PauseReason::EntitlementUnavailable), None)
        );
        assert_eq!(
            mapped(None, StatusCode::SERVICE_UNAVAILABLE),
            (None, Some(Duration::from_secs(2)))
        );
        assert_eq!(
            error_code(&serde_json::json!({ "detail": "blocked" })),
            None
        );
        let mut rejected = Attempt::new(Outcome::HttpError);
        apply_failure(
            &mut rejected,
            &serde_json::json!({ "error": {
                "code": "subscription_sharing_unsupported_capability",
                "param": "reasoning.effort"
            }}),
            Some(StatusCode::BAD_REQUEST),
            None,
        );
        let refused = |attempt: &Attempt| attempt.metadata.rejected_param.clone();
        assert_eq!(refused(&rejected).as_deref(), Some("reasoning.effort"));
        assert!(rejected.retry_after.is_none());
        for (param, kept) in [
            ("input[0].content[0].prompt_cache_breakpoint", true),
            ("Jeanne monte au phare", false),
        ] {
            let error = serde_json::json!({ "error": { "code": "unknown", "param": param } });
            let mut attempt = Attempt::new(Outcome::HttpError);
            apply_failure(&mut attempt, &error, Some(StatusCode::BAD_REQUEST), None);
            assert_eq!(refused(&attempt).as_deref(), kept.then_some(param));
        }
    }

    #[test]
    fn effort_is_sent_only_when_chosen() {
        let request = EditorialRequest {
            instruction: "Revise.".into(),
            source_locale: "en".into(),
            evidence: Vec::new(),
        };
        let config = PlanConfig::new(&OPENAI, "gpt-fixture".into(), 8192, 1024).unwrap();
        let wire: Value = serde_json::from_slice(&config.encode(&request).unwrap()).unwrap();
        assert!(wire.get("reasoning").is_none());
        let config = config.with_effort(Some("high".into())).unwrap();
        let wire: Value = serde_json::from_slice(&config.encode(&request).unwrap()).unwrap();
        assert_eq!(wire["reasoning"]["effort"], "high");
        assert!(matches!(
            PlanConfig::new(&OPENAI, "gpt-fixture".into(), 8192, 1024)
                .unwrap()
                .with_effort(Some("High; drop".into())),
            Err(PlanError::Effort)
        ));
    }

    #[test]
    fn model_discovery_keeps_listed_models() {
        let models = decode_models(
            br#"{"models":[
                {"slug":"gpt-fixture","display_name":"GPT Fixture","visibility":"list",
                 "context_window":272000,"base_instructions":"long","priority":1,
                 "default_reasoning_level":"medium",
                 "supported_reasoning_levels":[{"effort":"low","description":"Fast"},"high","Bad!"]},
                {"slug":"hidden","display_name":"Hidden","visibility":"hide"},
                {"slug":"bad slug","visibility":"list"},
                {"slug":"plain","visibility":"list","display_name":null},
                {"visibility":"list"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            models,
            [
                PlanModel {
                    slug: "gpt-fixture".into(),
                    display_name: "GPT Fixture".into(),
                    context_window: Some(272_000),
                    reasoning_levels: vec!["low".into(), "high".into()],
                    default_reasoning: Some("medium".into()),
                },
                PlanModel {
                    slug: "plain".into(),
                    display_name: "plain".into(),
                    context_window: None,
                    reasoning_levels: Vec::new(),
                    default_reasoning: None,
                }
            ]
        );
        assert!(matches!(
            decode_models(b"{}"),
            Err(PlanError::Models("no models array"))
        ));
        assert!(matches!(
            decode_models(b"<html>"),
            Err(PlanError::Models("not JSON"))
        ));
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;

    #[test]
    fn a_plan_request_with_the_book_groups_its_tools_and_has_no_breakpoint() {
        let evidence = |role, text: &str| RequestEvidence {
            role,
            text: text.into(),
        };
        let request = EditorialRequest {
            instruction: "Revise.".into(),
            source_locale: "fr-FR".into(),
            evidence: vec![
                evidence(crate::EvidenceRole::Manuscript, "Chapter 1"),
                evidence(crate::EvidenceRole::Selection, "Le quai."),
            ],
        };
        let call = ToolCall {
            id: "call_1".into(),
            name: "read_scene".into(),
            arguments: "{}".into(),
        };
        let exchange = ToolExchange {
            request: &request,
            tools: &[crate::ToolSpec {
                name: "read_scene",
                description: "Read a scene.",
                parameters: json!({"type": "object"}),
            }],
            rounds: &[crate::ToolRound {
                calls: vec![call],
                results: vec!["La pluie.".into()],
            }],
            allow_calls: true,
        };
        let model = "gpt-6.2-sol";
        let config = PlanConfig::new(&crate::subscription::OPENAI, model.into(), 8192, 1024);
        let config = config.unwrap();
        let wire = config.encode_tools(&exchange).unwrap();
        let body: Value = serde_json::from_slice(&wire).unwrap();
        assert_eq!(body["tools"][0]["type"], "namespace");
        assert_eq!(body["tools"][0]["tools"][0]["name"], "read_scene");
        assert_eq!(body["input"][2]["namespace"], body["tools"][0]["name"]);
        assert_eq!(body["input"][3]["type"], "function_call_output");
        assert!(body["input"][3].get("namespace").is_none());
        assert!(body["prompt_cache_key"].is_string());
        // The book opens the request, and is the same text for another task.
        let mut other = request.clone();
        other.evidence[1].text = "La cale.".into();
        let other = config.encode_tools(&ToolExchange {
            request: &other,
            rounds: &[],
            ..exchange
        });
        let other: Value = serde_json::from_slice(&other.unwrap()).unwrap();
        for part in ["instructions", "tools", "prompt_cache_key"] {
            assert_eq!(body[part], other[part], "{part}");
        }
        assert_eq!(body["input"][0], other["input"][0]);
        // Without tools, the request holds only what the plan documents.
        let plain = config.encode(&request).unwrap();
        let plain: Value = serde_json::from_slice(&plain).unwrap();
        assert!(plain.get("prompt_cache_key").is_none() && plain.get("tools").is_none());
        for body in [&body, &plain] {
            assert_eq!(body["input"][0]["role"], "user");
            assert!(!body.to_string().contains("breakpoint"));
            assert!(
                body["input"][0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Chapter 1")
            );
            assert!(
                body["input"][1]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Le quai.")
            );
        }
    }

    #[test]
    fn streamed_plan_calls_survive_an_empty_final_output() {
        let event = |value: Value| {
            format!(
                "event: {}\ndata: {value}\n\n",
                value["type"].as_str().unwrap()
            )
        };
        let stream = [
            event(json!({"type": "response.function_call_arguments.delta", "delta": "{"})),
            event(json!({"type": "response.output_item.done", "item": {
                "type": "function_call", "call_id": "call_9", "name": "read_scene", "arguments": "{\"chapter\":2}"
            }})),
            event(json!({"type": "response.completed", "response": {"status": "completed", "output": []}})),
        ]
        .concat();
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_stream(&mut attempt, stream.as_bytes());
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output, None);
        assert_eq!(
            attempt.tool_calls,
            [ToolCall {
                id: "call_9".into(),
                name: "read_scene".into(),
                arguments: r#"{"chapter":2}"#.into(),
            }]
        );
    }
}
