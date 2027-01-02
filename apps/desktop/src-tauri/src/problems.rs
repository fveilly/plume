//! What a problem report needs: a short journal of what went wrong, without any text of the author.
use crate::{UiResult, message, preferences};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    panic::AssertUnwindSafe,
    path::{Path, PathBuf},
    pin::pin,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    task::Poll,
};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

/// What the window gets instead of the answer of a task that broke. It has its own text there.
const INTERNAL: &str = "internal_problem";
/// The journal is cut to its last part above the first size.
const FULL: u64 = 64 * 1024;
const KEPT: usize = 32 * 1024;
/// A line of the journal says what broke, not more.
const LINE: usize = 600;

static JOURNAL: OnceLock<PathBuf> = OnceLock::new();
/// Locked while this Plume runs, and gone once it closed normally.
static SESSION: Mutex<Option<(PathBuf, File)>> = Mutex::new(None);
static BROKE_BEFORE: AtomicBool = AtomicBool::new(false);

/// Starts the journal, and notes a Plume that ended without closing.
pub(crate) fn start(app: &tauri::AppHandle) {
    let Ok(directory) = app.path().app_log_dir() else {
        return;
    };
    if fs::create_dir_all(&directory).is_err() {
        return;
    }
    let _ = JOURNAL.set(directory.join("problems.log"));
    for broke in ended_without_closing(&directory) {
        record("stop", "The previous Plume ended without closing.");
        BROKE_BEFORE.fetch_or(broke, Ordering::AcqRel);
    }
    if let Ok(mut session) = SESSION.lock() {
        *session = begin(&directory, std::process::id());
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let place = panic
            .location()
            .map(|place| format!("{}:{}", short(place.file()), place.line()))
            .unwrap_or_default();
        record("crash", &format!("{place} {}", said(panic.payload())));
        if let Ok(mut session) = SESSION.try_lock()
            && let Some((_, file)) = session.as_mut()
        {
            let _ = file.write_all(b"!");
        }
        before(panic);
    }));
}

/// Plume closes normally.
pub(crate) fn end() {
    if let Ok(mut session) = SESSION.lock()
        && let Some((path, file)) = session.take()
    {
        drop(file);
        let _ = fs::remove_file(path);
    }
}

/// Plume goes on after an ending that did not happen.
pub(crate) fn resume(app: &tauri::AppHandle) {
    if let Ok(directory) = app.path().app_log_dir()
        && let Ok(mut session) = SESSION.lock()
        && session.is_none()
    {
        *session = begin(&directory, std::process::id());
    }
}

/// Whether another Plume of this user is open.
pub(crate) fn another_runs(app: &tauri::AppHandle) -> bool {
    app.path()
        .app_log_dir()
        .is_ok_and(|directory| locked_by_another(&directory, std::process::id()))
}

fn locked_by_another(directory: &Path, process: u32) -> bool {
    let own = directory.join(format!("{process}.running"));
    fs::read_dir(directory).is_ok_and(|entries| {
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|kind| kind == "running") && *path != own)
            .any(|path| {
                File::open(path).is_ok_and(|file| {
                    matches!(file.try_lock_shared(), Err(fs::TryLockError::WouldBlock))
                })
            })
    })
}

fn begin(directory: &Path, process: u32) -> Option<(PathBuf, File)> {
    let path = directory.join(format!("{process}.running"));
    let file = File::create(&path).ok()?;
    file.try_lock().ok()?;
    Some((path, file))
}

/// One entry for each Plume that ended without closing: whether something had broken in it.
fn ended_without_closing(directory: &Path) -> Vec<bool> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "running"))
        .filter_map(|path| {
            let mut file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
            // Another Plume that is still running keeps its own locked.
            file.try_lock().ok()?;
            let mut broke = String::new();
            file.read_to_string(&mut broke).ok()?;
            drop(file);
            fs::remove_file(path).ok()?;
            Some(!broke.is_empty())
        })
        .collect()
}

