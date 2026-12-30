use super::{
    ClientRegistration, PlanProvider,
    error::{PlanError, sanitized_code},
};
use base64::{
    Engine, alphabet,
    engine::{
        DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig, general_purpose::URL_SAFE_NO_PAD,
    },
};
use reqwest::Client;
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
    signature,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use url::Url;

/// The client name sent during dynamic registration.
const CLIENT_NAME: &str = "Plume";
pub(crate) const MAX_METADATA_BYTES: usize = 256 * 1024;
const CLOCK_SKEW: u64 = 60;

const LENIENT_URL_SAFE: GeneralPurpose = GeneralPurpose::new(
    &alphabet::URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) fn random_token() -> Result<String, PlanError> {
    let mut bytes = [0_u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| PlanError::Random)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn code_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, verifier.as_bytes()))
}

/// One authorization attempt. Every value is fresh and used only once.
pub(crate) struct AuthorizationAttempt {
    provider: &'static PlanProvider,
    verifier: String,
    state: String,
    pub(crate) nonce: String,
    /// The saved issued client ID, or `None` for a first registration.
    pub(crate) client_id: Option<String>,
    redirect_uri: String,
}

impl AuthorizationAttempt {
    pub(crate) fn new(
        provider: &'static PlanProvider,
        client_id: Option<String>,
        redirect_uri: String,
    ) -> Result<Self, PlanError> {
        Ok(Self {
            provider,
            verifier: random_token()?,
            state: random_token()?,
            nonce: random_token()?,
            client_id,
            redirect_uri,
        })
    }

    pub(crate) fn authorize_url(
        &self,
        host_id: &str,
        id_token_hint: Option<&str>,
        consent: bool,
    ) -> String {
        let oauth = &self.provider.oauth;
        let mut url = Url::parse(oauth.authorize).expect("the authorize endpoint is a valid URL");
        {
            let mut query = url.query_pairs_mut();
            match oauth.client {
                ClientRegistration::Dynamic {
                    dynamic_client_id,
                    client_name_param,
                    host_id_param,
                } => {
                    query.append_pair(
                        "client_id",
                        self.client_id.as_deref().unwrap_or(dynamic_client_id),
                    );
                    if self.client_id.is_none() {
                        query.append_pair(client_name_param, CLIENT_NAME);
                    }
                    query.append_pair(host_id_param, host_id);
                }
            }
            if let Some(hint) = id_token_hint {
                query.append_pair("id_token_hint", hint);
            }
            query
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &self.redirect_uri)
                .append_pair("scope", oauth.scopes);
            if let Some(resource) = oauth.resource {
                query.append_pair("resource", resource);
            }
            query
                .append_pair("state", &self.state)
                .append_pair("nonce", &self.nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &code_challenge(&self.verifier));
            if consent {
                query.append_pair("prompt", "consent");
            }
        }
        url.into()
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Callback {
    Code { code: String, client_id: String },
    Denied,
}

pub(crate) fn parse_callback(
    attempt: &AuthorizationAttempt,
    query: &str,
) -> Result<Callback, PlanError> {
    let mut params = HashMap::new();
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        if params
            .insert(name.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(PlanError::InvalidCallback);
        }
    }
    if params.get("state") != Some(&attempt.state) {
        return Err(PlanError::StateMismatch);
    }
    if let Some(error) = params.get("error") {
        return if error == "access_denied" {
            Ok(Callback::Denied)
        } else {
            Err(PlanError::Authorization(sanitized_code(error)))
        };
    }
    let code = params
        .remove("code")
        .filter(|code| !code.is_empty() && code.len() <= 4096)
        .ok_or(PlanError::InvalidCallback)?;
    let returned = params.remove("client_id");
    let client_id = match (&attempt.client_id, returned) {
        (None, Some(issued)) if valid_client_id(attempt.provider, &issued) => issued,
        (None, _) => return Err(PlanError::RegistrationIncomplete),
        (Some(saved), None) => saved.clone(),
        (Some(saved), Some(returned)) if *saved == returned => returned,
        (Some(_), Some(_)) => return Err(PlanError::ClientMismatch),
    };
    Ok(Callback::Code { code, client_id })
}

