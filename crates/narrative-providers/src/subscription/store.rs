use super::error::PlanError;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const REGISTRATION: &str = "registration.json";
const CREDENTIALS: &str = "credentials.bin";
const REFRESH_LOCK: &str = "refresh.lock";
const USAGE: &str = "usage.json";
/// Days of local usage history kept.
pub(crate) const USAGE_DAYS: u64 = 90;

/// Serializes usage updates within this process.
static USAGE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Plume's own completed plan requests for one UTC day. It holds counts only,
/// never request content.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct DayUsage {
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
}

impl DayUsage {
    pub(crate) fn add(&mut self, other: &Self) {
        self.requests += other.requests;
        self.input_tokens += other.input_tokens;
        self.output_tokens += other.output_tokens;
        self.reasoning_tokens += other.reasoning_tokens;
    }
}

/// Usage by day number since the Unix epoch, in UTC.
pub(crate) type UsageLog = std::collections::BTreeMap<u64, DayUsage>;
const STALE_LOCK: Duration = Duration::from_secs(30);

/// Non-secret installation state: the host ID, the issued client ID and the
/// identity it was issued for. Revoking a session keeps this registration.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Registration {
    pub(crate) ext_agent_host_id: String,
    pub(crate) client_id: Option<String>,
    pub(crate) subject: Option<String>,
    pub(crate) email: Option<String>,
    #[serde(default)]
    pub(crate) plan_notice_acknowledged: bool,
}

/// The credential record. It never derives `Debug` so tokens cannot reach logs.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Credentials {
    pub(crate) email: Option<String>,
    pub(crate) issuer: String,
    pub(crate) subject: String,
    pub(crate) client_id: String,
    pub(crate) ext_agent_host_id: String,
    pub(crate) id_token: Option<String>,
    pub(crate) access_token: String,
    pub(crate) refresh_token: String,
    pub(crate) token_type: String,
    pub(crate) expires_at: u64,
    pub(crate) scopes: Vec<String>,
    pub(crate) saved_at: u64,
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Installation-local storage, outside every project. Files are written
/// atomically and owner-only; on Windows the credentials are also sealed with
/// the user's DPAPI key.
pub(crate) struct Store {
    dir: PathBuf,
}

impl Store {
    pub(crate) fn new(dir: &Path) -> Self {
        Self { dir: dir.into() }
    }