/// The end of a source path. The start can name the folders of whoever built Plume.
fn short(path: &str) -> String {
    let parts: Vec<_> = path.split(['/', '\\']).collect();
    parts[parts.len().saturating_sub(3)..].join("/")
}

/// What a panic said, without what it quotes: that can be the author's text.
fn said(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(fixed) = payload.downcast_ref::<&str>() {
        return (*fixed).into();
    }
    let text = payload.downcast_ref::<String>().map_or("", String::as_str);
    const UNWRAPPED: &str = "called `Result::unwrap()` on an `Err` value: ";
    let (start, rest) = text
        .strip_prefix(UNWRAPPED)
        .map_or(("", text), |rest| (UNWRAPPED, rest));
    match rest.split_once(['"', '\'', '`', '«', '“', '‘']) {
        Some((plain, _)) => format!("{start}{plain}…"),
        None => text.into(),
    }
}

pub(crate) fn record(kind: &str, text: &str) {
    if let Some(path) = JOURNAL.get() {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = append(path, &format!("{now} {kind}"), text);
    }
}

fn append(path: &Path, start: &str, text: &str) -> std::io::Result<()> {
    let line: String = text
        .split(char::is_control)
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" / ")
        .chars()
        .take(LINE)
        .collect();
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    if file.metadata()?.len() > FULL {
        let mut all = String::new();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_string(&mut all)?;
        fs::write(path, last(&all, KEPT))?;
    }
    writeln!(file, "{start} {line}")
}

/// The last whole lines that fit in a size.
fn last(text: &str, size: usize) -> &str {
    if text.len() <= size {
        return text;
    }
    let cut = text.ceil_char_boundary(text.len() - size);
    text[cut..].split_once('\n').map_or("", |(_, rest)| rest)
}

/// Runs a task of the window. One that breaks is answered too: the window would wait forever.
pub(crate) async fn answered<T>(work: impl Future<Output = UiResult<T>>) -> UiResult<T> {
    let mut work = pin!(work);
    let result = std::future::poll_fn(|context| {
        std::panic::catch_unwind(AssertUnwindSafe(|| work.as_mut().poll(context)))
            .unwrap_or_else(|_| Poll::Ready(Err(INTERNAL.into())))
    })
    .await;
    // The same from a thread that the task waited for.
    result.map_err(|error| {
        if error.starts_with("task ") && error.contains(" panicked") {
            INTERNAL.into()
        } else {
            error
        }
    })
}

#[derive(Serialize)]
pub struct ProblemFacts {
    version: String,
    installed: bool,
    system: String,
    web_view: String,
    journal: String,
}

#[tauri::command]
pub fn problem_facts(app: tauri::AppHandle) -> ProblemFacts {
    let journal = JOURNAL.get().and_then(|path| fs::read_to_string(path).ok());
    ProblemFacts {
        version: app.package_info().version.to_string(),
        installed: !cfg!(debug_assertions),
        system: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        web_view: tauri::webview_version().unwrap_or_default(),
        journal: last(&journal.unwrap_or_default(), 8 * 1024).into(),
    }
}

/// Whether the last Plume broke and never closed. Says it once.
#[tauri::command]
pub fn broke_before() -> bool {
    BROKE_BEFORE.swap(false, Ordering::AcqRel)
}

/// The window sends what failed without the values the message had.
#[tauri::command]
pub fn record_problem(kind: String, text: String) {
    let kind = if kind == "window" { "window" } else { "error" };
    record(kind, &text);
}