fn valid_client_id(provider: &PlanProvider, id: &str) -> bool {
    let ClientRegistration::Dynamic {
        dynamic_client_id, ..
    } = provider.oauth.client;
    id != dynamic_client_id
        && !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

#[derive(Deserialize)]
pub(crate) struct TokenResponse {
    pub(crate) access_token: String,
    pub(crate) refresh_token: Option<String>,
    pub(crate) id_token: Option<String>,
    pub(crate) token_type: Option<String>,
    pub(crate) expires_in: Option<u64>,
    pub(crate) scope: Option<String>,
}

impl TokenResponse {
    pub(crate) fn scopes(&self) -> Option<Vec<String>> {
        self.scope
            .as_ref()
            .map(|scope| scope.split_whitespace().map(str::to_owned).collect())
    }
}

pub(crate) async fn exchange_code(
    client: &Client,
    attempt: &AuthorizationAttempt,
    client_id: &str,
    code: &str,
) -> Result<TokenResponse, PlanError> {
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code", code),
        ("code_verifier", attempt.verifier.as_str()),
        ("redirect_uri", attempt.redirect_uri.as_str()),
    ];
    form.extend(
        attempt
            .provider
            .oauth
            .resource
            .map(|resource| ("resource", resource)),
    );
    token_request(client, attempt.provider, &form)
        .await
        .map_err(|error| match error {
            PlanError::TokenRejected(code) if code == "invalid_grant" => PlanError::CodeExpired,
            error => error,
        })
}

pub(crate) async fn refresh(
    client: &Client,
    provider: &'static PlanProvider,
    client_id: &str,
    refresh_token: &str,
) -> Result<TokenResponse, PlanError> {
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", refresh_token),
    ];
    form.extend(
        provider
            .oauth
            .resource
            .map(|resource| ("resource", resource)),
    );
    token_request(client, provider, &form)
        .await
        .map_err(|error| match error {
            PlanError::TokenRejected(code)
                if provider.oauth.terminal_refresh.contains(&code.as_str()) =>
            {
                PlanError::SignInRequired(provider.name)
            }
            error => error,
        })
}

async fn token_request(
    client: &Client,
    provider: &PlanProvider,
    form: &[(&str, &str)],
) -> Result<TokenResponse, PlanError> {
    let mut response = client
        .post(provider.oauth.token)
        .form(form)
        .send()
        .await
        .map_err(|_| PlanError::Network)?;
    let status = response.status();
    let bytes = read_limited(&mut response, MAX_METADATA_BYTES).await?;
    if status.is_success() {
        let token: TokenResponse =
            serde_json::from_slice(&bytes).map_err(|_| PlanError::InvalidTokenResponse)?;
        if token.access_token.is_empty()
            || token
                .token_type
                .as_deref()
                .is_some_and(|kind| !kind.eq_ignore_ascii_case("bearer"))
        {
            return Err(PlanError::InvalidTokenResponse);
        }
        return Ok(token);
    }
    if status.is_server_error() {
        return Err(PlanError::Network);
    }
    Err(PlanError::TokenRejected(oauth_error_code(&bytes)))
}

pub(crate) fn oauth_error_code(bytes: &[u8]) -> String {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let code = value
        .get("error")
        .and_then(|error| error.as_str().or_else(|| error.get("code")?.as_str()));
    sanitized_code(code.unwrap_or("unknown"))
}

