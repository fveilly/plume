use crate::{
    Attempt, EditorialRequest, ModelProvider, ModelRequest, Outcome, PauseReason, Route,
    StreamProgress, TokenEstimate, ToolCall, ToolExchange, Transport, Usage,
    execution::{EventLines, response_bytes},
    openai::{CONTEXT_RESERVE, identifier},
    tools::CallFragments,
};
use reqwest::{Client, ClientBuilder, Url, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    net::IpAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LocalError {
    #[error(
        "specify an HTTP origin with a numeric loopback address, such as http://127.0.0.1:8080"
    )]
    Endpoint,
    #[error("specify the llama.cpp model name or configured alias")]
    Model,
    #[error(
        "the local context window must leave room for input after output and a 128-token overhead reserve"
    )]
    Window,
    #[error("could not initialize the loopback HTTP client")]
    Client,
    #[error("enter the server's API key without spaces, up to 4096 characters")]
    ApiKey,
    #[error("could not read or write the local server API key: {0}")]
    Storage(std::io::Error),
    #[error("the saved local server API key is unreadable; save it again")]
    CorruptKey,
    #[error("choose a supported reasoning effort")]
    Effort,
    #[error("could not reach the local server; check that it is running at this address")]
    Unreachable,
    #[error("the local server refused the request; save its API key and try again")]
    Unauthorized,
    #[error("the local server refused to list its models (HTTP {0})")]
    ModelsRefused(u16),
    #[error("the local server returned an unusable model list: {0}")]
    Models(&'static str),
}

/// Model lists are small; this bounds what a misbehaving server can make Plume buffer.
const MAX_DISCOVERY_BYTES: usize = 4 * 1024 * 1024;
const MAX_MODELS: usize = 500;
/// How long a server may send nothing. A model that keeps writing may take as long as it needs:
/// the output limit is what ends it.
const SILENCE: Duration = Duration::from_secs(300);
/// Context windows outside this range are treated as unreported.
const CONTEXT_RANGE: std::ops::RangeInclusive<u64> = 130..=16_777_216;

/// A model a local OpenAI-compatible server lists at `GET /v1/models`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LocalModel {
    pub id: String,
    /// The context window the server reports for this model, if any. A loaded
    /// runtime size (llama.cpp `/props`) wins over a training size.
    pub context_window: Option<usize>,
}

/// Lists the models a numeric-loopback server offers, with the context window
/// it reports. Sends the API key, if any, as a bearer token. Never follows
/// redirects or proxies, and never sends manuscript text.
pub async fn list_local_models(
    origin: &str,
    api_key: Option<&ApiKey>,
) -> Result<Vec<LocalModel>, LocalError> {
    let origin = loopback_origin(origin)?;
    let client = loopback_client(|client| client.timeout(Duration::from_secs(15)))?;
    let authorization = api_key.map(ApiKey::header).transpose()?;
    let get = |path: &str| {
        let mut url = origin.clone();
        url.set_path(path);
        let mut request = client.get(url);
        if let Some(authorization) = &authorization {
            request = request.header(header::AUTHORIZATION, authorization.clone());
        }
        request.send()
    };
    let mut response = get("/v1/models")
        .await
        .map_err(|_| LocalError::Unreachable)?;
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err(LocalError::Unauthorized),
        status => return Err(LocalError::ModelsRefused(status)),
    }
    let bytes = read_limited(&mut response).await?;
    let mut models = decode_models(&bytes)?;
    // llama.cpp serves one model and reports its loaded context at `/props`.
    // Other servers answer 404 there; any failure leaves the list as it is.
    if let [model] = models.as_mut_slice()
        && let Ok(mut response) = get("/props").await
        && response.status().is_success()
        && let Ok(bytes) = read_limited(&mut response).await
        && let Some(window) = runtime_context(&bytes)
    {
        model.context_window = Some(window);
    }
    Ok(models)
}

async fn read_limited(response: &mut reqwest::Response) -> Result<Vec<u8>, LocalError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| LocalError::Unreachable)?
    {
        if chunk.len() > MAX_DISCOVERY_BYTES - bytes.len() {
            return Err(LocalError::Models("response too large"));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn context_value(value: Option<&Value>) -> Option<usize> {
    value
        .and_then(Value::as_u64)
        .filter(|window| CONTEXT_RANGE.contains(window))
        .and_then(|window| usize::try_from(window).ok())
}

/// Reads the OpenAI `data` array and skips entries it cannot use. Context
/// fields differ by server: `context_length` and `context_window` (several
/// runners), `max_model_len` (vLLM), `contextMax` (Strata's catalog naming),
/// `meta.n_ctx` / `meta.n_ctx_train` (llama.cpp).
fn decode_models(bytes: &[u8]) -> Result<Vec<LocalModel>, LocalError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| LocalError::Models("not JSON"))?;
    let entries = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or(LocalError::Models("no data array"))?;
    let mut models: Vec<LocalModel> = Vec::new();
    for entry in entries {
        let Some(id) = entry.get("id").and_then(Value::as_str).filter(|id| {
            !id.trim().is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)
        }) else {
            continue;
        };
        if models.iter().any(|model| model.id == id) {
            continue;
        }
        let meta = entry.get("meta");
        let context_window = [
            "context_length",
            "context_window",
            "max_model_len",
            "max_context_length",
            "contextMax",
        ]
        .into_iter()
        .find_map(|key| context_value(entry.get(key)))
        .or_else(|| context_value(meta.and_then(|meta| meta.get("n_ctx"))))
        .or_else(|| context_value(meta.and_then(|meta| meta.get("n_ctx_train"))));
        models.push(LocalModel {
            id: id.to_owned(),
            context_window,
        });
        if models.len() == MAX_MODELS {
            break;
        }
    }
    Ok(models)
}

/// The loaded context size from llama.cpp's `/props`.
fn runtime_context(bytes: &[u8]) -> Option<usize> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    context_value(
        value
            .get("default_generation_settings")
            .and_then(|settings| settings.get("n_ctx")),
    )
    .or_else(|| context_value(value.get("n_ctx")))
}

