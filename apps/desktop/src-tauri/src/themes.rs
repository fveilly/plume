use crate::{UiResult, message};
use serde::Serialize;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use tauri::Manager;

const MAX_THEME_BYTES: u64 = 128 * 1024;

pub(crate) fn valid_name(name: &str) -> bool {
    name.len() <= 240
        && !name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\' | ':'))
        && Path::new(name)
            .file_stem()
            .is_some_and(|stem| !stem.is_empty())
        && Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
}

fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

fn theme_directory(window: &tauri::WebviewWindow) -> UiResult<PathBuf> {
    let path = window
        .path()
        .app_config_dir()
        .map_err(message)?
        .join("themes");
    fs::create_dir_all(&path).map_err(message)?;
    if is_link(&fs::symlink_metadata(&path).map_err(message)?) {
        return Err("The themes folder must be a local directory.".into());
    }
    Ok(path)
}

fn write_readme(directory: &Path) -> io::Result<()> {
    let path = directory.join("README.md");
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(include_bytes!("theme-readme.md")),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

#[derive(Serialize)]
pub(crate) struct ThemeCatalog {
    files: Vec<String>,
    active_css: Option<String>,
}

fn read_css(path: &Path) -> Option<String> {
    let mut css = String::new();
    File::open(path)
        .ok()?
        .take(MAX_THEME_BYTES + 1)
        .read_to_string(&mut css)
        .ok()?;
    (css.len() as u64 <= MAX_THEME_BYTES).then_some(css)
}

fn discover(directory: &Path, selected: &str) -> io::Result<ThemeCatalog> {
    let mut files = Vec::new();
    let mut active_css = None;
    for entry in fs::read_dir(directory)?.filter_map(Result::ok) {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_name(&name) {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || is_link(&metadata) || metadata.len() > MAX_THEME_BYTES {
            continue;
        }
        if name == selected {
            active_css = read_css(&path);
        }
        files.push(name);
    }
    files.sort_unstable();
    Ok(ThemeCatalog { files, active_css })
}

#[tauri::command]
pub(crate) async fn local_themes(
    window: tauri::WebviewWindow,
    selected: String,
) -> UiResult<ThemeCatalog> {
    tauri::async_runtime::spawn_blocking(move || {
        let directory = theme_directory(&window)?;
        if !directory.join("README.md").exists() {
            // Read-only theme folders can still be browsed and used.
            let _ = write_readme(&directory);
        }
        discover(&directory, &selected).map_err(message)
    })
    .await
    .map_err(message)?
}

#[tauri::command]
pub(crate) fn open_themes_folder(window: tauri::WebviewWindow) -> UiResult<()> {
    let path = theme_directory(&window)?;
    let _ = write_readme(&path);
    open_path(&path)
}

/// Shows a folder in the file manager of the system, or a file in its usual program.
pub(crate) fn open_path(path: &Path) -> UiResult<()> {
    #[cfg(target_os = "windows")]
    let mut opener = Command::new("explorer.exe");
    #[cfg(target_os = "macos")]
    let mut opener = Command::new("open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut opener = Command::new("xdg-open");
    opener.arg(path).spawn().map_err(message)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_the_guide_without_overwriting_user_edits() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("README.md");
        write_readme(fixture.path()).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(":scope"));
        fs::write(&path, "My theme notes").unwrap();
        write_readme(fixture.path()).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "My theme notes");
    }

    #[test]
    fn discovers_flat_css_files_and_reads_only_the_selected_theme() {
        let fixture = tempfile::tempdir().unwrap();
        let themes = fixture.path();
        fs::write(themes.join("Ink.CSS"), ":scope { --paper: #123; }").unwrap();
        fs::write(themes.join("Blue.css"), "body {}").unwrap();
        fs::write(themes.join("notes.md"), "").unwrap();
        fs::create_dir(themes.join("nested.css")).unwrap();
        fs::write(themes.join("nested.css/hidden.css"), "").unwrap();
        fs::write(
            themes.join("oversize.css"),
            vec![b' '; MAX_THEME_BYTES as usize + 1],
        )
        .unwrap();

        assert!(!valid_name("../outside.css"));
        assert!(!valid_name("C:\\outside.css"));
        let catalog = discover(themes, "Ink.CSS").unwrap();
        assert_eq!(catalog.files, ["Blue.css", "Ink.CSS"]);
        assert_eq!(
            catalog.active_css.as_deref(),
            Some(":scope { --paper: #123; }")
        );
        fs::remove_file(themes.join("Ink.CSS")).unwrap();
        assert!(discover(themes, "Ink.CSS").unwrap().active_css.is_none());
    }
}
