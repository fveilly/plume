use serde::{Deserialize, Serialize};

mod cache;
mod execution;
mod local;
mod openai;
mod secret;
pub mod subscription;
mod tools;
pub mod web;

pub use execution::{
    Attempt, AttemptMetadata, OpenAiResponseMetadata, Outcome, PauseReason, RateLimitWindow,
    StreamProgress, Usage, run_attempts,
};
pub use local::{
    ApiKey, ApiKeyStore, LocalConfig, LocalError, LocalModel, LocalProvider, default_output_tokens,
    list_local_models, validate_local_endpoint,
};
pub use openai::{OpenAiConfig, OpenAiError, OpenAiProvider};
pub use tools::{RESEARCH_ENDED, ToolCall, ToolExchange, ToolRound, ToolSpec};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Mock,
    #[serde(rename = "openai_responses")]
    OpenAiResponses,
    LlamaCpp,
    Subscription,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMode {
    None,
    ApiKey,
    #[serde(rename = "official_oauth")]
    OfficialOAuth,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BillingMode {
    Local,
    MeteredApi,
    SubscriptionAllowance,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Route {
    pub provider: Transport,
    pub auth_mode: AuthMode,
    pub billing_mode: BillingMode,
    pub connection: String,
    pub capability_revision: u32,
}

impl Transport {
    pub fn route(self, connection: &str) -> Route {
        let (auth_mode, billing_mode) = match self {
            Self::Mock | Self::LlamaCpp => (AuthMode::None, BillingMode::Local),
            Self::OpenAiResponses => (AuthMode::ApiKey, BillingMode::MeteredApi),
            Self::Subscription => (AuthMode::OfficialOAuth, BillingMode::SubscriptionAllowance),
        };
        Route {
            provider: self,
            auth_mode,
            billing_mode,
            connection: connection.into(),
            capability_revision: 1,
        }
    }
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ModelRequest<'a> {
    pub instruction: &'a str,
    pub source_locale: &'a str,
    pub exact_scene: &'a str,
}

/// A provider-independent request. Its JSON form is what `prompt_sha256`
/// hashes and what a model trial freezes to send again later.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EditorialRequest {
    pub instruction: std::borrow::Cow<'static, str>,
    pub source_locale: String,
    pub evidence: Vec<RequestEvidence>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RequestEvidence {
    pub role: EvidenceRole,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceRole {
    AuthorInstruction,
    EditorialRules,
    PassageLocks,
    CharacterState,
    Selection,
    SupportingExcerpt,
    StoryBible,
    StructuralSummary,
    /// Findings other reviewers already made on the supplied text, each one
    /// reviewer's view rather than a fact.
    SpecialistFindings,
    /// A chapter of the manuscript supplied whole. Manuscript evidence comes
    /// first and travels in its own message, so connections can cache it.
    Manuscript,
    /// Working notes the author attached to this request. They establish nothing
    /// about the story.
    AuthorNotes,
    /// Quotations from documents that the author chose as background. They are not the story.
    Reference,
    /// What to do and the format of the answer, when the system message is
    /// one that requests of several kinds share.
    Task,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct TokenEstimate {
    pub input_tokens: usize,
    pub method: &'static str,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct ModelResponse {
    pub output: &'static str,
    pub input_estimate: TokenEstimate,
}

pub trait ModelProvider {
    fn model_id(&self) -> &str;
    fn route(&self) -> Route;
    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error>;

    fn estimate_editorial_tokens(
        &self,
        request: &EditorialRequest,
    ) -> Result<TokenEstimate, serde_json::Error>;

    fn encode_editorial_request(
        &self,
        request: &EditorialRequest,
    ) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec(request)
    }
}

#[derive(Debug, Default)]
pub struct MockProvider;

impl MockProvider {
    pub fn generate(&self, request: &ModelRequest<'_>) -> Result<ModelResponse, serde_json::Error> {
        Ok(ModelResponse {
            output: "Mock review complete.",
            input_estimate: self.estimate_tokens(request)?,
        })
    }
}

impl ModelProvider for MockProvider {
    fn model_id(&self) -> &str {
        "mock-v1"
    }

    fn route(&self) -> Route {
        Transport::Mock.route("built_in")
    }

    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error> {
        estimate_serialized(request)
    }

    fn estimate_editorial_tokens(
        &self,
        request: &EditorialRequest,
    ) -> Result<TokenEstimate, serde_json::Error> {
        estimate_serialized(request)
    }
}

/// A local planner for a subscription checkpoint while direct inference is gated.
pub struct SubscriptionPreview<'a> {
    pub model: &'a str,
    pub connection: &'a str,
}

impl ModelProvider for SubscriptionPreview<'_> {
    fn model_id(&self) -> &str {
        self.model
    }

    fn route(&self) -> Route {
        Transport::Subscription.route(self.connection)
    }

    fn estimate_tokens(
        &self,
        request: &ModelRequest<'_>,
    ) -> Result<TokenEstimate, serde_json::Error> {
        estimate_serialized(request)
    }

    fn estimate_editorial_tokens(
        &self,
        request: &EditorialRequest,
    ) -> Result<TokenEstimate, serde_json::Error> {
        estimate_serialized(request)
    }
}

/// A reasoning-effort word such as `low` or `xhigh`. Providers name their own
/// levels, so Plume checks only the shape and lets the server judge the value.
pub(crate) fn valid_effort(effort: &str) -> bool {
    (1..=16).contains(&effort.len()) && effort.bytes().all(|byte| byte.is_ascii_lowercase())
}

fn estimate_serialized(request: &impl Serialize) -> Result<TokenEstimate, serde_json::Error> {
    Ok(TokenEstimate {
        input_tokens: serde_json::to_vec(request)?.len(),
        method: "one_per_serialized_utf8_byte",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_response_is_repeatable_and_counts_the_full_request() {
        let request = ModelRequest {
            instruction: "Review this scene.",
            source_locale: "fr-FR",
            exact_scene: "« Où ? »\r\n",
        };
        let provider = MockProvider;
        let response = provider.generate(&request).unwrap();
        assert_eq!(response, provider.generate(&request).unwrap());
        assert_eq!(
            response.input_estimate.input_tokens,
            serde_json::to_vec(&request).unwrap().len()
        );
        assert!(response.input_estimate.input_tokens > request.exact_scene.len());
    }
}
