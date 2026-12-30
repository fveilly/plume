use crate::{Desktop, UiResult, message, preferences};
use narrative_editor::{Editor, Workspace};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

const VERSION: u32 = 1;
const LIMIT: usize = 12;
const FILE: &str = "recent-projects.json";

#[derive(Serialize, Deserialize)]
pub struct RecentProject {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    path: PathBuf,
    opened_at_ms: i64,
}

#[derive(Serialize, Deserialize)]
struct History {
    version: u32,
    projects: Vec<RecentProject>,
}

impl History {
    fn read(directory: &Path) -> UiResult<Self> {
        let bytes = match fs::read(directory.join(FILE)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    version: VERSION,
                    projects: Vec::new(),
                });
            }
            Err(error) => return Err(message(error)),
        };
        let mut history: Self = serde_json::from_slice(&bytes).map_err(message)?;
        if history.version != VERSION {
            return Err("Unsupported recent project history version.".into());
        }
        history.projects.truncate(LIMIT);
        Ok(history)
    }
}

fn update_history(
    directory: &Path,
    edit: impl FnOnce(&mut Vec<RecentProject>),
) -> UiResult<Vec<RecentProject>> {
    fs::create_dir_all(directory).map_err(message)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(directory.join("recent-projects.lock"))
        .map_err(message)?;
    lock.lock().map_err(message)?;
    let mut history = History::read(directory)?;
    edit(&mut history.projects);
    history.projects.truncate(LIMIT);
    preferences::write_file(
        &directory.join(FILE),
        &serde_json::to_vec_pretty(&history).map_err(message)?,
    )?;
    Ok(history.projects)
}

fn record(directory: &Path, path: &Path, project_id: Uuid, name: &str) -> UiResult<()> {
    let path = path.canonicalize().map_err(message)?;
    update_history(directory, |projects| {
        let previous = projects
            .iter()
            .position(|entry| entry.path == path)
            .map(|index| projects.remove(index));
        projects.insert(
            0,
            RecentProject {
                id: previous
                    .filter(|entry| entry.project_id == project_id)
                    .map_or_else(Uuid::new_v4, |entry| entry.id),
                project_id,
                name: name.into(),
                path,
                opened_at_ms: chrono::Utc::now().timestamp_millis(),
            },
        );
    })?;
    Ok(())
}

fn forget(directory: &Path, id: Uuid) -> UiResult<Vec<RecentProject>> {
    update_history(directory, |projects| {
        projects.retain(|entry| entry.id != id)
    })
}

pub fn remember_open(app: &AppHandle, path: &Path, workspace: &Workspace) {
    let result = app
        .path()
        .app_config_dir()
        .map_err(message)
        .and_then(|directory| record(&directory, path, workspace.project_id, &workspace.name));
    if let Err(error) = result {
        eprintln!("Could not update recent projects: {error}");
    }
}

pub fn entries(app: &AppHandle) -> UiResult<Vec<RecentProject>> {
    let directory = app.path().app_config_dir().map_err(message)?;
    Ok(History::read(&directory)?.projects)
}

#[tauri::command]
pub async fn recent_projects(app: AppHandle) -> UiResult<Vec<RecentProject>> {
    entries(&app).map_err(|_| {
        preferences::active_labels(&app)
            .get("recent-projects-unavailable")
            .to_owned()
    })
}

#[tauri::command]
pub async fn forget_recent_project(app: AppHandle, id: Uuid) -> UiResult<Vec<RecentProject>> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = app.path().app_config_dir().map_err(message)?;
        forget(&directory, id).map_err(|_| {
            preferences::active_labels(&app)
                .get("recent-project-forget-error")
                .to_owned()
        })
    })
    .await
    .map_err(message)?
}

#[tauri::command]
pub async fn open_recent_project(app: AppHandle, id: Uuid) -> UiResult<Workspace> {
    tauri::async_runtime::spawn_blocking(move || {
        let labels = preferences::active_labels(&app);
        let unavailable = || labels.get("recent-project-unavailable").to_owned();
        let projects =
            entries(&app).map_err(|_| labels.get("recent-projects-unavailable").to_owned())?;
        let entry = projects
            .into_iter()
            .find(|entry| entry.id == id)
            .ok_or_else(unavailable)?;
        let editor = Editor::open_matching(&entry.path, entry.project_id)
            .map_err(|_| unavailable())?
            .ok_or_else(unavailable)?;
        app.state::<Desktop>()
            .activate_project(&app, editor, &entry.path)
    })
    .await
    .map_err(message)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_reopens_in_order_and_moves_a_project_to_the_front_without_duplicating_it() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config");
        assert!(History::read(&config).unwrap().projects.is_empty());
        let first = directory.path().join("First");
        let second = directory.path().join("Second");
        let editor = Editor::create(&first, "en-GB".parse().unwrap()).unwrap();
        let project_id = editor.project_id();
        fs::create_dir(&second).unwrap();
        record(&config, &first, project_id, "First").unwrap();
        let id = History::read(&config).unwrap().projects[0].id;
        record(&config, &second, Uuid::new_v4(), "Second").unwrap();
        record(&config, &first.join("."), project_id, "Updated title").unwrap();
        let projects = History::read(&config).unwrap().projects;
        assert_eq!(projects.len(), 2);
        assert_eq!(projects[0].id, id);
        assert_eq!(projects[0].name, "Updated title");
        assert_eq!(projects[1].name, "Second");
        let reopened = Editor::open_matching(&projects[0].path, project_id)
            .unwrap()
            .unwrap();
        assert_eq!(reopened.project_id(), project_id);
        assert!(
            Editor::open_matching(&projects[0].path, Uuid::new_v4())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn recent_history_is_bounded_and_ignores_failed_opens() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config");
        for index in 0..=LIMIT {
            let name = format!("Project {index}");
            let path = directory.path().join(&name);
            fs::create_dir(&path).unwrap();
            record(&config, &path, Uuid::new_v4(), &name).unwrap();
        }
        assert!(
            record(
                &config,
                &directory.path().join("Missing"),
                Uuid::new_v4(),
                "Missing"
            )
            .is_err()
        );
        let projects = History::read(&config).unwrap().projects;
        assert_eq!(projects.len(), LIMIT);
        assert_eq!(projects[0].name, format!("Project {LIMIT}"));
        assert_eq!(projects.last().unwrap().name, "Project 1");
    }

    #[test]
    fn forgetting_a_recent_project_only_changes_history() {
        let directory = tempfile::tempdir().unwrap();
        let config = directory.path().join("config");
        let first = directory.path().join("First");
        let second = directory.path().join("Second");
        let project_id = Editor::create(&first, "en-GB".parse().unwrap())
            .unwrap()
            .project_id();
        fs::create_dir(&second).unwrap();
        record(&config, &first, project_id, "First").unwrap();
        record(&config, &second, Uuid::new_v4(), "Second").unwrap();
        let id = History::read(&config).unwrap().projects[1].id;
        let remaining = forget(&config, id).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(History::read(&config).unwrap().projects[0].name, "Second");
        assert!(Editor::open_matching(&first, project_id).unwrap().is_some());
        assert_eq!(forget(&config, id).unwrap()[0].id, remaining[0].id);
    }
}
