use super::{
    PlanProvider,
    auth::{self, AuthorizationAttempt, Callback, Loopback},
    error::PlanError,
    openai::{PlanClient, PlanModel},
    store::{Credentials, DayUsage, Registration, Store, USAGE_DAYS, unix_now},
};
use crate::{Attempt, Outcome, StreamProgress};
use reqwest::Client;
use serde::Serialize;
use std::{
    path::Path,
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
/// Refresh this long before the access token expires.
const REFRESH_MARGIN: u64 = 120;

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct AccountStatus {
    pub signed_in: bool,
    pub email: Option<String>,
    /// Whether the grant includes ChatGPT plan usage.
    pub plan_usage: bool,
    /// Whether the author has seen the one-time plan usage notice.
    pub notice_acknowledged: bool,
}

/// Plume's own completed plan requests, counted on this computer. It is not
/// the plan's remaining allowance, which the provider does not publish.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct PlanUsage {
    pub today: DayUsage,
    pub last_7_days: DayUsage,
    pub last_30_days: DayUsage,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
pub struct SignOut {
    /// `false` when local sign-out finished without confirmed remote revocation.
    pub remote_revoked: bool,
}

/// One installation's ChatGPT account, stored outside every project.
pub struct PlanAccount {
    provider: &'static PlanProvider,
    store: Store,
    client: Client,
}

impl PlanAccount {
    /// Opens the account of an eligible provider. Each provider keeps its
    /// files in its own directory under `root`.
    pub fn open(provider: &str, root: &Path) -> Result<Self, PlanError> {
        let provider = PlanProvider::eligible(provider)?;
        let client = Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| PlanError::Client)?;
        Ok(Self {
            provider,
            store: Store::new(&root.join(provider.id)),
            client,
        })
    }

    pub fn provider(&self) -> &'static PlanProvider {
        self.provider
    }

    /// Returns an authorized client for plan-funded requests.
    pub async fn client(&self) -> Result<PlanClient, PlanError> {
        PlanClient::new(self.provider, &self.access_token().await?)
    }

    pub fn status(&self) -> Result<AccountStatus, PlanError> {
        let registration = self.store.registration()?.unwrap_or_default();
        let credentials = match self.store.credentials() {
            Ok(credentials) => credentials,
            Err(PlanError::CorruptCredentials) => None,
            Err(error) => return Err(error),
        };
        Ok(AccountStatus {
            signed_in: credentials.is_some(),
            email: credentials
                .as_ref()
                .and_then(|credentials| credentials.email.clone()),
            plan_usage: credentials
                .is_some_and(|credentials| self.has_plan_scope(&credentials.scopes)),
            notice_acknowledged: registration.plan_notice_acknowledged,
        })
    }

    pub fn acknowledge_notice(&self) -> Result<(), PlanError> {
        let mut registration = self.registration()?;
        registration.plan_notice_acknowledged = true;
        self.store.save_registration(&registration)
    }

    fn registration(&self) -> Result<Registration, PlanError> {
        if let Some(registration) = self.store.registration()? {
            return Ok(registration);
        }
        let registration = Registration {
            ext_agent_host_id: format!("urn:uuid:{}", uuid::Uuid::new_v4()),
            ..Registration::default()
        };
        self.store.save_registration(&registration)?;
        Ok(registration)
    }

    /// Runs the official authorization flow in the system browser.
    /// `consent` asks ChatGPT to show the plan usage consent again.
    pub async fn sign_in(
        &self,
        consent: bool,
        cancelled: Arc<AtomicBool>,
        open_browser: impl FnOnce(&str) -> std::io::Result<()>,
    ) -> Result<AccountStatus, PlanError> {
        let mut registration = self.registration()?;
        let current = self.store.credentials().ok().flatten();
        let loopback = Loopback::bind(self.provider)?;
        let attempt = AuthorizationAttempt::new(
            self.provider,
            registration.client_id.clone(),
            loopback.redirect_uri()?,
        )?;
        let hint = current
            .as_ref()
            .filter(|_| attempt.client_id.is_some())
            .and_then(|credentials| credentials.id_token.as_deref());
        open_browser(&attempt.authorize_url(&registration.ext_agent_host_id, hint, consent))
            .map_err(PlanError::Browser)?;
        let deadline = Instant::now() + SIGN_IN_TIMEOUT;
        let query = tokio::task::spawn_blocking(move || loopback.wait(deadline, &cancelled))
            .await
            .map_err(|_| PlanError::Cancelled)??;
        let (code, client_id) = match auth::parse_callback(&attempt, &query)? {
            Callback::Denied => return Err(PlanError::Declined),
            Callback::Code { code, client_id } => (code, client_id),
        };
        let token = auth::exchange_code(&self.client, &attempt, &client_id, &code).await?;
        let (Some(id_token), Some(refresh_token)) =
            (token.id_token.clone(), token.refresh_token.clone())
        else {
            return Err(PlanError::InvalidTokenResponse);
        };
        let discovery = auth::discovery(&self.client, self.provider).await?;
        let keys = auth::signing_keys(&self.client, &discovery.jwks_uri).await?;
        let identity = auth::verify_id_token(
            &id_token,
            &keys.keys,
            self.provider.oauth.issuer,
            &client_id,
            &attempt.nonce,
            unix_now(),
        )?;
        if current
            .as_ref()
            .is_some_and(|credentials| credentials.subject != identity.subject)
        {
            return Err(PlanError::AccountMismatch);
        }
        let now = unix_now();
        let scopes = token.scopes().unwrap_or_default();
        let credentials = Credentials {
            email: identity.email.clone(),
            issuer: self.provider.oauth.issuer.into(),
            subject: identity.subject.clone(),
            client_id: client_id.clone(),
            ext_agent_host_id: registration.ext_agent_host_id.clone(),
            id_token: Some(id_token),
            access_token: token.access_token,
            refresh_token,
            token_type: token.token_type.unwrap_or_else(|| "Bearer".into()),
            expires_at: now.saturating_add(token.expires_in.unwrap_or(3600)),
            scopes,
            saved_at: now,
        };
        registration.client_id = Some(client_id);
        registration.subject = Some(identity.subject);
        registration.email = identity.email;
        self.store.save_registration(&registration)?;
        self.store.save_credentials(&credentials)?;
        self.status()
    }

    /// Returns a current access token for plan usage, refreshing it when due.
    pub async fn access_token(&self) -> Result<String, PlanError> {
        let credentials = self.plan_credentials()?;
        if credentials.expires_at > unix_now().saturating_add(REFRESH_MARGIN) {
            return Ok(credentials.access_token);
        }
        let _lock = self.store.refresh_lock().await?;
        // Another process may have refreshed while this one waited.
        let mut credentials = self.plan_credentials()?;
        if credentials.expires_at > unix_now().saturating_add(REFRESH_MARGIN) {
            return Ok(credentials.access_token);
        }
        let token = match auth::refresh(
            &self.client,
            self.provider,
            &credentials.client_id,
            &credentials.refresh_token,
        )
        .await
        {
            Ok(token) => token,
            Err(error @ PlanError::SignInRequired(_)) => {
                self.store.clear_credentials()?;
                return Err(error);
            }
            Err(error) => return Err(error),
        };
        let now = unix_now();
        if let Some(scopes) = token.scopes() {
            credentials.scopes = scopes;
        }
        credentials.access_token = token.access_token;
        if let Some(refresh_token) = token.refresh_token {
            credentials.refresh_token = refresh_token;
        }
        if let Some(id_token) = token.id_token {
            credentials.id_token = Some(id_token);
        }
        if let Some(token_type) = token.token_type {
            credentials.token_type = token_type;
        }
        credentials.expires_at = now.saturating_add(token.expires_in.unwrap_or(3600));
        credentials.saved_at = now;
        self.store.save_credentials(&credentials)?;
        if !self.has_plan_scope(&credentials.scopes) {
            return Err(PlanError::PlanUsageDisabled(self.provider.name));
        }
        Ok(credentials.access_token)
    }

    fn plan_credentials(&self) -> Result<Credentials, PlanError> {
        let credentials = self
            .store
            .credentials()?
            .ok_or(PlanError::NotSignedIn(self.provider.name))?;
        if !self.has_plan_scope(&credentials.scopes) {
            return Err(PlanError::PlanUsageDisabled(self.provider.name));
        }
        Ok(credentials)
    }

    /// Sends one plan-funded request and counts it when it completes. A failure
    /// to count never fails the request.
    pub async fn send(&self, body: &[u8]) -> Result<Attempt, PlanError> {
        self.send_observed(body, &StreamProgress::default()).await
    }

    /// Sends a request and counts the streamed deltas in `progress`.
    pub async fn send_observed(
        &self,
        body: &[u8],
        progress: &StreamProgress,
    ) -> Result<Attempt, PlanError> {
        let attempt = self.client().await?.send_observed(body, progress).await;
        if attempt
            .metadata
            .rejected_param
            .as_deref()
            .is_some_and(|param| param.starts_with("reasoning"))
        {
            return Err(PlanError::EffortRejected(self.provider.name));
        }
        if attempt.metadata.outcome == Outcome::Completed {
            let usage = attempt.metadata.usage.as_ref();
            let count = |value: Option<u64>| value.unwrap_or(0);
            let _ = self.store.record_usage(
                unix_now() / 86_400,
                &DayUsage {
                    requests: 1,
                    input_tokens: count(usage.and_then(|usage| usage.input_tokens)),
                    output_tokens: count(usage.and_then(|usage| usage.output_tokens)),
                    reasoning_tokens: count(usage.and_then(|usage| usage.reasoning_output_tokens)),
                },
            );
        }
        Ok(attempt)
    }

    /// Summarizes Plume's own completed plan requests on this computer.
    pub fn usage(&self) -> Result<PlanUsage, PlanError> {
        Ok(summarize(&self.store.usage()?, unix_now() / 86_400))
    }

    /// Lists the models available to the signed-in plan.
    pub async fn models(&self) -> Result<Vec<PlanModel>, PlanError> {
        self.client().await?.models().await
    }

    fn has_plan_scope(&self, scopes: &[String]) -> bool {
        scopes
            .iter()
            .any(|scope| scope == self.provider.oauth.plan_scope)
    }

    /// Revokes the refresh token, then removes the local credentials. The
    /// client registration and host ID are kept for the next sign-in.
    pub async fn sign_out(&self) -> Result<SignOut, PlanError> {
        let credentials = match self.store.credentials() {
            Ok(Some(credentials)) => credentials,
            Ok(None) | Err(PlanError::CorruptCredentials) => {
                self.store.clear_credentials()?;
                return Ok(SignOut {
                    remote_revoked: true,
                });
            }
            Err(error) => return Err(error),
        };
        let remote_revoked = self.revoke(&credentials).await;
        self.store.clear_credentials()?;
        Ok(SignOut { remote_revoked })
    }

    async fn revoke(&self, credentials: &Credentials) -> bool {
        let Ok(discovery) = auth::discovery(&self.client, self.provider).await else {
            return false;
        };
        let Some(endpoint) = discovery.revocation_endpoint else {
            return false;
        };
        let form = [
            ("token", credentials.refresh_token.as_str()),
            ("token_type_hint", "refresh_token"),
            ("client_id", credentials.client_id.as_str()),
        ];
        for delay in [0, 500, 1500] {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            match self.client.post(&endpoint).form(&form).send().await {
                Ok(response) if response.status().is_success() => return true,
                Ok(response) if !response.status().is_server_error() => return false,
                _ => {}
            }
        }
        false
    }
}