pub(crate) async fn read_limited(
    response: &mut reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, PlanError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| PlanError::Network)? {
        if chunk.len() > limit - bytes.len() {
            return Err(PlanError::Discovery);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[derive(Deserialize)]
pub(crate) struct Discovery {
    issuer: String,
    pub(crate) jwks_uri: String,
    pub(crate) revocation_endpoint: Option<String>,
}

pub(crate) async fn discovery(
    client: &Client,
    provider: &PlanProvider,
) -> Result<Discovery, PlanError> {
    let discovery: Discovery = get_json(client, provider.oauth.discovery).await?;
    let trusted = |url: &str| url.starts_with("https://");
    if discovery.issuer.trim_end_matches('/') != provider.oauth.issuer
        || !trusted(&discovery.jwks_uri)
        || discovery
            .revocation_endpoint
            .as_deref()
            .is_some_and(|url| !trusted(url))
    {
        return Err(PlanError::Discovery);
    }
    Ok(discovery)
}

#[derive(Deserialize)]
pub(crate) struct JwkSet {
    pub(crate) keys: Vec<Jwk>,
}

#[derive(Deserialize)]
pub(crate) struct Jwk {
    kty: String,
    kid: Option<String>,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    n: Option<String>,
    e: Option<String>,
}

pub(crate) async fn signing_keys(client: &Client, jwks_uri: &str) -> Result<JwkSet, PlanError> {
    get_json(client, jwks_uri).await
}

async fn get_json<T: for<'de> Deserialize<'de>>(
    client: &Client,
    url: &str,
) -> Result<T, PlanError> {
    let mut response = client
        .get(url)
        .send()
        .await
        .map_err(|_| PlanError::Network)?;
    if !response.status().is_success() {
        return Err(if response.status().is_server_error() {
            PlanError::Network
        } else {
            PlanError::Discovery
        });
    }
    let bytes = read_limited(&mut response, MAX_METADATA_BYTES).await?;
    serde_json::from_slice(&bytes).map_err(|_| PlanError::Discovery)
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) struct Identity {
    pub(crate) subject: String,
    pub(crate) email: Option<String>,
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
    kid: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct IdClaims {
    iss: String,
    aud: Audience,
    exp: u64,
    nonce: Option<String>,
    sub: String,
    email: Option<String>,
}

/// Verifies an RS256 ID token signature, issuer, audience, expiry and nonce.
pub(crate) fn verify_id_token(
    token: &str,
    keys: &[Jwk],
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: u64,
) -> Result<Identity, PlanError> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(sig), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(PlanError::IdToken("malformed token"));
    };
    let decode = |part: &str| {
        LENIENT_URL_SAFE
            .decode(part)
            .map_err(|_| PlanError::IdToken("malformed token"))
    };
    let header: JwtHeader = serde_json::from_slice(&decode(header)?)
        .map_err(|_| PlanError::IdToken("malformed header"))?;
    if header.alg != "RS256" {
        return Err(PlanError::IdToken("unsupported signature algorithm"));
    }
    let signed = &token[..token.len() - sig.len() - 1];
    let sig = decode(sig)?;
    let verified = keys
        .iter()
        .filter(|key| {
            key.kty == "RSA"
                && key.usage.as_deref().is_none_or(|usage| usage == "sig")
                && key.alg.as_deref().is_none_or(|alg| alg == "RS256")
                && (header.kid.is_none() || key.kid == header.kid)
        })
        .any(|key| {
            let (Some(n), Some(e)) = (key.n.as_deref(), key.e.as_deref()) else {
                return false;
            };
            let (Ok(n), Ok(e)) = (LENIENT_URL_SAFE.decode(n), LENIENT_URL_SAFE.decode(e)) else {
                return false;
            };
            signature::RsaPublicKeyComponents { n: &n, e: &e }
                .verify(
                    &signature::RSA_PKCS1_2048_8192_SHA256,
                    signed.as_bytes(),
                    &sig,
                )
                .is_ok()
        });
    if !verified {
        return Err(PlanError::IdToken("signature verification failed"));
    }
    let claims: IdClaims = serde_json::from_slice(&decode(payload)?)
        .map_err(|_| PlanError::IdToken("malformed claims"))?;
    if claims.iss.trim_end_matches('/') != issuer {
        return Err(PlanError::IdToken("unexpected issuer"));
    }
    let audience = match &claims.aud {
        Audience::One(aud) => aud == client_id,
        Audience::Many(aud) => aud.iter().any(|aud| aud == client_id),
    };
    if !audience {
        return Err(PlanError::IdToken("unexpected audience"));
    }
    if claims.exp.saturating_add(CLOCK_SKEW) <= now {
        return Err(PlanError::IdToken("expired"));
    }
    if claims.nonce.as_deref() != Some(nonce) {
        return Err(PlanError::IdToken("nonce mismatch"));
    }
    if claims.sub.is_empty() {
        return Err(PlanError::IdToken("missing subject"));
    }
    Ok(Identity {
        subject: claims.sub,
        email: claims.email,
    })
}

/// A one-shot HTTP listener for the loopback redirect on `127.0.0.1`.
pub(crate) struct Loopback {
    listener: TcpListener,
    callback_path: &'static str,
}

impl Loopback {
    pub(crate) fn bind(provider: &PlanProvider) -> Result<Self, PlanError> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, provider.oauth.preferred_port))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .map_err(PlanError::Loopback)?;
        Ok(Self {
            listener,
            callback_path: provider.oauth.callback_path,
        })
    }

    pub(crate) fn redirect_uri(&self) -> Result<String, PlanError> {
        let port = self
            .listener
            .local_addr()
            .map_err(PlanError::Loopback)?
            .port();
        Ok(format!("http://127.0.0.1:{port}{}", self.callback_path))
    }

    /// Waits for the redirect and returns its query string.
    pub(crate) fn wait(
        &self,
        deadline: Instant,
        cancelled: &AtomicBool,
    ) -> Result<String, PlanError> {
        self.listener
            .set_nonblocking(true)
            .map_err(PlanError::Loopback)?;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(PlanError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(PlanError::TimedOut);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if let Some(query) = answer(stream, self.callback_path) {
                        return Ok(query);
                    }
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(PlanError::Loopback(error)),
            }
        }
    }
}