    fn ensure_dir(&self) -> Result<(), PlanError> {
        fs::create_dir_all(&self.dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    fn read(&self, name: &str) -> Result<Option<Vec<u8>>, PlanError> {
        match fs::read(self.dir.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), PlanError> {
        self.ensure_dir()?;
        // `NamedTempFile` creates the file with owner-only permissions on Unix.
        let mut file = tempfile::NamedTempFile::new_in(&self.dir)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(self.dir.join(name))
            .map_err(|error| PlanError::Storage(error.error))?;
        Ok(())
    }

    pub(crate) fn registration(&self) -> Result<Option<Registration>, PlanError> {
        self.read(REGISTRATION)?
            .map(|bytes| serde_json::from_slice(&bytes).map_err(|_| PlanError::CorruptCredentials))
            .transpose()
    }

    pub(crate) fn save_registration(&self, registration: &Registration) -> Result<(), PlanError> {
        let bytes =
            serde_json::to_vec_pretty(registration).map_err(|_| PlanError::CorruptCredentials)?;
        self.write(REGISTRATION, &bytes)
    }

    pub(crate) fn credentials(&self) -> Result<Option<Credentials>, PlanError> {
        let Some(sealed) = self.read(CREDENTIALS)? else {
            return Ok(None);
        };
        let bytes = unseal(&sealed).ok_or(PlanError::CorruptCredentials)?;
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| PlanError::CorruptCredentials)
    }

    pub(crate) fn save_credentials(&self, credentials: &Credentials) -> Result<(), PlanError> {
        let bytes = serde_json::to_vec(credentials).map_err(|_| PlanError::CorruptCredentials)?;
        let sealed = seal(&bytes).ok_or_else(|| {
            PlanError::Storage(std::io::Error::other("could not protect the credentials"))
        })?;
        self.write(CREDENTIALS, &sealed)
    }

    pub(crate) fn clear_credentials(&self) -> Result<(), PlanError> {
        match fs::remove_file(self.dir.join(CREDENTIALS)) {
            Err(error) if error.kind() != ErrorKind::NotFound => Err(error.into()),
            _ => Ok(()),
        }
    }

    pub(crate) fn usage(&self) -> Result<UsageLog, PlanError> {
        Ok(self
            .read(USAGE)?
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default())
    }

    /// Adds one day's counts and drops days older than the kept history.
    pub(crate) fn record_usage(&self, day: u64, usage: &DayUsage) -> Result<(), PlanError> {
        let _guard = USAGE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut log = self.usage()?;
        log.entry(day).or_default().add(usage);
        log.retain(|kept, _| kept + USAGE_DAYS > day);
        let bytes = serde_json::to_vec(&log).map_err(|_| PlanError::CorruptCredentials)?;
        self.write(USAGE, &bytes)
    }

    /// Serializes refreshes across processes that share this installation.
    pub(crate) async fn refresh_lock(&self) -> Result<RefreshLock, PlanError> {
        self.ensure_dir()?;
        let path = self.dir.join(REFRESH_LOCK);
        for _ in 0..200 {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(RefreshLock { path }),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&path)
                        .and_then(|metadata| metadata.modified())
                        .ok()
                        .and_then(|modified| modified.elapsed().ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if stale {
                        let _ = fs::remove_file(&path);
                    } else {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(PlanError::Storage(std::io::Error::new(
            ErrorKind::TimedOut,
            "another Plume process is refreshing the plan sign-in",
        )))
    }
}

pub(crate) struct RefreshLock {
    path: PathBuf,
}

impl Drop for RefreshLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

const ENTROPY: &[u8] = b"plume.plan.credentials.v1";

fn seal(bytes: &[u8]) -> Option<Vec<u8>> {
    crate::secret::seal(bytes, ENTROPY)
}

fn unseal(bytes: &[u8]) -> Option<Vec<u8>> {
    crate::secret::unseal(bytes, ENTROPY)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials() -> Credentials {
        Credentials {
            email: Some("author@example.test".into()),
            issuer: "https://auth.openai.com".into(),
            subject: "user-fixture".into(),
            client_id: "oaiapp_fixture".into(),
            ext_agent_host_id: "urn:uuid:host".into(),
            id_token: None,
            access_token: "access-secret".into(),
            refresh_token: "refresh-secret".into(),
            token_type: "Bearer".into(),
            expires_at: 10,
            scopes: vec!["chatgpt.tokens.use.direct".into()],
            saved_at: 1,
        }
    }

    #[test]
    fn credentials_round_trip_without_plain_tokens_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("chatgpt"));
        assert!(store.credentials().unwrap().is_none());
        store.save_credentials(&credentials()).unwrap();
        let loaded = store.credentials().unwrap().unwrap();
        assert_eq!(loaded.access_token, "access-secret");
        assert_eq!(loaded.refresh_token, "refresh-secret");
        let raw = fs::read(dir.path().join("chatgpt").join(CREDENTIALS)).unwrap();
        let contains = |needle: &[u8]| raw.windows(needle.len()).any(|window| window == needle);
        assert_eq!(contains(b"refresh-secret"), cfg!(not(windows)));
        store.clear_credentials().unwrap();
        store.clear_credentials().unwrap();
        assert!(store.credentials().unwrap().is_none());
    }

    #[test]
    fn corrupted_credentials_are_reported_instead_of_used() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        store.write(CREDENTIALS, b"not sealed").unwrap();
        assert!(matches!(
            store.credentials(),
            Err(PlanError::CorruptCredentials)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn credential_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("chatgpt"));
        store.save_credentials(&credentials()).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("chatgpt").join(CREDENTIALS)), 0o600);
        assert_eq!(mode(&dir.path().join("chatgpt")), 0o700);
    }

    #[tokio::test]
    async fn refresh_lock_is_exclusive_until_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let lock = store.refresh_lock().await.unwrap();
        assert!(dir.path().join(REFRESH_LOCK).exists());
        drop(lock);
        assert!(!dir.path().join(REFRESH_LOCK).exists());
        let _again = store.refresh_lock().await.unwrap();
    }
}