/// Checks that `origin` is a numeric loopback HTTP origin Plume may call.
pub fn validate_local_endpoint(origin: &str) -> Result<(), LocalError> {
    loopback_origin(origin).map(|_| ())
}

/// The output budget Plume reserves when the author leaves it to the server's
/// context window: a quarter of the window, at most 32,768 tokens, so reasoning
/// models have room to think and most of the window stays for input.
pub fn default_output_tokens(context_window: usize) -> usize {
    (context_window / 4).min(32_768)
}

fn loopback_origin(origin: &str) -> Result<Url, LocalError> {
    let origin = Url::parse(origin).map_err(|_| LocalError::Endpoint)?;
    if origin.scheme() != "http"
        || !origin
            .host_str()
            .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok())
            .is_some_and(|host| host.is_loopback())
        || !origin.username().is_empty()
        || origin.password().is_some()
        || origin.path() != "/"
        || origin.query().is_some()
        || origin.fragment().is_some()
    {
        return Err(LocalError::Endpoint);
    }
    Ok(origin)
}

fn loopback_client(
    limit: impl FnOnce(ClientBuilder) -> ClientBuilder,
) -> Result<Client, LocalError> {
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5));
    limit(client).build().map_err(|_| LocalError::Client)
}

/// A bearer key for a local OpenAI-compatible server. Its `Debug` output never
/// shows the key.
#[derive(Clone)]
pub struct ApiKey(String);

impl ApiKey {
    pub fn new(key: &str) -> Result<Self, LocalError> {
        let key = key.trim();
        if key.is_empty() || key.len() > 4096 || !key.bytes().all(|byte| byte.is_ascii_graphic()) {
            return Err(LocalError::ApiKey);
        }
        Ok(Self(key.to_owned()))
    }

    /// A label that tells saved keys apart without revealing them: the last
    /// four characters of a long key, otherwise nothing of the key.
    pub fn hint(&self) -> String {
        let tail = if self.0.len() >= 16 {
            &self.0[self.0.len() - 4..]
        } else {
            ""
        };
        format!("••••{tail}")
    }

    fn header(&self) -> Result<header::HeaderValue, LocalError> {
        let mut value = header::HeaderValue::from_str(&format!("Bearer {}", self.0))
            .map_err(|_| LocalError::ApiKey)?;
        value.set_sensitive(true);
        Ok(value)
    }
}

impl std::fmt::Debug for ApiKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ApiKey(redacted)")
    }
}

/// The installation-local file that keeps the local server API key, outside
/// every project. On Windows the key is sealed with the user's DPAPI key.
pub struct ApiKeyStore {
    path: PathBuf,
}

const KEY_PURPOSE: &[u8] = b"plume.local.api-key.v1";

impl ApiKeyStore {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join("api-key.bin"),
        }
    }

    pub fn load(&self) -> Result<Option<ApiKey>, LocalError> {
        let sealed = match fs::read(&self.path) {
            Ok(sealed) => sealed,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(LocalError::Storage(error)),
        };
        let bytes = crate::secret::unseal(&sealed, KEY_PURPOSE).ok_or(LocalError::CorruptKey)?;
        let key = String::from_utf8(bytes).map_err(|_| LocalError::CorruptKey)?;
        ApiKey::new(&key)
            .map(Some)
            .map_err(|_| LocalError::CorruptKey)
    }

    pub fn save(&self, key: &ApiKey) -> Result<(), LocalError> {
        let sealed = crate::secret::seal(key.0.as_bytes(), KEY_PURPOSE).ok_or_else(|| {
            LocalError::Storage(std::io::Error::other("could not protect the API key"))
        })?;
        crate::secret::write_private(&self.path, &sealed).map_err(LocalError::Storage)
    }

    pub fn remove(&self) -> Result<(), LocalError> {
        match fs::remove_file(&self.path) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(LocalError::Storage(error)),
            _ => Ok(()),
        }
    }
}

pub struct LocalConfig {
    origin: Url,
    model: String,
    input_cap: usize,
    max_output_tokens: usize,
    api_key: Option<ApiKey>,
    effort: Option<String>,
}

impl LocalConfig {
    pub fn new(
        origin: &str,
        model: String,
        context_window: usize,
        max_output_tokens: usize,
    ) -> Result<Self, LocalError> {
        let origin = loopback_origin(origin)?;
        if model.trim().is_empty() {
            return Err(LocalError::Model);
        }
        let input_cap = context_window
            .saturating_sub(max_output_tokens)
            .saturating_sub(CONTEXT_RESERVE);
        if max_output_tokens == 0 || input_cap == 0 {
            return Err(LocalError::Window);
        }
        Ok(Self {
            origin,
            model,
            input_cap,
            max_output_tokens,
            api_key: None,
            effort: None,
        })
    }

    /// Sends `Authorization: Bearer <key>` with each request.
    pub fn with_api_key(mut self, api_key: Option<ApiKey>) -> Self {
        self.api_key = api_key;
        self
    }

    /// Sends `reasoning_effort` with each request; `None` keeps the server's
    /// default. Strata accepts `none`, `low`, `medium`, `high` and `xhigh`.
    pub fn with_effort(mut self, effort: Option<String>) -> Result<Self, LocalError> {
        if effort
            .as_deref()
            .is_some_and(|effort| !crate::valid_effort(effort))
        {
            return Err(LocalError::Effort);
        }
        self.effort = effort;
        Ok(self)
    }

    pub fn input_cap(&self) -> usize {
        self.input_cap
    }

    fn encode(
        &self,
        instruction: &str,
        shared: Option<&str>,
        prompt: &str,
    ) -> Result<Vec<u8>, serde_json::Error> {
        let mut messages = vec![Message {
            role: "system",
            content: instruction,
        }];
        if let Some(shared) = shared {
            messages.push(Message {
                role: "user",
                content: shared,
            });
        }
        messages.push(Message {
            role: "user",
            content: prompt,
        });
        serde_json::to_vec(&WireRequest {
            model: &self.model,
            messages,
            strata_prefix: crate::cache::strata_prefix(shared.is_some()),
            max_tokens: self.max_output_tokens,
            reasoning_effort: self.effort.as_deref(),
            stream: true,
            stream_options: StreamOptions {
                include_usage: true,
            },
            response_format: ResponseFormat {
                r#type: "json_object",
            },
        })
    }

