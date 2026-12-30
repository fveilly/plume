//! Sign-in to an author's own subscription plan for plan-funded inference.
//!
//! The layer is provider-agnostic: a [`PlanProvider`] descriptor supplies the
//! documented OAuth endpoints, scopes and inference transport, and an
//! eligibility list of the distributions the provider permits. The shared
//! flow uses PKCE with S256, a loopback redirect on `127.0.0.1`, ID token
//! validation against the published JWKS, a separate plan-usage scope and
//! installation-local protected credentials. Plan usage never falls back to
//! another billing route.
//!
//! Only providers whose terms allow third-party clients are registered.
//! Anthropic does not permit third-party apps to offer Claude.ai login or to
//! route requests through Free, Pro, Max or Ultra plan credentials, and Google
//! restricts third-party use of Gemini CLI credentials, so neither is listed.

mod account;
mod auth;
mod error;
mod openai;
mod store;

pub use account::{AccountStatus, PlanAccount, PlanUsage, SignOut};
pub use error::PlanError;
pub use openai::OPENAI;
pub use openai::{PlanClient, PlanConfig, PlanModel};
pub use store::DayUsage;

/// How this build of Plume is distributed. Providers list the distributions
/// their terms allow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Distribution {
    /// An open-source app that runs on the author's computer.
    OpenSourceLocal,
    /// A paid or remotely hosted edition.
    Commercial,
}

/// The distribution of this build.
pub const DISTRIBUTION: Distribution = Distribution::OpenSourceLocal;

/// A provider's documented plan sign-in and inference contract.
pub struct PlanProvider {
    /// Stable identifier used in settings and storage paths.
    pub id: &'static str,
    /// The product name shown to authors, for example "ChatGPT".
    pub name: &'static str,
    /// The connection reference recorded in routes and receipts.
    pub connection: &'static str,
    /// Where the author manages plan usage.
    pub manage_usage_url: &'static str,
    /// Distributions for which the provider documents plan usage.
    pub distributions: &'static [Distribution],
    pub(crate) oauth: OAuth,
    pub(crate) transport: Transport,
}

/// OAuth authorization-code parameters for a public client.
pub(crate) struct OAuth {
    pub(crate) issuer: &'static str,
    pub(crate) discovery: &'static str,
    pub(crate) authorize: &'static str,
    pub(crate) token: &'static str,
    pub(crate) resource: Option<&'static str>,
    pub(crate) scopes: &'static str,
    /// The scope that authorizes plan usage, separate from identity.
    pub(crate) plan_scope: &'static str,
    /// How the client identifies itself to the provider.
    pub(crate) client: ClientRegistration,
    pub(crate) callback_path: &'static str,
    pub(crate) preferred_port: u16,
    /// Refresh errors that end the session.
    pub(crate) terminal_refresh: &'static [&'static str],
}

pub(crate) enum ClientRegistration {
    /// Registration through the authorize request. The provider returns the
    /// issued client ID with the first authorization code; later sign-ins
    /// reuse it.
    Dynamic {
        dynamic_client_id: &'static str,
        client_name_param: &'static str,
        host_id_param: &'static str,
    },
}

/// The inference wire contract of a provider's plan route.
#[derive(Clone, Copy)]
pub(crate) enum Transport {
    OpenAiResponses,
}

/// Providers whose terms allow plan sign-in from third-party clients.
pub static PROVIDERS: &[&PlanProvider] = &[&OPENAI];

impl PlanProvider {
    /// Whether `url` is this provider's authorize request or usage page, the
    /// only pages Plume opens in the browser for it.
    pub fn allows_browser_url(&self, url: &str) -> bool {
        url == self.manage_usage_url
            || url
                .strip_prefix(self.oauth.authorize)
                .is_some_and(|query| query.starts_with('?'))
    }

    /// Returns a registered provider that this build may use.
    pub fn eligible(id: &str) -> Result<&'static Self, PlanError> {
        let provider = PROVIDERS
            .iter()
            .copied()
            .find(|provider| provider.id == id)
            .ok_or(PlanError::UnknownProvider)?;
        if !provider.distributions.contains(&DISTRIBUTION) {
            return Err(PlanError::NotEligible(provider.name));
        }
        Ok(provider)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_registered_providers_for_this_distribution_are_eligible() {
        assert_eq!(PlanProvider::eligible("openai").unwrap().name, "ChatGPT");
        assert!(matches!(
            PlanProvider::eligible("anthropic"),
            Err(PlanError::UnknownProvider)
        ));
        assert!(matches!(
            PlanProvider::eligible("google"),
            Err(PlanError::UnknownProvider)
        ));
        assert!(!OPENAI.distributions.contains(&Distribution::Commercial));
        assert!(
            OPENAI.allows_browser_url("https://auth.openai.com/api/accounts/authorize?state=x")
        );
        assert!(OPENAI.allows_browser_url("https://chatgpt.com/settings/usage"));
        assert!(!OPENAI.allows_browser_url("https://auth.openai.com/api/accounts/authorize.evil"));
        assert!(!OPENAI.allows_browser_url("https://example.test/"));
    }
}
