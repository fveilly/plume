//! Lets one Plume start at a time. When two start at the same instant, WebView2 can refuse the
//! window of one of them, which then stays in memory without a window.
use std::{
    fs::{File, TryLockError},
    path::Path,
    thread::sleep,
    time::{Duration, Instant},
};

/// Longer than a start takes. A Plume that is stuck must not keep the others from starting.
const PATIENCE: Duration = Duration::from_secs(5);

/// Waits for a Plume that is starting. The next one waits until the returned file is dropped.
pub(crate) fn turn() -> Option<File> {
    wait(
        &std::env::temp_dir().join("io.github.fveilly.plume.starting"),
        PATIENCE,
    )
}

fn wait(path: &Path, patience: Duration) -> Option<File> {
    let file = File::create(path).ok()?;
    let asked = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(TryLockError::WouldBlock) if asked.elapsed() < patience => {
                sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_waits_for_the_first_but_not_forever() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("starting");
        let first = wait(&path, Duration::ZERO).unwrap();
        assert!(wait(&path, Duration::from_millis(60)).is_none());
        let next = std::thread::spawn({
            let path = path.clone();
            move || wait(&path, Duration::from_secs(20)).is_some()
        });
        sleep(Duration::from_millis(80));
        assert!(!next.is_finished());
        drop(first);
        assert!(next.join().unwrap());
    }
}