    /// Encodes a request with read-only tools and the calls answered so far,
    /// in the Chat Completions format. JSON mode is left out because a server
    /// may not combine it with tool calls; the instruction still asks for JSON.
    pub fn encode_tools(&self, exchange: &ToolExchange<'_>) -> Result<Vec<u8>, serde_json::Error> {
        let (shared, prompt) = exchange.messages()?;
        let mut messages = vec![json!({"role": "system", "content": exchange.request.instruction})];
        if let Some(shared) = &shared {
            messages.push(json!({"role": "user", "content": shared}));
        }
        messages.push(json!({"role": "user", "content": prompt}));
        messages.extend(exchange.chat_messages());
        if let Some(closing) = exchange.closing() {
            messages.push(json!({"role": "user", "content": closing}));
        }
        // The tool choice stays `auto` when research ends: local servers
        // render `none` as a different prompt and lose their cached prefix,
        // and some models write a call as text anyway. The closing message
        // asks for the answer, and Plume refuses any later call.
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "max_tokens": self.max_output_tokens,
            "stream": true,
            "stream_options": {"include_usage": true},
            "tools": exchange.chat_tools(),
            "tool_choice": "auto",
        });
        if let Some(prefix) = crate::cache::strata_prefix(shared.is_some()) {
            body["strata_prefix"] = prefix;
        }
        if let Some(effort) = &self.effort {
            body["reasoning_effort"] = json!(effort);
        }
        serde_json::to_vec(&body)
    }

    pub fn connect(&self) -> Result<LocalProvider, LocalError> {
        let client = loopback_client(|client| client.read_timeout(SILENCE))?;
        let mut endpoint = self.origin.clone();
        endpoint.set_path("/v1/chat/completions");
        let authorization = self.api_key.as_ref().map(ApiKey::header).transpose()?;
        Ok(LocalProvider {
            client,
            endpoint,
            authorization,
        })
    }
}

impl ModelProvider for LocalConfig {
    fn model_id(&self) -> &str {
        &self.model
    }

    fn route(&self) -> Route {
        Transport::LlamaCpp.route(self.origin.as_str())
    }

    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error> {
        let prompt = serde_json::to_string(request)?;
        Ok(estimate(&self.encode(
            request.instruction,
            None,
            &prompt,
        )?))
    }

    fn estimate_editorial_tokens(
        &self,
        request: &EditorialRequest,
    ) -> Result<TokenEstimate, serde_json::Error> {
        Ok(estimate(&self.encode_editorial_request(request)?))
    }

    fn encode_editorial_request(
        &self,
        request: &EditorialRequest,
    ) -> Result<Vec<u8>, serde_json::Error> {
        let (shared, prompt) = crate::cache::messages(request)?;
        self.encode(&request.instruction, shared.as_deref(), &prompt)
    }
}

fn estimate(bytes: &[u8]) -> TokenEstimate {
    TokenEstimate {
        // Prose runs three to four bytes a token; three keeps a margin, and
        // a local server costs nothing when the margin is too thin: it
        // refuses the request rather than billing it.
        input_tokens: bytes.len().div_ceil(3),
        method: "one_per_three_chat_json_utf8_bytes",
    }
}

#[derive(Serialize)]
struct WireRequest<'a> {
    model: &'a str,
    messages: Vec<Message<'a>>,
    /// Strata pins its cache checkpoint at the end of these messages.
    #[serde(skip_serializing_if = "Option::is_none")]
    strata_prefix: Option<Value>,
    max_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<&'a str>,
    stream: bool,
    stream_options: StreamOptions,
    response_format: ResponseFormat,
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

#[derive(Serialize)]
struct Message<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct ResponseFormat {
    r#type: &'static str,
}

pub struct LocalProvider {
    client: Client,
    endpoint: Url,
    authorization: Option<header::HeaderValue>,
}

impl LocalProvider {
    pub async fn send(&self, body: &[u8]) -> Attempt {
        self.send_observed(body, &StreamProgress::default()).await
    }

    /// Sends a request and counts the streamed reasoning and answer deltas
    /// in `progress` as they arrive. A server that answers with one JSON
    /// body instead of an event stream is decoded the same way as before.
    pub async fn send_observed(&self, body: &[u8], progress: &StreamProgress) -> Attempt {
        let mut request = self
            .client
            .post(self.endpoint.clone())
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(authorization) = &self.authorization {
            request = request.header(header::AUTHORIZATION, authorization.clone());
        }
        let response = request.body(body.to_vec()).send().await;
        let mut response = match response {
            Ok(response) => response,
            Err(error) if error.is_connect() => return Attempt::new(Outcome::ConnectionError),
            Err(_) => return Attempt::new(Outcome::TransportError),
        };
        let mut attempt = Attempt::new(Outcome::TransportError);
        attempt.metadata.http_status = Some(response.status().as_u16());
        if !response.status().is_success() {
            attempt.metadata.outcome = Outcome::HttpError;
            if matches!(response.status().as_u16(), 401 | 403) {
                attempt.metadata.pause_reason = Some(PauseReason::AuthorizationRequired);
            }
            return attempt;
        }
        let streamed = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        let mut events = EventLines::default();
        let observe = |chunk: &[u8]| {
            events.feed(chunk, |event| {
                let Some(delta) = event.pointer("/choices/0/delta") else {
                    return;
                };
                let present = |key| {
                    delta
                        .get(key)
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.is_empty())
                };
                if present("reasoning_content") || present("reasoning") {
                    progress.add_reasoning();
                }
                if present("content") || delta.get("tool_calls").is_some() {
                    progress.add_output();
                }
            });
        };
        if let Some(bytes) = response_bytes(&mut response, &mut attempt, observe).await {
            // Servers may open the stream with comments, such as keep-alive
            // lines while they read the prompt, before the first event.
            if streamed
                || bytes
                    .split(|byte| *byte == b'\n')
                    .any(|line| line.starts_with(b"data:"))
            {
                decode_events(&mut attempt, &bytes);
            } else {
                decode(&mut attempt, &bytes);
            }
        }
        attempt
    }
}