#[tauri::command]
pub async fn save_problem_report(app: tauri::AppHandle, text: String) -> UiResult<bool> {
    let labels = preferences::active_labels(&app);
    let Some(destination) = app
        .dialog()
        .file()
        .set_title(labels.get("problem-title"))
        .set_file_name(format!(
            "plume-report-{}.txt",
            chrono::Local::now().format("%Y-%m-%d")
        ))
        .add_filter("Text", &["txt"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = destination.into_path().map_err(message)?;
    preferences::write_file(&path, text.as_bytes())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_is_recorded_without_the_text_it_quotes() {
        let text = String::from("Élise ferma la porte");
        let cut = std::panic::catch_unwind(|| text[..1].len()).unwrap_err();
        let words = said(&*cut);
        assert!(words.contains("not a char boundary"), "{words}");
        assert!(!words.contains('É') && !words.contains("porte"), "{words}");
        let unwrapped = format!("called `Result::unwrap()` on an `Err` value: {text:?}");
        let words = said(&unwrapped);
        assert!(words.starts_with("called `Result::unwrap()`"), "{words}");
        assert!(!words.contains("Élise"), "{words}");
        assert_eq!(said(&"fixed `text`"), "fixed `text`");
    }

    #[test]
    fn a_source_path_never_names_the_folders_of_a_computer() {
        assert_eq!(
            short(r"C:\Users\someone\.cargo\registry\src\index\serde-1.0\src\lib.rs"),
            "serde-1.0/src/lib.rs"
        );
        assert_eq!(short("src/main.rs"), "src/main.rs");
    }

    #[test]
    fn the_journal_keeps_its_last_lines() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("problems.log");
        for number in 0..400 {
            append(
                &path,
                "now error",
                &format!("{number}\n{}", "é".repeat(400)),
            )
            .unwrap();
        }
        let journal = fs::read_to_string(&path).unwrap();
        assert!(journal.len() as u64 <= FULL + 2 * LINE as u64);
        assert!(journal.lines().all(|line| line.starts_with("now error ")));
        assert!(
            journal
                .lines()
                .last()
                .unwrap()
                .starts_with("now error 399 / é")
        );
        assert_eq!(last("one\ntwo\nthree", 6), "three");
        assert_eq!(last("one\ntwo", 60), "one\ntwo");
    }

    #[test]
    fn a_plume_that_ended_without_closing_is_told_from_one_that_runs() {
        // A program that another test starts holds the open files for an instant, outside Windows.
        // Dropping a file then keeps its lock a little longer, and unlocking it does not.
        let ends = |(_, file): (PathBuf, File)| file.unlock().unwrap();
        let fixture = tempfile::tempdir().unwrap();
        let here = fixture.path();
        let running = begin(here, 1).unwrap();
        assert!(ended_without_closing(here).is_empty());
        assert!(locked_by_another(here, 2) && !locked_by_another(here, 1));
        let mut broken = begin(here, 2).unwrap();
        broken.1.write_all(b"!").unwrap();
        ends(broken);
        ends(begin(here, 3).unwrap());
        let mut ended = ended_without_closing(here);
        ended.sort_unstable();
        assert_eq!(ended, [false, true]);
        assert!(ended_without_closing(here).is_empty());
        ends(running);
        assert!(!locked_by_another(here, 2));
    }

    #[test]
    fn a_task_that_breaks_is_answered() {
        let run = tauri::async_runtime::block_on::<std::pin::Pin<Box<dyn Future<Output = _>>>>;
        assert_eq!(run(Box::pin(answered(async { Ok(3) }))), Ok(3));
        let broken = answered(async {
            tokio::task::yield_now().await;
            panic!("broken")
        });
        assert_eq!(run(Box::pin(broken)), Err::<i32, _>(INTERNAL.into()));
        let thread = answered(async {
            tauri::async_runtime::spawn_blocking(|| panic!("broken"))
                .await
                .map_err(message)
        });
        assert_eq!(run(Box::pin(thread)), Err::<i32, _>(INTERNAL.into()));
        let refused = answered(async { Err::<i32, _>("Choose a chapter.".into()) });
        assert_eq!(run(Box::pin(refused)), Err("Choose a chapter.".into()));
    }
}
