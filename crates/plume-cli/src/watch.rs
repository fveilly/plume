use narrative_project::{ManuscriptWatcher, Project};
use std::{thread, time::Duration};

pub(super) fn run(project: &Project, interval: Duration) -> ! {
    let mut watcher = ManuscriptWatcher::new(project);
    let mut refresh_pending = true;
    let mut last_scan_error = None;
    let mut last_search_error = None;
    println!("Watching manuscript chapters and new Markdown files. Press Ctrl+C to stop.");
    loop {
        match watcher.poll() {
            Ok(update) => {
                last_scan_error = None;
                for problem in update.problems {
                    eprintln!("watch: {}: {}", problem.file_name, problem.message);
                }
                if update.recorded != 0 {
                    println!("Recorded revisions for {} chapter(s)", update.recorded);
                }
                if update.discovered != 0 {
                    println!("Registered {} new chapter(s)", update.discovered);
                }
                refresh_pending |= update.refresh_search;
            }
            Err(error) => report_once(&mut last_scan_error, error.to_string()),
        }

        if refresh_pending {
            match narrative_index::refresh(project) {
                Ok(refreshed) => {
                    refresh_pending = false;
                    last_search_error = None;
                    if refreshed != 0 {
                        println!("Refreshed search for {refreshed} chapter(s)");
                    }
                }
                Err(error) => report_once(&mut last_search_error, error.to_string()),
            }
        }
        thread::sleep(interval);
    }
}

fn report_once(previous: &mut Option<String>, message: String) {
    if previous.as_ref() != Some(&message) {
        eprintln!("watch: {message}");
        *previous = Some(message);
    }
}