#[derive(Deserialize)]
struct WireResponse {
    id: Option<String>,
    model: Option<String>,
    choices: Vec<Choice>,
    usage: Option<WireUsage>,
}

#[derive(Deserialize)]
struct Choice {
    finish_reason: String,
    message: OutputMessage,
}

#[derive(Deserialize)]
struct OutputMessage {
    role: String,
    content: Option<String>,
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<WireToolCall>,
}

#[derive(Deserialize)]
struct WireToolCall {
    id: Option<String>,
    function: WireFunction,
}

#[derive(Default, Deserialize)]
struct WireFunction {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct ToolCallDelta {
    #[serde(default)]
    index: usize,
    id: Option<String>,
    #[serde(default)]
    function: WireFunction,
}

#[derive(Deserialize)]
struct WireUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
    total_tokens: Option<u64>,
    prompt_tokens_details: Option<PromptDetails>,
}

#[derive(Deserialize)]
struct PromptDetails {
    /// Prompt tokens the server reused from its cache.
    cached_tokens: Option<u64>,
}

impl WireUsage {
    fn usage(self) -> Usage {
        Usage {
            input_tokens: self.prompt_tokens,
            output_tokens: self.completion_tokens,
            cached_input_tokens: self
                .prompt_tokens_details
                .and_then(|details| details.cached_tokens),
            total_tokens: self.total_tokens,
            ..Usage::default()
        }
    }
}

#[derive(Deserialize)]
struct WireChunk {
    id: Option<String>,
    model: Option<String>,
    choices: Option<Vec<ChunkChoice>>,
    usage: Option<WireUsage>,
    /// A stream that cannot finish ends with an error object instead.
    error: Option<Value>,
}

#[derive(Deserialize)]
struct ChunkChoice {
    finish_reason: Option<String>,
    delta: Option<ChunkDelta>,
}

#[derive(Default, Deserialize)]
struct ChunkDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ToolCallDelta>,
}

/// Rebuilds one chat completion from a streamed reply: the answer deltas,
/// the finish reason and the usage the server sends in its last chunk.
fn decode_events(attempt: &mut Attempt, bytes: &[u8]) {
    attempt.metadata.outcome = Outcome::InvalidResponse;
    let mut content = String::new();
    let mut reasoning = String::new();
    let mut calls = CallFragments::default();
    let mut finish = None;
    let mut usage = None;
    for line in bytes.split(|byte| *byte == b'\n') {
        let Some(data) = line.strip_prefix(b"data:").map(<[u8]>::trim_ascii) else {
            continue;
        };
        if data.is_empty() || data == b"[DONE]" {
            continue;
        }
        let Ok(chunk) = serde_json::from_slice::<WireChunk>(data) else {
            return;
        };
        if let Some(error) = &chunk.error {
            // Strata ends a JSON-mode reply cut at the output limit with this
            // error: the reply is incomplete, not a server failure.
            let truncated =
                error.get("code").and_then(Value::as_str) == Some("structured_output_failed");
            attempt.metadata.outcome = if truncated {
                attempt.partial = Some(content).filter(|text| !text.trim().is_empty());
                Outcome::Incomplete
            } else {
                Outcome::ProviderFailed
            };
            attempt.metadata.usage = usage.map(WireUsage::usage);
            return;
        }
        if attempt.metadata.response_id.is_none() {
            attempt.metadata.response_id = identifier(chunk.id.as_deref());
        }
        if attempt.metadata.actual_model.is_none() {
            attempt.metadata.actual_model = identifier(chunk.model.as_deref());
        }
        usage = chunk.usage.or(usage);
        for choice in chunk.choices.unwrap_or_default() {
            let delta = choice.delta.unwrap_or_default();
            content.push_str(delta.content.as_deref().unwrap_or_default());
            reasoning.push_str(delta.reasoning_content.as_deref().unwrap_or_default());
            for call in delta.tool_calls {
                calls.add(
                    call.index,
                    call.id.as_deref(),
                    call.function.name.as_deref(),
                    call.function.arguments.as_deref(),
                );
            }
            finish = choice.finish_reason.or(finish);
        }
    }
    attempt.metadata.usage = usage.map(WireUsage::usage);
    let mut calls = calls.finish();
    if calls.is_empty() {
        calls = written_calls(&content, &reasoning);
    }
    match finish.as_deref() {
        Some("length") => {
            attempt.metadata.outcome = Outcome::Incomplete;
            attempt.partial = Some(content).filter(|text| !text.trim().is_empty());
        }
        // Some servers end a tool turn with "stop"; the calls decide.
        Some("tool_calls" | "stop") if !calls.is_empty() => {
            attempt.metadata.outcome = Outcome::Completed;
            attempt.tool_calls = calls;
        }
        Some("stop") if !content.trim().is_empty() => {
            attempt.metadata.outcome = Outcome::Completed;
            attempt.output = Some(content);
        }
        _ => {}
    }
}