fn summarize(log: &super::store::UsageLog, today: u64) -> PlanUsage {
    let mut summary = PlanUsage::default();
    for (day, usage) in log.range(today.saturating_sub(USAGE_DAYS)..=today) {
        let age = today - day;
        if age == 0 {
            summary.today.add(usage);
        }
        if age < 7 {
            summary.last_7_days.add(usage);
        }
        if age < 30 {
            summary.last_30_days.add(usage);
        }
    }
    summary
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscription::OPENAI;

    fn credentials(scopes: &[&str], expires_at: u64) -> Credentials {
        Credentials {
            email: Some("author@example.test".into()),
            issuer: OPENAI.oauth.issuer.into(),
            subject: "user-fixture".into(),
            client_id: "oaiapp_fixture".into(),
            ext_agent_host_id: "urn:uuid:host".into(),
            id_token: None,
            access_token: "fresh-access".into(),
            refresh_token: "refresh".into(),
            token_type: "Bearer".into(),
            expires_at,
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
            saved_at: 1,
        }
    }

    #[tokio::test]
    async fn status_and_tokens_respect_the_plan_scope() {
        let dir = tempfile::tempdir().unwrap();
        let account = PlanAccount::open("openai", dir.path()).unwrap();
        assert_eq!(
            account.status().unwrap(),
            AccountStatus {
                signed_in: false,
                email: None,
                plan_usage: false,
                notice_acknowledged: false
            }
        );
        assert!(matches!(
            account.access_token().await,
            Err(PlanError::NotSignedIn("ChatGPT"))
        ));
        let later = unix_now() + 3600;
        account
            .store
            .save_credentials(&credentials(&["openid", "email"], later))
            .unwrap();
        assert!(!account.status().unwrap().plan_usage);
        assert!(matches!(
            account.access_token().await,
            Err(PlanError::PlanUsageDisabled("ChatGPT"))
        ));
        account
            .store
            .save_credentials(&credentials(&["openid", OPENAI.oauth.plan_scope], later))
            .unwrap();
        assert!(account.status().unwrap().plan_usage);
        assert_eq!(account.access_token().await.unwrap(), "fresh-access");
    }

    #[test]
    fn notice_acknowledgement_keeps_one_stable_host_id() {
        let dir = tempfile::tempdir().unwrap();
        let account = PlanAccount::open("openai", dir.path()).unwrap();
        let host = account.registration().unwrap().ext_agent_host_id;
        assert!(host.starts_with("urn:uuid:"));
        account.acknowledge_notice().unwrap();
        let registration = account.registration().unwrap();
        assert_eq!(registration.ext_agent_host_id, host);
        assert!(account.status().unwrap().notice_acknowledged);
    }

    #[tokio::test]
    async fn sign_out_without_credentials_is_local_and_keeps_registration() {
        let dir = tempfile::tempdir().unwrap();
        let account = PlanAccount::open("openai", dir.path()).unwrap();
        let host = account.registration().unwrap().ext_agent_host_id;
        assert_eq!(
            account.sign_out().await.unwrap(),
            SignOut {
                remote_revoked: true
            }
        );
        assert_eq!(account.registration().unwrap().ext_agent_host_id, host);
    }

    #[test]
    fn usage_is_counted_per_day_and_summarized_by_window() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let one = DayUsage {
            requests: 1,
            input_tokens: 100,
            output_tokens: 20,
            reasoning_tokens: 5,
        };
        for day in [900, 980, 995, 1_000, 1_000] {
            store.record_usage(day, &one).unwrap();
        }
        let log = store.usage().unwrap();
        assert!(
            !log.contains_key(&900),
            "days past the kept history are dropped"
        );
        let summary = summarize(&log, 1_000);
        assert_eq!(summary.today.requests, 2);
        assert_eq!(summary.today.input_tokens, 200);
        assert_eq!(summary.last_7_days.requests, 3);
        assert_eq!(summary.last_30_days.requests, 4);
        assert_eq!(summary.last_30_days.reasoning_tokens, 20);
    }
}
