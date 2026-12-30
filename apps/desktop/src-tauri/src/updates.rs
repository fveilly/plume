//! Newer versions of Plume, from its releases on GitHub. Plume looks for one when the author asks or
//! agreed to it, and downloads and installs one only on their click.
use crate::{Desktop, UiResult, message, preferences, problems, recent};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex, time::Duration};
use tauri::{AppHandle, Manager, State, ipc::Channel, utils::config::BundleType};
use tauri_plugin_updater::{Error, Update, UpdaterExt};
use uuid::Uuid;

/// Tells the Plume that starts after an update what to open again.
const RESUME: &str = "after-update.json";

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    /// Checked against the key of Plume, and ready to install.
    downloaded: Mutex<Option<(Update, Vec<u8>)>>,
    cancel: tokio::sync::Notify,
}

#[derive(Serialize)]
pub struct Found {
    version: String,
    current: String,
    changes: String,
}

#[derive(Deserialize, Serialize)]
pub struct Resume {
    version: String,
    /// The recent project that was open.
    project: Option<Uuid>,
}

/// Whether this Plume can replace itself. One built from the sources, or without the key that
/// checks an update, cannot.
pub fn supported(app: &AppHandle) -> bool {
    let has_key = app
        .config()
        .plugins
        .0
        .get("updater")
        .is_some_and(|settings| {
            settings["pubkey"]
                .as_str()
                .is_some_and(|key| !key.is_empty())
        });
    has_key
        && matches!(
            tauri::utils::platform::bundle_type(),
            Some(BundleType::Nsis | BundleType::Deb)
        )
}

#[tauri::command]
pub fn updates_supported(app: AppHandle) -> bool {
    supported(&app)
}

#[tauri::command]
pub async fn check_update(app: AppHandle, updates: State<'_, Updates>) -> UiResult<Option<Found>> {
    if !supported(&app) {
        return Ok(None);
    }
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        // The installer closes Plume from outside its own ending.
        .on_before_exit(problems::end)
        .build()
        .map_err(|error| unanswered(&error))?;
    let found = updater.check().await.map_err(|error| unanswered(&error))?;
    let shown = found.as_ref().map(|update| Found {
        version: update.version.clone(),
        current: update.current_version.clone(),
        changes: update.body.clone().unwrap_or_default(),
    });
    *updates.found.lock().map_err(message)? = found;
    Ok(shown)
}

/// Downloads the version that was found and checks its signature. Answers whether it is ready: not
/// when the author cancelled. `progress` gets the percentage.
#[tauri::command]
pub async fn download_update(
    updates: State<'_, Updates>,
    progress: Channel<u64>,
) -> UiResult<bool> {
    let update = updates.found.lock().map_err(message)?.clone();
    let update = update.ok_or("Look for a new version first.")?;
    let (mut received, mut shown) = (0, 0);
    let download = update.download(
        |chunk, total| {
            received += chunk as u64;
            let percent = total.map_or(0, |total| (received * 100 / total.max(1)).min(100));
            if percent > shown {
                shown = percent;
                let _ = progress.send(percent);
            }
        },
        || {},
    );
    let bytes = tokio::select! {
        bytes = download => bytes.map_err(|error| {
            problems::record("update", &error.to_string());
            refused(&error)
        })?,
        () = updates.cancel.notified() => return Ok(false),
    };
    *updates.downloaded.lock().map_err(message)? = Some((update, bytes));
    Ok(true)
}

#[tauri::command]
pub fn cancel_update(updates: State<'_, Updates>) {
    updates.cancel.notify_waiters();
}

/// Installs the update and ends Plume. The window saves the work of the author first.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    desktop: State<'_, Desktop>,
    updates: State<'_, Updates>,
) -> UiResult<()> {
    // The installer ends every Plume, also one that has not saved.
    if problems::another_runs(&app) {
        return Err("Another Plume is open. Close it, then update.".into());
    }
    let downloaded = updates.downloaded.lock().map_err(message)?.take();
    let (update, bytes) = downloaded.ok_or("Look for a new version first.")?;
    let project = desktop.current(None).ok().and_then(|editor| {
        let open = recent::entries(&app).ok()?;
        open.into_iter()
            .find(|entry| entry.project_id == editor.project_id())
            .map(|entry| entry.id)
    });
    let resume = resume_file(&app)?;
    let note = Resume {
        version: update.version.clone(),
        project,
    };
    preferences::write_file(&resume, &serde_json::to_vec(&note).map_err(message)?)?;
    // On Windows the installer ends Plume and opens the new one. On Linux Plume does it.
    #[cfg(target_os = "linux")]
    let (installed, bytes) = tauri::async_runtime::spawn_blocking(move || (install(&bytes), bytes))
        .await
        .map_err(message)?;
    #[cfg(not(target_os = "linux"))]
    let installed = update.install(&bytes).map_err(message);
    let Err(error) = installed else {
        #[cfg(target_os = "linux")]
        app.restart();
        #[cfg(not(target_os = "linux"))]
        return Ok(());
    };
    let _ = fs::remove_file(resume);
    problems::resume(&app);
    problems::record("update", &error);
    *updates.downloaded.lock().map_err(message)? = Some((update, bytes));
    Err("The update was not installed. Plume stays as it is; try again later.".into())
}

/// Gives the package, whose signature is checked, to the package manager. The system asks for the
/// password. Tauri would ask for it in a window of its own when the author says no to the system.
#[cfg(target_os = "linux")]
fn install(package: &[u8]) -> UiResult<()> {
    let folder = tempfile::tempdir().map_err(message)?;
    let path = folder.path().join("plume.deb");
    fs::write(&path, package).map_err(message)?;
    let status = std::process::Command::new("pkexec")
        .args(["apt-get", "install", "--yes"])
        .arg(&path)
        .status()
        .map_err(message)?;
    status.success().then_some(()).ok_or(status.to_string())
}

/// What an update left for this start, once.
#[tauri::command]
pub fn updated(app: AppHandle) -> Option<Resume> {
    let path = resume_file(&app).ok()?;
    let bytes = fs::read(&path).ok()?;
    fs::remove_file(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn resume_file(app: &AppHandle) -> UiResult<PathBuf> {
    let directory = app.path().app_config_dir().map_err(message)?;
    fs::create_dir_all(&directory).map_err(message)?;
    Ok(directory.join(RESUME))
}

fn unanswered(error: &Error) -> &'static str {
    match error {
        // GitHub answered, but without a version: none is published, or its list is out of reach.
        Error::ReleaseNotFound => {
            "GitHub has no version of Plume to offer right now. Try again later."
        }
        _ => {
            "Could not ask GitHub for a newer version. Check the internet connection and try again."
        }
    }
}

fn refused(error: &Error) -> &'static str {
    match error {
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => {
            "The downloaded file is not a genuine Plume update, so it was not installed."
        }
        _ => "The update could not be downloaded. Check the internet connection and try again.",
    }
}