const RECEIVED_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Plume</title></head><body style=\"font-family:system-ui,sans-serif;margin:3rem\"><h1>Plume</h1><p>The ChatGPT sign-in response was received. You can close this window and return to Plume.</p></body></html>";

fn answer(mut stream: TcpStream, callback_path: &str) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut request = Vec::new();
    let mut buffer = [0_u8; 2048];
    while !request.windows(4).any(|window| window == b"\r\n\r\n") && request.len() < 16 * 1024 {
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => request.extend_from_slice(&buffer[..read]),
        }
    }
    let target = callback_target(&request, callback_path);
    let (status, body) = match target {
        Some(_) => ("200 OK", RECEIVED_PAGE),
        None => ("404 Not Found", "Not found"),
    };
    let content_type = if target.is_some() {
        "text/html; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.flush();
    target
}

/// Returns the query of a `GET /auth/callback?...` request line.
fn callback_target(request: &[u8], callback_path: &str) -> Option<String> {
    let line = request.split(|byte| *byte == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim_end_matches('\r');
    let mut words = line.split(' ');
    let (Some("GET"), Some(target), Some(version)) = (words.next(), words.next(), words.next())
    else {
        return None;
    };
    if !version.starts_with("HTTP/1.") {
        return None;
    }
    let (path, query) = target.split_once('?')?;
    (path == callback_path).then(|| query.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::subscription::OPENAI;
    use ring::rsa::PublicKeyComponents;

    pub(crate) const SIGNING_KEY: &[u8] = include_bytes!("test-signing-key.pk8");

    pub(crate) fn signed_token(claims: &serde_json::Value, kid: &str) -> String {
        let key = signature::RsaKeyPair::from_pkcs8(SIGNING_KEY).unwrap();
        let header = URL_SAFE_NO_PAD
            .encode(serde_json::json!({ "alg": "RS256", "kid": kid, "typ": "JWT" }).to_string());
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let signed = format!("{header}.{payload}");
        let mut sig = vec![0; key.public().modulus_len()];
        key.sign(
            &signature::RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            signed.as_bytes(),
            &mut sig,
        )
        .unwrap();
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(sig))
    }

    pub(crate) fn jwk(kid: &str) -> Jwk {
        let key = signature::RsaKeyPair::from_pkcs8(SIGNING_KEY).unwrap();
        let public = PublicKeyComponents::<Vec<u8>>::from(key.public());
        Jwk {
            kty: "RSA".into(),
            kid: Some(kid.into()),
            alg: Some("RS256".into()),
            usage: Some("sig".into()),
            n: Some(URL_SAFE_NO_PAD.encode(public.n)),
            e: Some(URL_SAFE_NO_PAD.encode(public.e)),
        }
    }

    fn claims(nonce: &str) -> serde_json::Value {
        serde_json::json!({
            "iss": OPENAI.oauth.issuer,
            "aud": "oaiapp_fixture",
            "exp": 2_000_000_000_u64,
            "iat": 1_900_000_000_u64,
            "nonce": nonce,
            "sub": "user-fixture",
            "email": "author@example.test",
        })
    }

    fn attempt(client_id: Option<&str>) -> AuthorizationAttempt {
        let mut attempt = AuthorizationAttempt::new(
            &OPENAI,
            client_id.map(str::to_owned),
            "http://127.0.0.1:1455/auth/callback".into(),
        )
        .unwrap();
        attempt.state = "fixture-state".into();
        attempt
    }

    #[test]
    fn pkce_challenge_matches_the_rfc_7636_example() {
        assert_eq!(
            code_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let first = random_token().unwrap();
        assert_eq!(first.len(), 43);
        assert_ne!(first, random_token().unwrap());
    }

    #[test]
    fn first_registration_requests_identity_plan_scope_and_dynamic_client() {
        let attempt = attempt(None);
        let url = Url::parse(&attempt.authorize_url("urn:uuid:host", None, false)).unwrap();
        assert_eq!(url.as_str().split('?').next(), Some(OPENAI.oauth.authorize));
        let query: HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(query["client_id"], "dynamic_agent_client");
        assert_eq!(query["agent_name_hint"], "Plume");
        assert_eq!(query["ext_agent_host_id"], "urn:uuid:host");
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["redirect_uri"], "http://127.0.0.1:1455/auth/callback");
        assert_eq!(
            query["scope"],
            "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct"
        );
        assert_eq!(query["resource"], "https://api.openai.com/v1");
        assert_eq!(query["state"], "fixture-state");
        assert_eq!(query["nonce"], attempt.nonce);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["code_challenge"], code_challenge(&attempt.verifier));
        assert!(!query.contains_key("prompt"));
        assert!(!query.contains_key("id_token_hint"));
    }

    #[test]
    fn reauthorization_reuses_the_issued_client_and_can_request_consent() {
        let url =
            attempt(Some("oaiapp_fixture")).authorize_url("urn:uuid:host", Some("hint"), true);
        let query: HashMap<_, _> = Url::parse(&url)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        assert_eq!(query["client_id"], "oaiapp_fixture");
        assert!(!query.contains_key("agent_name_hint"));
        assert_eq!(query["id_token_hint"], "hint");
        assert_eq!(query["prompt"], "consent");
    }

    #[test]
    fn callback_checks_state_before_consent_and_registration() {
        let first = attempt(None);
        assert!(matches!(
            parse_callback(&first, "code=c&state=other&client_id=oaiapp_x"),
            Err(PlanError::StateMismatch)
        ));
        assert!(matches!(
            parse_callback(&first, "error=access_denied"),
            Err(PlanError::StateMismatch)
        ));
        assert_eq!(
            parse_callback(&first, "error=access_denied&state=fixture-state").unwrap(),
            Callback::Denied
        );
        assert!(matches!(
            parse_callback(&first, "code=c&state=fixture-state"),
            Err(PlanError::RegistrationIncomplete)
        ));
        assert!(matches!(
            parse_callback(
                &first,
                "code=c&state=fixture-state&client_id=dynamic_agent_client"
            ),
            Err(PlanError::RegistrationIncomplete)
        ));
        assert!(matches!(
            parse_callback(
                &first,
                "code=c&state=fixture-state&state=fixture-state&client_id=oaiapp_x"
            ),
            Err(PlanError::InvalidCallback)
        ));
        assert_eq!(
            parse_callback(
                &first,
                "code=c&scope=chatgpt.tokens.use.direct+openid&state=fixture-state&client_id=oaiapp_x"
            )
            .unwrap(),
            Callback::Code {
                code: "c".into(),
                client_id: "oaiapp_x".into()
            }
        );
        let returning = attempt(Some("oaiapp_x"));
        assert_eq!(
            parse_callback(&returning, "code=c&state=fixture-state").unwrap(),
            Callback::Code {
                code: "c".into(),
                client_id: "oaiapp_x".into()
            }
        );
        assert!(matches!(
            parse_callback(&returning, "code=c&state=fixture-state&client_id=oaiapp_y"),
            Err(PlanError::ClientMismatch)
        ));
    }

    #[test]
    fn id_token_requires_signature_issuer_audience_expiry_and_nonce() {
        let keys = [jwk("key-1")];
        let now = 1_950_000_000;
        let valid = signed_token(&claims("n-1"), "key-1");
        assert_eq!(
            verify_id_token(
                &valid,
                &keys,
                OPENAI.oauth.issuer,
                "oaiapp_fixture",
                "n-1",
                now
            )
            .unwrap(),
            Identity {
                subject: "user-fixture".into(),
                email: Some("author@example.test".into())
            }
        );
        let reject = |token: &str, client: &str, nonce: &str, now: u64| {
            verify_id_token(token, &keys, OPENAI.oauth.issuer, client, nonce, now)
                .unwrap_err()
                .to_string()
        };
        assert!(reject(&valid, "oaiapp_other", "n-1", now).contains("audience"));
        assert!(reject(&valid, "oaiapp_fixture", "n-2", now).contains("nonce"));
        assert!(reject(&valid, "oaiapp_fixture", "n-1", 2_100_000_000).contains("expired"));
        assert!(
            reject(
                &signed_token(&claims("n-1"), "key-2"),
                "oaiapp_fixture",
                "n-1",
                now
            )
            .contains("signature")
        );
        let mut issuer = claims("n-1");
        issuer["iss"] = "https://example.test".into();
        assert!(
            reject(
                &signed_token(&issuer, "key-1"),
                "oaiapp_fixture",
                "n-1",
                now
            )
            .contains("issuer")
        );
        let mut parts: Vec<_> = valid.split('.').map(str::to_owned).collect();
        let mut tampered = claims("n-1");
        tampered["sub"] = "someone-else".into();
        parts[1] = URL_SAFE_NO_PAD.encode(tampered.to_string());
        assert!(reject(&parts.join("."), "oaiapp_fixture", "n-1", now).contains("signature"));
        let none = format!(
            "{}.{}.",
            URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#),
            URL_SAFE_NO_PAD.encode(claims("n-1").to_string())
        );
        assert!(reject(&none, "oaiapp_fixture", "n-1", now).contains("algorithm"));
    }

    #[test]
    fn loopback_answers_only_the_callback_path() {
        assert_eq!(
            callback_target(
                b"GET /auth/callback?code=a&state=b HTTP/1.1\r\nHost: x\r\n\r\n",
                "/auth/callback"
            ),
            Some("code=a&state=b".into())
        );
        assert_eq!(
            callback_target(b"GET /callback?code=a HTTP/1.1\r\n\r\n", "/auth/callback"),
            None
        );
        assert_eq!(
            callback_target(
                b"POST /auth/callback?code=a HTTP/1.1\r\n\r\n",
                "/auth/callback"
            ),
            None
        );
        assert_eq!(
            callback_target(b"GET /favicon.ico HTTP/1.1\r\n\r\n", "/auth/callback"),
            None
        );
    }

    #[test]
    fn terminal_refresh_codes_are_recognized_from_oauth_errors() {
        assert_eq!(
            oauth_error_code(br#"{"error":"refresh_token_reused"}"#),
            "refresh_token_reused"
        );
        assert_eq!(
            oauth_error_code(br#"{"error":{"code":"invalid_grant"}}"#),
            "invalid_grant"
        );
        assert_eq!(oauth_error_code(b"<html>"), "unknown");
        assert!(
            OPENAI
                .oauth
                .terminal_refresh
                .contains(&"refresh_token_expired")
        );
    }
}
