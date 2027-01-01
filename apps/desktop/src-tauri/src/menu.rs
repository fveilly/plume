use crate::{Desktop, UiResult, localization::Labels, message, recent, updates};
use std::sync::atomic::Ordering;
use tauri::{
    AppHandle, Emitter, LogicalPosition, Manager, Wry,
    menu::{Menu, MenuEvent, MenuItem, SubmenuBuilder},
};

pub fn localized(
    app: &AppHandle<Wry>,
    labels: &Labels,
    ai_enabled: bool,
) -> tauri::Result<Menu<Wry>> {
    let l = |id| labels.get(id);
    let item = |id, label, shortcut| MenuItem::with_id(app, id, l(label), true, shortcut);
    let projects = recent::entries(app).unwrap_or_default();
    let mut recent_menu =
        SubmenuBuilder::new(app, l("recent-projects")).enabled(!projects.is_empty());
    for project in projects {
        // Native menus interpret ampersands as mnemonics and tabs as shortcut columns.
        let name = project
            .name
            .replace(char::is_control, " ")
            .replace('&', "&&");
        recent_menu = recent_menu.text(format!("open-recent-project:{}", project.id), name);
    }
    let recent_menu = recent_menu.build()?;
    let mut file = SubmenuBuilder::new(app, l("file-menu"))
        .item(&item(
            "new-project",
            "new-project",
            Some("CmdOrCtrl+Shift+N"),
        )?)
        .item(&item("open-project", "open-project", Some("CmdOrCtrl+O"))?)
        .item(&recent_menu)
        .separator()
        .text("manuscript-settings", l("manuscript-settings-menu"))
        .item(&item("new-chapter", "new-chapter", Some("CmdOrCtrl+N"))?)
        .text("new-scene", l("new-scene"))
        .text("chapter-versions", l("chapter-versions"))
        .text("import-chapters", l("import-files"))
        .text("manage-books", l("manage-books"))
        .separator();
    if cfg!(feature = "export-docx") {
        file = file.text("export-docx", l("export-docx"));
    }
    if cfg!(feature = "export-epub") {
        file = file.text("export-epub", l("export-epub"));
    }
    let file = file
        .text("export-wiki", l("export-wiki"))
        .text("export-notebook", l("notebook-export"))
        .separator()
        .item(&item("save", "save", Some("CmdOrCtrl+S"))?)
        .item(&item("settings", "settings-menu", Some("CmdOrCtrl+,"))?)
        .item(&item("close", "close", Some("CmdOrCtrl+W"))?)
        .build()?;
    let redo = if cfg!(target_os = "macos") {
        "CmdOrCtrl+Shift+Z"
    } else {
        "CmdOrCtrl+Y"
    };
    // Windows takes AltGr for Ctrl+Alt, and some keyboards write a letter with AltGr+N. There the
    // page reads the keys, and the menu only shows them.
    let note = |id, name, key| {
        if cfg!(target_os = "windows") {
            let label = format!("{}\tCtrl+Alt+{key}", l(name));
            MenuItem::with_id(app, id, label, true, None::<&str>)
        } else {
            let keys = format!("CmdOrCtrl+Alt+{key}");
            MenuItem::with_id(app, id, l(name), true, Some(&keys))
        }
    };
    let edit = SubmenuBuilder::new(app, l("edit-menu"))
        .item(&item("undo", "undo", Some("CmdOrCtrl+Z"))?)
        .item(&item("redo", "redo", Some(redo))?)
        .separator()
        .cut_with_text(l("cut"))
        .copy_with_text(l("copy"))
        .paste_with_text(l("paste"))
        .select_all_with_text(l("select-all"))
        .separator()
        .item(&item("find", "find", Some("CmdOrCtrl+F"))?)
        .separator()
        .item(&note("new-idea", "note-new", "N")?)
        .item(&note("annotate", "note-annotate", "M")?)
        .build()?;
    let format = SubmenuBuilder::new(app, l("format-menu"))
        .item(&item("bold", "bold", Some("CmdOrCtrl+B"))?)
        .item(&item("italic", "italic", Some("CmdOrCtrl+I"))?)
        .item(&item("code", "code", Some("CmdOrCtrl+E"))?)
        .text("strike", l("strike"))
        .separator()
        .text("heading", l("heading"))
        .text("bullets", l("bullets"))
        .text("numbered", l("numbered"))
        .text("task-list", l("task-list"))
        .text("quote", l("quote"))
        .text("code-block", l("code-block"))
        .separator()
        .item(&item("link", "link", Some("CmdOrCtrl+K"))?)
        .text("image", l("image"))
        .text("rule", l("rule"))
        .text("table", l("table"))
        .text("add-footnote", l("add-footnote"))
        .build()?;
    let mut view = SubmenuBuilder::new(app, l("view-menu"))
        .text("open-manuscript-view", l("manuscript"))
        .text("open-notebook-view", l("notebook-short"))
        .text("open-worldbuilding-view", l("story-bible"))
        .text("open-translation-view", l("translation"))
        .separator()
        .item(&item("show-write", "write", Some("CmdOrCtrl+1"))?)
        .item(&item("show-split", "split", Some("CmdOrCtrl+2"))?)
        .item(&item("show-preview", "preview", Some("CmdOrCtrl+3"))?);
    if ai_enabled {
        view = view
            .item(&item("show-assisted", "assisted", Some("CmdOrCtrl+4"))?)
            .text("inspector", l("editorial-inspector"));
    }
    let view = view
        .item(&item(
            "open-diagnostics",
            "diagnostics",
            Some("CmdOrCtrl+Shift+M"),
        )?)
        .text("revision-diagnostics", l("diagnostics-revision-menu"))
        .text("open-notebook", l("notebook-menu"))
        .text("open-people", l("sheet-people-menu"))
        .text("statistics", l("statistics"))
        .item(&item("focus-mode", "focus-mode", Some("F11"))?)
        .build()?;
    let mut tools =
        SubmenuBuilder::new(app, l("tools-menu")).text("edit-range", l("edit-selection"));
    if ai_enabled {
        let rewrite_shortcut = if cfg!(target_os = "macos") {
            "CmdOrCtrl+Alt+J"
        } else {
            "Ctrl+Space"
        };
        tools = tools
            .item(&item(
                "rewrite-chat",
                "rewrite-chat",
                Some(rewrite_shortcut),
            )?)
            .text("open-authoring", l("revision-sessions"))
            .text("open-analysis-view", l("analyze-book"))
            .text("open-model-trial", l("model-trial-menu"))
            .text("open-council", l("council-menu"))
            .text("open-checks", l("checks-menu"));
    }
    let tools = tools
        .separator()
        .text("ai-change-history", l("rewrite-change-history"))
        .text("open-change-impact-view", l("review-changes"))
        .build()?;
    let mut help = SubmenuBuilder::new(app, l("help-menu"))
        .item(&item("shortcuts", "shortcuts", Some("F1"))?)
        .text("report-problem", l("problem-menu"))
        .separator();
    if updates::supported(app) {
        help = help.text("check-updates", l("update-menu"));
    }
    let help = help.text("about-plume", l("about-plume")).build()?;
    Menu::with_items(app, &[&file, &edit, &format, &view, &tools, &help])
}

