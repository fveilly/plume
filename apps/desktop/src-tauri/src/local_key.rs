//! The optional API key of each local OpenAI-compatible server, such as
//! llama.cpp or Strata. A key stays in installation-local app data, never in
//! settings or a project, and is never sent back to the page.

use crate::{UiResult, message, preferences::AiProvider};
use narrative_editor::{ApiKey, ApiKeyStore, LocalModel};
use tauri::Manager;

fn store(app: &tauri::AppHandle, server: AiProvider) -> UiResult<ApiKeyStore> {
    if !server.is_local() {
        return Err("Choose an AI connection.".into());
    }
    Ok(ApiKeyStore::new(
        &app.path()
            .app_local_data_dir()
            .map_err(message)?
            .join(String::from(server)),
    ))
}

pub fn load(app: &tauri::AppHandle, server: AiProvider) -> UiResult<Option<ApiKey>> {
    store(app, server)?.load().map_err(message)
}

pub fn remove(app: &tauri::AppHandle, server: AiProvider) -> UiResult<()> {
    store(app, server)?.remove().map_err(message)
}

/// The saved key's masked label, if a key is saved. The key itself never
/// leaves the backend.
#[tauri::command]
pub fn local_key_status(app: tauri::AppHandle, server: AiProvider) -> UiResult<Option<String>> {
    Ok(load(&app, server)?.as_ref().map(ApiKey::hint))
}

#[tauri::command]
pub fn local_key_save(
    app: tauri::AppHandle,
    server: AiProvider,
    key: String,
) -> UiResult<Option<String>> {
    let key = ApiKey::new(&key).map_err(message)?;
    store(&app, server)?.save(&key).map_err(message)?;
    Ok(Some(key.hint()))
}

#[tauri::command]
pub fn local_key_remove(app: tauri::AppHandle, server: AiProvider) -> UiResult<Option<String>> {
    remove(&app, server)?;
    Ok(None)
}

/// Lists the models the local server at `endpoint` offers, using the key saved for `server`.
#[tauri::command]
pub async fn local_models(
    app: tauri::AppHandle,
    server: AiProvider,
    endpoint: String,
) -> UiResult<Vec<LocalModel>> {
    let key = load(&app, server)?;
    narrative_editor::list_local_models(&endpoint, key.as_ref())
        .await
        .map_err(message)
}