fn decode(attempt: &mut Attempt, bytes: &[u8]) {
    attempt.metadata.outcome = Outcome::InvalidResponse;
    let Ok(response) = serde_json::from_slice::<WireResponse>(bytes) else {
        return;
    };
    attempt.metadata.response_id = identifier(response.id.as_deref());
    attempt.metadata.actual_model = identifier(response.model.as_deref());
    attempt.metadata.usage = response.usage.map(WireUsage::usage);
    let [choice] = response.choices.as_slice() else {
        return;
    };
    let mut calls = choice
        .message
        .tool_calls
        .iter()
        .enumerate()
        .filter_map(|(index, call)| {
            let name = call.function.name.clone().filter(|name| !name.is_empty())?;
            Some(ToolCall {
                id: call.id.clone().unwrap_or_else(|| format!("call_{index}")),
                name,
                arguments: call.function.arguments.clone().unwrap_or_default(),
            })
        })
        .collect::<Vec<_>>();
    if calls.is_empty() {
        calls = written_calls(
            choice.message.content.as_deref().unwrap_or_default(),
            choice
                .message
                .reasoning_content
                .as_deref()
                .unwrap_or_default(),
        );
    }
    if choice.finish_reason == "length" {
        attempt.metadata.outcome = Outcome::Incomplete;
        let written = choice.message.content.clone();
        attempt.partial = written.filter(|text| !text.trim().is_empty());
    } else if matches!(choice.finish_reason.as_str(), "tool_calls" | "stop")
        && choice.message.role == "assistant"
        && !calls.is_empty()
    {
        attempt.metadata.outcome = Outcome::Completed;
        attempt.tool_calls = calls;
    } else if choice.finish_reason == "stop"
        && choice.message.role == "assistant"
        && let Some(text) = choice
            .message
            .content
            .as_ref()
            .filter(|text| !text.trim().is_empty())
    {
        attempt.metadata.outcome = Outcome::Completed;
        attempt.output = Some(text.clone());
    }
}

/// The calls a model wrote as text instead of emitting them: a reply whose
/// whole text is calls, or a reply without text whose reasoning ends with
/// them. Text around a call means the model answered, so it stays text.
fn written_calls(content: &str, reasoning: &str) -> Vec<ToolCall> {
    let text = content.trim();
    if text.is_empty() {
        stranded_calls(reasoning)
    } else if text.starts_with("<tool_call>") || text.starts_with("<function=") {
        stranded_calls(text)
    } else {
        Vec::new()
    }
}

/// The tool calls a model wrote at the end of its reasoning instead of
/// emitting them, which some servers then leave unparsed: Qwen's
/// `<function=name><parameter=key>value</parameter></function>` form or
/// the `{"name": …, "arguments": …}` form, each closed by `</tool_call>`.
/// Only calls that end the reasoning count, so a call the model merely
/// considered earlier is never run.
fn stranded_calls(reasoning: &str) -> Vec<ToolCall> {
    const CLOSE: &str = "</tool_call>";
    let Some(body) = reasoning.trim_end().strip_suffix(CLOSE) else {
        return Vec::new();
    };
    let mut segments = body.split(CLOSE).collect::<Vec<_>>();
    let mut calls = Vec::new();
    while let Some(segment) = segments.pop() {
        let start = segment
            .rfind("<tool_call>")
            .map(|at| at + "<tool_call>".len())
            .or_else(|| segment.rfind("<function="))
            .unwrap_or(0);
        let Some((name, arguments)) = stranded_call(segment[start..].trim()) else {
            break;
        };
        calls.push((name, arguments));
        // An earlier segment counts only when nothing separates it from
        // the next call but its own text.
        if segment[..start]
            .trim()
            .trim_end_matches("<tool_call>")
            .trim()
            != ""
        {
            break;
        }
    }
    calls
        .into_iter()
        .rev()
        .enumerate()
        .map(|(index, (name, arguments))| ToolCall {
            id: format!("reasoning_{index}"),
            name,
            arguments,
        })
        .collect()
}