/// Gives the window its menu. Without the bar, the menu stays for its shortcuts and its icon.
pub fn install(app: &AppHandle<Wry>, menu: Menu<Wry>) -> tauri::Result<()> {
    let handle = app.clone();
    // One turn of the main thread for both, so that the bar does not flash.
    app.run_on_main_thread(move || {
        if let Err(error) = handle.set_menu(menu).and_then(|_| arrange(&handle)) {
            eprintln!("Could not update the menu: {error}");
        }
    })
}

fn arrange(app: &AppHandle<Wry>) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window("main") else {
        return Ok(());
    };
    if app.state::<Desktop>().menu_bar.load(Ordering::Acquire) {
        window.show_menu()
    } else {
        window.hide_menu()
    }
}

#[tauri::command]
pub fn show_menu_bar(
    app: AppHandle<Wry>,
    desktop: tauri::State<'_, Desktop>,
    shown: bool,
) -> UiResult<()> {
    desktop.menu_bar.store(shown, Ordering::Release);
    arrange(&app).map_err(message)
}

/// Opens the whole menu under its icon, and answers when it closes. It is asynchronous because the
/// page must not wait inside its own message while the menu is open.
#[tauri::command]
pub async fn open_menu(window: tauri::WebviewWindow, x: f64, y: f64) -> UiResult<()> {
    match window.app_handle().menu() {
        Some(menu) => window
            .popup_menu_at(&menu, LogicalPosition::new(x, y))
            .map_err(message),
        None => Ok(()),
    }
}

pub fn dispatch(app: &AppHandle<Wry>, event: MenuEvent) {
    if let Some(window) = app.get_webview_window("main") {
        if event.id().as_ref() == "close" {
            let _ = window.close();
        } else {
            let _ = window.emit("editor-menu-action", event.id().as_ref());
        }
    }
}
