use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("Sign in with {0} before using your {0} plan.")]
    NotSignedIn(&'static str),
    #[error(
        "{0} plan usage was not granted. Allow plan usage when signing in, or choose another connection."
    )]
    PlanUsageDisabled(&'static str),
    #[error("Your {0} sign-in has ended. Sign in with {0} again.")]
    SignInRequired(&'static str),
    #[error("Sign-in was declined.")]
    Declined,
    #[error("Sign-in was cancelled.")]
    Cancelled,
    #[error("Sign-in timed out. Start it again.")]
    TimedOut,
    #[error("The sign-in response did not match this attempt.")]
    StateMismatch,
    #[error("The sign-in response was incomplete.")]
    InvalidCallback,
    #[error("The provider did not return a client registration. Start sign-in again.")]
    RegistrationIncomplete,
    #[error("The provider returned a different client registration.")]
    ClientMismatch,
    #[error("This account differs from the signed-in account. Sign out first.")]
    AccountMismatch,
    #[error("Authorization failed ({0}).")]
    Authorization(String),
    #[error("The authorization code expired. Start sign-in again.")]
    CodeExpired,
    #[error("The provider rejected the token request ({0}).")]
    TokenRejected(String),
    #[error("The provider returned an invalid token response.")]
    InvalidTokenResponse,
    #[error("The identity token is invalid: {0}.")]
    IdToken(&'static str),
    #[error("Could not reach the provider. Check the connection and try again.")]
    Network,
    #[error("The provider returned unexpected sign-in metadata.")]
    Discovery,
    #[error("Could not open the local sign-in callback: {0}")]
    Loopback(std::io::Error),
    #[error("Could not open the browser for sign-in: {0}")]
    Browser(std::io::Error),
    #[error("Could not read or write the plan credentials: {0}")]
    Storage(std::io::Error),
    #[error("The saved plan credentials are unreadable. Sign in again.")]
    CorruptCredentials,
    #[error("Unknown plan provider.")]
    UnknownProvider,
    #[error("{0} plan sign-in is not available in this edition of Plume.")]
    NotEligible(&'static str),
    #[error("Could not generate secure random values.")]
    Random,
    #[error("Choose a model available to your plan.")]
    Model,
    #[error(
        "the context window must leave room for input after the output reserve and 128-token overhead reserve"
    )]
    Window,
    #[error("the output reserve must be at least 16 tokens")]
    OutputLimit,
    #[error("could not initialize the HTTPS client")]
    Client,
    #[error("{0} does not accept this effort setting. Choose the model default effort.")]
    EffortRejected(&'static str),
    #[error("Choose a supported effort level.")]
    Effort,
    #[error("The provider returned an invalid model list ({0}).")]
    Models(&'static str),
    #[error("The provider refused the model list (HTTP {0}).")]
    ModelsRefused(u16),
}

impl From<std::io::Error> for PlanError {
    fn from(error: std::io::Error) -> Self {
        Self::Storage(error)
    }
}

/// Keeps provider-supplied error codes short and printable before display.
pub(crate) fn sanitized_code(code: &str) -> String {
    let code: String = code
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
        .take(80)
        .collect();
    if code.is_empty() {
        "unknown".into()
    } else {
        code
    }
}