fn stranded_call(text: &str) -> Option<(String, String)> {
    if text.starts_with('{') {
        let call: Value = serde_json::from_str(text).ok()?;
        let name = call["name"].as_str().filter(|name| !name.is_empty())?;
        let arguments = match &call["arguments"] {
            Value::String(text) => text.clone(),
            Value::Null => "{}".to_owned(),
            value => value.to_string(),
        };
        return Some((name.to_owned(), arguments));
    }
    let rest = text.strip_prefix("<function=")?;
    let (name, mut rest) = rest.split_once('>')?;
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let mut arguments = serde_json::Map::new();
    loop {
        rest = rest.trim_start();
        if rest.trim_end() == "</function>" {
            return Some((name.to_owned(), Value::Object(arguments).to_string()));
        }
        let parameter = rest.strip_prefix("<parameter=")?;
        let (key, value) = parameter.split_once('>')?;
        let (value, after) = value.split_once("</parameter>")?;
        let value = value.trim_matches('\n');
        // Numbers and other JSON values keep their type; text stays text.
        let value = serde_json::from_str::<Value>(value)
            .ok()
            .filter(|value| !value.is_string())
            .unwrap_or_else(|| Value::String(value.to_owned()));
        arguments.insert(key.trim().to_owned(), value);
        rest = after;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_left_at_the_end_of_the_reasoning_are_recovered() {
        let calls = stranded_calls(
            "Je cherche Basile.\n<tool_call>\n<function=find_mentions>\n<parameter=name>\nBasile\n</parameter>\n<parameter=limit>\n3\n</parameter>\n</function>\n</tool_call>",
        );
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "find_mentions");
        assert_eq!(
            serde_json::from_str::<Value>(&calls[0].arguments).unwrap(),
            serde_json::json!({"name": "Basile", "limit": 3})
        );
        // Without the opening tag, as one server streamed it.
        let bare = stranded_calls("\n<function=list_chapters>\n</function>\n</tool_call>");
        assert_eq!(
            (bare[0].name.as_str(), bare[0].arguments.as_str()),
            ("list_chapters", "{}")
        );
        let json = stranded_calls(
            r#"<tool_call>{"name": "read_scene", "arguments": {"chapter": 2, "scene": 1}}</tool_call><tool_call>{"name": "list_chapters"}</tool_call>"#,
        );
        assert_eq!(
            json.iter()
                .map(|call| call.name.as_str())
                .collect::<Vec<_>>(),
            ["read_scene", "list_chapters"]
        );
        assert_eq!(json[0].arguments, r#"{"chapter":2,"scene":1}"#);
        // A call only considered, then followed by more thought, is not run.
        assert!(
            stranded_calls(
                "<tool_call><function=list_chapters>\n</function></tool_call> Non, inutile."
            )
            .is_empty()
        );
        assert!(stranded_calls("Rien à appeler.").is_empty());
        // A reply whose whole text is a call is a call; an answer that
        // mentions one stays an answer.
        let written = written_calls(
            "<tool_call>\n<function=read_scene>\n<parameter=chapter>\n2\n</parameter>\n</function>\n</tool_call>",
            "",
        );
        assert_eq!(written[0].name, "read_scene");
        assert_eq!(written[0].arguments, r#"{"chapter":2}"#);
        assert!(written_calls("{\"answer\": \"<tool_call>\"}", "").is_empty());
        assert!(
            written_calls(
                "Voici. <function=read_scene>\n</function>\n</tool_call>",
                ""
            )
            .is_empty()
        );
        assert!(stranded_calls("<function=bad name>\n</function>\n</tool_call>").is_empty());
    }

    #[test]
    fn endpoint_accepts_only_numeric_loopback_http_origins() {
        for endpoint in ["http://127.0.0.1:8080", "http://[::1]:8080/"] {
            assert!(LocalConfig::new(endpoint, "fixture".into(), 4096, 1024).is_ok());
        }
        for endpoint in [
            "http://192.0.2.1:8080/",
            "http://localhost:8080/",
            "http://[::]:8080/",
            "https://127.0.0.1:8080/",
            "http://127.0.0.1:8080/api",
            "http://127.0.0.1:8080/?key=fixture",
            "http://127.0.0.1:8080/#fixture",
            "http://fixture:fixture@127.0.0.1:8080/",
        ] {
            assert!(matches!(
                LocalConfig::new(endpoint, "fixture".into(), 4096, 1024),
                Err(LocalError::Endpoint)
            ));
        }
    }

    #[test]
    fn reasoning_effort_is_sent_only_when_chosen() {
        let config =
            LocalConfig::new("http://127.0.0.1:8080", "fixture".into(), 4096, 1024).unwrap();
        let body = |config: &LocalConfig| -> Value {
            serde_json::from_slice(&config.encode("instruction", None, "prompt").unwrap()).unwrap()
        };
        assert!(body(&config).get("reasoning_effort").is_none());
        let config = config.with_effort(Some("xhigh".into())).unwrap();
        assert_eq!(body(&config)["reasoning_effort"], "xhigh");
        assert!(matches!(
            config.with_effort(Some("Very high".into())),
            Err(LocalError::Effort)
        ));
    }

    #[test]
    fn model_lists_read_context_from_each_server_shape() {
        let list = br#"{"object":"list","data":[
            {"id":"strata","object":"model","owned_by":"local","context_length":65536},
            {"id":"vllm-model","max_model_len":32768},
            {"id":"gguf","meta":{"n_ctx_train":131072}},
            {"id":"plain"},
            {"id":"plain"},
            {"id":"","context_length":4096},
            {"id":"tiny","context_length":12},
            {"object":"model"}
        ]}"#;
        let models = decode_models(list).unwrap();
        let summary: Vec<_> = models
            .iter()
            .map(|model| (model.id.as_str(), model.context_window))
            .collect();
        assert_eq!(
            summary,
            [
                ("strata", Some(65536)),
                ("vllm-model", Some(32768)),
                ("gguf", Some(131072)),
                ("plain", None),
                ("tiny", None),
            ]
        );
        assert!(matches!(
            decode_models(b"<html>"),
            Err(LocalError::Models("not JSON"))
        ));
        assert!(matches!(
            decode_models(br#"{"models":[]}"#),
            Err(LocalError::Models("no data array"))
        ));
        assert_eq!(
            runtime_context(br#"{"default_generation_settings":{"n_ctx":8192}}"#),
            Some(8192)
        );
        assert_eq!(runtime_context(br#"{"n_ctx":4096}"#), Some(4096));
        assert_eq!(runtime_context(b"not found"), None);
    }

    /// Serves fixed responses on a loopback port and records each request head.
    fn fixture_server(
        responses: Vec<(&'static str, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut heads = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut head = Vec::new();
                let mut byte = [0];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
                // Read any request body, so closing the socket does not reset it.
                let length = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .map_or(0, |value| value.trim().parse::<usize>().unwrap());
                stream.read_exact(&mut vec![0; length]).unwrap();
                heads.push(head);
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            heads
        });
        (origin, handle)
    }

    #[tokio::test]
    async fn a_slow_answer_is_read_to_its_end_and_a_silent_server_is_left() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let (finish, finished) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            for is_silent in [false, true] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                assert!(stream.read(&mut request).unwrap() > 0);
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n").unwrap();
                if is_silent {
                    finished.recv().unwrap();
                    return;
                }
                for piece in ["o", "u", "i"].map(|text| {
                    json!({ "id": "1", "model": "fixture", "choices": [{ "delta": { "content": text } }] })
                }) {
                    std::thread::sleep(Duration::from_millis(400));
                    write!(stream, "data: {piece}\n\n").unwrap();
                }
                let end = json!({ "id": "1", "model": "fixture", "choices": [{ "delta": {}, "finish_reason": "stop" }] });
                write!(stream, "data: {end}\n\ndata: [DONE]\n\n").unwrap();
            }
        });
        let mut endpoint = loopback_origin(&origin).unwrap();
        endpoint.set_path("/v1/chat/completions");
        let silence = Duration::from_millis(1_000);
        let provider = LocalProvider {
            client: loopback_client(|client| client.read_timeout(silence)).unwrap(),
            endpoint,
            authorization: None,
        };
        // Longer in all than the server may stay silent.
        let slow = provider.send(b"{}").await;
        assert_eq!(slow.metadata.outcome, Outcome::Completed);
        assert_eq!(slow.output.as_deref(), Some("oui"));
        let silent = provider.send(b"{}").await;
        assert_eq!(silent.metadata.outcome, Outcome::TransportError);
        finish.send(()).unwrap();
        server.join().unwrap();
    }

    #[tokio::test]
    async fn discovery_sends_the_key_and_prefers_the_loaded_context() {
        let (origin, server) = fixture_server(vec![
            (
                "200 OK",
                r#"{"data":[{"id":"fixture","meta":{"n_ctx_train":131072}}]}"#.into(),
            ),
            (
                "200 OK",
                r#"{"default_generation_settings":{"n_ctx":8192}}"#.into(),
            ),
        ]);
        let key = ApiKey::new("fixture-key").unwrap();
        let models = list_local_models(&origin, Some(&key)).await.unwrap();
        assert_eq!(
            models,
            [LocalModel {
                id: "fixture".into(),
                context_window: Some(8192)
            }]
        );
        let heads = server.join().unwrap();
        assert!(heads[0].starts_with("get /v1/models "));
        assert!(heads[1].starts_with("get /props "));
        assert!(
            heads
                .iter()
                .all(|head| head.contains("authorization: bearer fixture-key"))
        );
    }

    #[tokio::test]
    async fn discovery_reports_refused_keys_and_rejects_remote_hosts() {
        let (origin, server) = fixture_server(vec![("401 Unauthorized", "{}".into())]);
        assert!(matches!(
            list_local_models(&origin, None).await,
            Err(LocalError::Unauthorized)
        ));
        assert!(!server.join().unwrap()[0].contains("authorization"));
        assert!(matches!(
            list_local_models("http://example.com:8080", None).await,
            Err(LocalError::Endpoint)
        ));
    }

    #[test]
    fn api_keys_are_validated_redacted_and_stored_outside_projects() {
        assert_eq!(ApiKey::new("short-key").unwrap().hint(), "••••");
        assert_eq!(
            ApiKey::new("sk-local-0123456789abcd").unwrap().hint(),
            "••••abcd"
        );
        assert!(matches!(ApiKey::new("  "), Err(LocalError::ApiKey)));
        assert!(matches!(ApiKey::new("two words"), Err(LocalError::ApiKey)));
        let key = ApiKey::new(" sk-local-fixture ").unwrap();
        assert_eq!(format!("{key:?}"), "ApiKey(redacted)");
        assert!(key.header().unwrap().is_sensitive());
        let dir = tempfile::tempdir().unwrap();
        let store = ApiKeyStore::new(&dir.path().join("local"));
        assert!(store.load().unwrap().is_none());
        store.save(&key).unwrap();
        let sealed = fs::read(dir.path().join("local/api-key.bin")).unwrap();
        if cfg!(windows) {
            assert!(!sealed.windows(8).any(|window| window == b"sk-local"));
        }
        assert_eq!(store.load().unwrap().unwrap().0, "sk-local-fixture");
        store.remove().unwrap();
        store.remove().unwrap();
        assert!(store.load().unwrap().is_none());
        let config = LocalConfig::new("http://127.0.0.1:8080", "fixture".into(), 4096, 1024)
            .unwrap()
            .with_api_key(Some(key));
        assert!(config.connect().unwrap().authorization.is_some());
    }

    #[test]
    fn output_limit_does_not_promote_partial_json_to_a_completed_result() {
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode(&mut attempt, br#"{"choices":[{"finish_reason":"length","message":{"role":"assistant","content":"{partial"}}],"usage":{"completion_tokens":10}}"#);
        assert_eq!(attempt.metadata.outcome, Outcome::Incomplete);
        assert_eq!(attempt.metadata.usage.unwrap().output_tokens, Some(10));
        assert!(attempt.output.is_none());
        assert_eq!(attempt.partial.as_deref(), Some("{partial"));
    }

    #[tokio::test]
    async fn a_call_streamed_in_the_reasoning_runs_and_cached_tokens_are_counted() {
        let chunk = |delta: &str, finish: &str| {
            format!(
                r#"data: {{"id":"r1","model":"fixture","choices":[{{"index":0,"delta":{delta},"finish_reason":{finish}}}]}}"#
            )
        };
        let body = [
            chunk(r#"{"reasoning_content":"Je cherche.\n"}"#, "null"),
            chunk(r#"{"reasoning_content":"<function=find_mentions>\n<parameter=name>\nBasile\n</parameter>\n</function>\n"}"#, "null"),
            chunk(r#"{"reasoning_content":"</tool_call>"}"#, "null"),
            chunk("{}", r#""stop""#),
            r#"data: {"id":"r1","choices":[],"usage":{"prompt_tokens":1785,"completion_tokens":39,"total_tokens":1824,"prompt_tokens_details":{"cached_tokens":1781}}}"#.to_owned(),
            "data: [DONE]".to_owned(),
        ]
        .join("\n\n")
            + "\n\n";
        let (origin, server) = fixture_server(vec![("200 OK", body)]);
        let config = LocalConfig::new(&origin, "fixture".into(), 4096, 1024).unwrap();
        let attempt = config
            .connect()
            .unwrap()
            .send_observed(b"{}", &StreamProgress::default())
            .await;
        server.join().unwrap();
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.tool_calls.len(), 1);
        assert_eq!(attempt.tool_calls[0].name, "find_mentions");
        assert_eq!(attempt.tool_calls[0].arguments, r#"{"name":"Basile"}"#);
        let usage = attempt.metadata.usage.unwrap();
        assert_eq!(
            (usage.input_tokens, usage.cached_input_tokens),
            (Some(1785), Some(1781))
        );
    }

    #[tokio::test]
    async fn streamed_replies_are_rebuilt_and_counted_as_they_arrive() {
        let chunk = |delta: &str, finish: &str| {
            format!(
                r#"data: {{"id":"r1","model":"fixture","choices":[{{"index":0,"delta":{delta},"finish_reason":{finish}}}]}}"#
            )
        };
        let body = [
            ": keep-alive".to_owned(),
            ": keep-alive".to_owned(),
            chunk(r#"{"role":"assistant","content":""}"#, "null"),
            chunk(r#"{"reasoning_content":"Think"}"#, "null"),
            chunk(r#"{"reasoning_content":" more"}"#, "null"),
            chunk(r#"{"content":"{\"ok\""}"#, "null"),
            chunk(r#"{"content":":true}"}"#, "null"),
            chunk("{}", r#""stop""#),
            r#"data: {"id":"r1","choices":[],"usage":{"prompt_tokens":5,"completion_tokens":4,"total_tokens":9}}"#.to_owned(),
            "data: [DONE]".to_owned(),
        ]
        .join("\n\n")
            + "\n\n";
        let (origin, server) = fixture_server(vec![("200 OK", body)]);
        let config = LocalConfig::new(&origin, "fixture".into(), 4096, 1024).unwrap();
        let request: Value =
            serde_json::from_slice(&config.encode("i", None, "p").unwrap()).unwrap();
        assert_eq!(request["stream"], true);
        assert_eq!(request["stream_options"]["include_usage"], true);
        let progress = StreamProgress::default();
        let attempt = config
            .connect()
            .unwrap()
            .send_observed(b"{}", &progress)
            .await;
        server.join().unwrap();
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output.as_deref(), Some(r#"{"ok":true}"#));
        assert_eq!(attempt.metadata.actual_model.as_deref(), Some("fixture"));
        assert_eq!(attempt.metadata.usage.unwrap().output_tokens, Some(4));
        assert_eq!(progress.snapshot(), (2, 2));

        let mut cut = Attempt::new(Outcome::TransportError);
        decode_events(
            &mut cut,
            chunk(r#"{"content":"{\"ok"}"#, r#""length""#).as_bytes(),
        );
        assert_eq!(cut.metadata.outcome, Outcome::Incomplete);
        assert!(cut.output.is_none());
        assert_eq!(cut.partial.as_deref(), Some("{\"ok"));

        let mut failed = Attempt::new(Outcome::TransportError);
        decode_events(
            &mut failed,
            b": keep-alive\n\ndata: {\"error\":{\"message\":\"engine stopped\"}}\n\ndata: [DONE]\n\n",
        );
        assert_eq!(failed.metadata.outcome, Outcome::ProviderFailed);

        let mut truncated = Attempt::new(Outcome::TransportError);
        decode_events(
            &mut truncated,
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"{\\\"ok\"}}]}\n\ndata: {\"error\":{\"type\":\"structured_output_failed\",\"code\":\"structured_output_failed\",\"message\":\"structured output was incomplete (finish_reason=length); increase the output budget\"}}\n\ndata: [DONE]\n\n",
        );
        assert_eq!(truncated.metadata.outcome, Outcome::Incomplete);
        assert!(truncated.output.is_none());
        assert_eq!(truncated.partial.as_deref(), Some("{\"ok"));
    }
}

#[cfg(test)]
mod tool_tests {
    use super::*;
    use crate::tools::tests::{request, rounds, tools};

    #[test]
    fn tool_requests_declare_the_tools_and_replay_earlier_calls() {
        let config =
            LocalConfig::new("http://127.0.0.1:8080", "fixture".into(), 4096, 1024).unwrap();
        let (request, tools, rounds) = (request(), tools(), rounds());
        let body: Value = serde_json::from_slice(
            &config
                .encode_tools(&ToolExchange {
                    request: &request,
                    tools: &tools,
                    rounds: &rounds,
                    allow_calls: false,
                })
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["tool_choice"], "auto");
        assert_eq!(body["tools"][0]["function"]["name"], "search_manuscript");
        assert!(body.get("response_format").is_none());
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][2]["tool_calls"][0]["id"], "a");
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 8);
        assert_eq!(messages[7]["role"], "user");
        assert_eq!(messages[7]["content"], crate::tools::RESEARCH_ENDED);
        assert!(body.get("strata_prefix").is_none());

        // The manuscript, supplied whole, gets its own message right after
        // the instruction, and Strata pins its cache there.
        let mut request = request;
        request.evidence.insert(
            0,
            crate::RequestEvidence {
                role: crate::EvidenceRole::Manuscript,
                text: "Chapitre 1".into(),
            },
        );
        let exchange = ToolExchange {
            request: &request,
            tools: &tools,
            rounds: &rounds,
            allow_calls: true,
        };
        let body: Value = serde_json::from_slice(&config.encode_tools(&exchange).unwrap()).unwrap();
        assert_eq!(body["strata_prefix"], serde_json::json!({"messages": 2}));
        assert!(
            body["messages"][1]["content"]
                .as_str()
                .unwrap()
                .contains("Chapitre 1")
        );
        assert!(
            !body["messages"][2]["content"]
                .as_str()
                .unwrap()
                .contains("Chapitre 1")
        );
        let plain: Value =
            serde_json::from_slice(&config.encode_editorial_request(&request).unwrap()).unwrap();
        assert_eq!(plain["strata_prefix"], body["strata_prefix"]);
        assert_eq!(plain["messages"][1], body["messages"][1]);
    }

    #[test]
    fn streamed_and_whole_tool_turns_return_their_calls() {
        let stream = concat!(
            ": keep-alive\n\n",
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"search_manuscript\",\"arguments\":\"{\\\"query\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\":\\\"quai\\\"}\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"finish_reason\":\"tool_calls\",\"delta\":{}}]}\n\n",
            "data: [DONE]\n\n",
        );
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode_events(&mut attempt, stream.as_bytes());
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.output, None);
        assert_eq!(attempt.tool_calls.len(), 1);
        assert_eq!(attempt.tool_calls[0].id, "c1");
        assert_eq!(attempt.tool_calls[0].arguments, r#"{"query":"quai"}"#);

        let whole = json!({"choices": [{"finish_reason": "tool_calls", "message": {
            "role": "assistant", "content": null,
            "tool_calls": [{"id": "c2", "type": "function", "function": {"name": "read_scene", "arguments": "{}"}}]
        }}]});
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode(&mut attempt, whole.to_string().as_bytes());
        assert_eq!(attempt.metadata.outcome, Outcome::Completed);
        assert_eq!(attempt.tool_calls[0].name, "read_scene");

        // An ordinary answer still has no calls.
        let answer = json!({"choices": [{"finish_reason": "stop", "message": {"role": "assistant", "content": "{}"}}]});
        let mut attempt = Attempt::new(Outcome::TransportError);
        decode(&mut attempt, answer.to_string().as_bytes());
        assert_eq!(attempt.output.as_deref(), Some("{}"));
        assert!(attempt.tool_calls.is_empty());
    }
}
