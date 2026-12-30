use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
};

const MAX_STATUS: usize = 2 * 1024 * 1024;
const MAX_TEXT: usize = 2 * 1024 * 1024;

#[derive(Serialize)]
pub struct Status {
    branch: String,
    detached: bool,
    files: Vec<ChangedChapter>,
    #[serde(skip)]
    head: String,
}

#[derive(Serialize)]
struct ChangedChapter {
    file_name: String,
    state: &'static str,
    #[serde(skip)]
    committed: Option<String>,
    #[serde(skip)]
    staged: Option<String>,
}

#[derive(Serialize)]
pub struct ChapterDiff {
    committed: Option<String>,
    staged: Option<String>,
    disk: Option<String>,
    conflicted: bool,
}

/// Git must be rooted at the project folder directly above its manuscript directory.
pub fn is_project_worktree(manuscript: &Path) -> io::Result<bool> {
    let Some(project) = manuscript.parent() else {
        return Ok(false);
    };
    match fs::symlink_metadata(project.join(".git")) {
        Ok(metadata) if metadata.is_file() || metadata.is_dir() => {}
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => return Ok(false),
    }
    let git = Git(manuscript.to_owned(), None);
    match git.read(&[], &["rev-parse", "--show-cdup"], MAX_STATUS) {
        Ok((exit, relative_root)) => Ok(exit.success() && relative_root.trim_ascii_end() == b"../"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn status(directory: &Path) -> io::Result<Option<Status>> {
    let git = Git(directory.to_owned(), None);
    let prefix = match git.read(&[], &["rev-parse", "--show-prefix"], MAX_STATUS) {
        Ok((exit, prefix)) if exit.success() => prefix,
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => return Ok(None),
    };
    let prefix = prefix.strip_suffix(b"\n").unwrap_or(&prefix);
    let overrides = git.disable_filters()?;
    let mut args = vec![
        "status",
        "--porcelain=v2",
        "-z",
        "--branch",
        "--no-ahead-behind",
        "--no-renames",
        "--ignore-submodules=all",
        "--untracked-files=all",
        "--",
        ":(glob)*.[mM][dD]",
    ];
    if is_saga(directory) {
        args.push(":(glob)*/*.[mM][dD]");
    }
    let status = git.output(&overrides, &args, MAX_STATUS)?;
    Ok(Some(parse_status(&status, prefix)))
}

/// A saga keeps each book in a folder of the manuscript, and its history apart.
fn is_saga(manuscript: &Path) -> bool {
    manuscript
        .parent()
        .is_some_and(|root| root.join(".narrative").join("books").is_dir())
}

fn parse_status(bytes: &[u8], prefix: &[u8]) -> Status {
    let mut branch = String::new();
    let mut head = String::new();
    let mut files = Vec::new();
    for record in bytes.split(|byte| *byte == 0) {
        if let Some(value) = record.strip_prefix(b"# branch.head ") {
            branch = String::from_utf8_lossy(value).into_owned();
        } else if let Some(value) = record.strip_prefix(b"# branch.oid ") {
            head = String::from_utf8_lossy(value).into_owned();
        } else if let Some(file) = parse_chapter(record, prefix) {
            files.push(file);
        }
    }
    files.sort_unstable_by(|a, b| {
        a.file_name
            .cmp(&b.file_name)
            .then_with(|| (a.state == "untracked").cmp(&(b.state == "untracked")))
    });
    // A staged deletion and a new working copy can appear as two records for one path.
    files.dedup_by(|a, b| a.file_name == b.file_name);
    let detached = branch == "(detached)";
    if detached {
        branch = head.chars().take(12).collect();
    }
    Status {
        branch,
        detached,
        files,
        head,
    }
}

fn parse_chapter(record: &[u8], prefix: &[u8]) -> Option<ChangedChapter> {
    let (path, state, committed, staged) = match record.first()? {
        b'?' => (record.strip_prefix(b"? ")?, "untracked", None, None),
        b'u' => (
            record.splitn(11, |byte| *byte == b' ').nth(10)?,
            "conflicted",
            None,
            None,
        ),
        b'1' => {
            let fields: Vec<_> = record.splitn(9, |byte| *byte == b' ').collect();
            let xy = *fields.get(1)?;
            let state = match (xy.first(), xy.last()) {
                (_, Some(b'D')) | (Some(b'D'), Some(b'.')) => "deleted",
                (Some(b'A'), _) => "added",
                _ => "modified",
            };
            (
                *fields.get(8)?,
                state,
                object_id(fields[6]),
                object_id(fields[7]),
            )
        }
        _ => return None,
    };
    let name = std::str::from_utf8(path.strip_prefix(prefix)?).ok()?;
    valid_name(name).then(|| ChangedChapter {
        file_name: name.to_owned(),
        state,
        committed,
        staged,
    })
}

fn object_id(bytes: &[u8]) -> Option<String> {
    (matches!(bytes.len(), 40 | 64)
        && bytes.iter().all(u8::is_ascii_hexdigit)
        && bytes.iter().any(|byte| *byte != b'0'))
    .then(|| String::from_utf8_lossy(bytes).into_owned())
}

/// A chapter's file, after the folder of its book in a saga.
fn valid_name(name: &str) -> bool {
    let plain = |part: &str| {
        !part
            .chars()
            .any(|c| c.is_control() || "<>:\"/\\|?*".contains(c))
    };
    let (folder, file) = name.split_once('/').unwrap_or(("book", name));
    file.len() > 3
        && file.to_ascii_lowercase().ends_with(".md")
        && plain(file)
        && plain(folder)
        && !matches!(folder, "" | "." | "..")
}

pub fn chapter_diff(directory: &Path, file_name: &str) -> io::Result<Option<ChapterDiff>> {
    if !valid_name(file_name) {
        return Ok(None);
    }
    let Some(status) = status(directory)? else {
        return Ok(None);
    };
    let Some(file) = status.files.iter().find(|file| file.file_name == file_name) else {
        return Ok(None);
    };
    read_chapter_diff(directory, &status, file).map(Some)
}

fn read_chapter_diff(
    directory: &Path,
    status: &Status,
    file: &ChangedChapter,
) -> io::Result<ChapterDiff> {
    let file_name = &file.file_name;
    let git = Git(directory.to_owned(), None);
    let conflicted = file.state == "conflicted";
    let committed = if conflicted {
        let revision = format!("{}:./{}", status.head, file_name);
        let (exit, bytes) = git.read(&[], &["rev-parse", "--verify", "--quiet", &revision], 128)?;
        let object = exit
            .success()
            .then(|| object_id(bytes.trim_ascii_end()))
            .flatten();
        git.blob(object.as_deref())?
    } else {
        git.blob(file.committed.as_deref())?
    };
    let staged = if file.staged == file.committed && !conflicted {
        committed.clone()
    } else {
        git.blob(file.staged.as_deref())?
    };
    let disk = read_working_chapter(&directory.join(file_name), MAX_TEXT)?
        .map(text)
        .transpose()?;
    Ok(ChapterDiff {
        committed,
        staged,
        disk,
        conflicted,
    })
}

fn text(bytes: Vec<u8>) -> io::Result<String> {
    if bytes.contains(&0)
        || bytes
            .iter()
            .filter(|byte| **byte == b'\n')
            .take(12_000)
            .count()
            == 12_000
    {
        return Err(io::Error::other(
            "The chapter cannot be displayed as a text diff.",
        ));
    }
    String::from_utf8(bytes).map_err(io::Error::other)
}

fn read_bounded(reader: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other(
            "Git comparison exceeds the display limit.",
        ));
    }
    Ok(bytes)
}

fn read_working_chapter(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => read_bounded(File::open(path)?, limit).map(Some),
        Ok(_) => Err(io::Error::other("The chapter is not a regular file.")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CommitFile {
    file_name: String,
    fingerprint: ContentHash,
}

#[derive(Serialize)]
pub struct CommitPreview {
    before: Option<String>,
    after: Option<String>,
}

pub fn commit_preview(
    directory: &Path,
    file: &CommitFile,
    commit: Option<&str>,
) -> io::Result<CommitPreview> {
    if !valid_name(&file.file_name) {
        return Err(io::Error::other("Invalid chapter name."));
    }
    let git = Git(directory.to_owned(), None);
    if let Some(revision) = commit {
        if !(4..=64).contains(&revision.len())
            || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return Err(io::Error::other("Invalid commit identifier."));
        }
        let revision = git
            .resolve_object(&format!("{revision}^{{commit}}"))?
            .ok_or_else(|| io::Error::other("The commit is no longer available."))?;
        let before = match git.resolve_object(&format!("{revision}^1"))? {
            Some(parent) => git.resolve_object(&format!("{parent}:./{}", file.file_name))?,
            None => None,
        };
        let after = git.resolve_object(&format!("{revision}:./{}", file.file_name))?;
        return Ok(CommitPreview {
            before: git.blob(before.as_deref())?,
            after: git.blob(after.as_deref())?,
        });
    }

    let stale = || io::Error::other("The selected changes are stale. Run /commit again.");
    let report = status(directory)?.ok_or_else(stale)?;
    let changed = report
        .files
        .iter()
        .find(|changed| changed.file_name == file.file_name && changed.state != "conflicted")
        .ok_or_else(stale)?;
    let bytes = read_working_chapter(&directory.join(&file.file_name), MAX_TEXT)?;
    if chapter_fingerprint(&report, changed, bytes.as_deref().map(ContentHash::of))?
        != file.fingerprint
    {
        return Err(stale());
    }
    Ok(CommitPreview {
        before: git.blob(changed.committed.as_deref())?,
        after: bytes.map(text).transpose()?,
    })
}

pub fn commit_files(directory: &Path) -> io::Result<Vec<CommitFile>> {
    let report = status(directory)?.ok_or_else(|| io::Error::other("No Git worktree."))?;
    files_for_commit(directory, &report)
}

fn files_for_commit(directory: &Path, report: &Status) -> io::Result<Vec<CommitFile>> {
    if report.files.iter().any(|file| file.state == "conflicted") {
        return Err(io::Error::other(
            "Resolve the chapter merge conflicts before committing.",
        ));
    }
    report
        .files
        .iter()
        .map(|file| {
            Ok(CommitFile {
                file_name: file.file_name.clone(),
                fingerprint: fingerprint(directory, report, file)?,
            })
        })
        .collect()
}

#[derive(Serialize)]
pub struct CommitOverviewFile {
    #[serde(flatten)]
    file: CommitFile,
    added: Option<u64>,
    removed: Option<u64>,
}

pub fn commit_overview(directory: &Path) -> io::Result<Vec<CommitOverviewFile>> {
    let report = status(directory)?.ok_or_else(|| io::Error::other("No Git worktree."))?;
    let files = files_for_commit(directory, &report)?;
    let temp = tempfile::tempdir()?;
    let git = Git(temp.path().to_owned(), None);
    Ok(files
        .into_iter()
        .zip(&report.files)
        .map(|(file, changed)| {
            let stats = read_chapter_diff(directory, &report, changed)
                .ok()
                .and_then(|diff| {
                    let bytes = diff_pair(&git, &diff, "--numstat", 1024).ok()?;
                    if bytes.is_empty() {
                        return Some((0, 0));
                    }
                    let mut columns = std::str::from_utf8(&bytes).ok()?.split('\t');
                    Some((columns.next()?.parse().ok()?, columns.next()?.parse().ok()?))
                });
            CommitOverviewFile {
                file,
                added: stats.map(|(added, _)| added),
                removed: stats.map(|(_, removed)| removed),
            }
        })
        .collect())
}

fn diff_pair(git: &Git, diff: &ChapterDiff, format: &str, limit: usize) -> io::Result<Vec<u8>> {
    fs::write(
        git.0.join("before.md"),
        diff.committed.as_deref().unwrap_or_default(),
    )?;
    fs::write(
        git.0.join("after.md"),
        diff.disk.as_deref().unwrap_or_default(),
    )?;
    let (exit, bytes) = git.read(
        &[],
        &[
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--ignore-cr-at-eol",
            format,
            "--",
            "before.md",
            "after.md",
        ],
        limit,
    )?;
    if !exit.success() && exit.code() != Some(1) {
        return Err(io::Error::other("Git could not prepare the diff."));
    }
    Ok(bytes)
}

pub fn commit_patch(directory: &Path, files: &[CommitFile]) -> io::Result<String> {
    const LIMIT: usize = 24 * 1024;
    let report = status(directory)?.ok_or_else(|| io::Error::other("No Git worktree."))?;
    if files.is_empty() || files.len() > 2000 {
        return Err(io::Error::other(
            "The chapter changes are stale. Reopen the commit form.",
        ));
    }
    let temp = tempfile::tempdir()?;
    let git = Git(temp.path().to_owned(), None);
    let mut patch = String::new();
    let mut seen = std::collections::BTreeSet::new();
    for selected in files {
        let changed = report
            .files
            .iter()
            .find(|file| file.file_name == selected.file_name && file.state != "conflicted")
            .ok_or_else(|| {
                io::Error::other("The selected changes are stale. Reopen the commit form.")
            })?;
        if !seen.insert(&selected.file_name)
            || fingerprint(directory, &report, changed)? != selected.fingerprint
        {
            return Err(io::Error::other(
                "The selected changes are stale. Reopen the commit form.",
            ));
        }
        let diff = read_chapter_diff(directory, &report, changed)?;
        let remaining = LIMIT.saturating_sub(patch.len());
        let bytes = diff_pair(&git, &diff, "--unified=0", remaining)?;
        let diff_text = std::str::from_utf8(&bytes).map_err(io::Error::other)?;
        let mut lines = diff_text
            .lines()
            .skip_while(|line| !line.starts_with("@@"))
            .filter(|line| line.starts_with(['+', '-']));
        let kind = match (diff.committed.is_some(), diff.disk.is_some()) {
            (false, true) => "added",
            (true, false) => "deleted",
            _ => "modified",
        };
        if let Some(first) = lines.next() {
            use std::fmt::Write as _;
            writeln!(patch, "\n{} ({kind})\n{first}", selected.file_name)
                .map_err(io::Error::other)?;
            for line in lines {
                patch.push_str(line);
                patch.push('\n');
            }
        } else if kind != "modified" {
            use std::fmt::Write as _;
            writeln!(patch, "\n{} ({kind})", selected.file_name).map_err(io::Error::other)?;
        }
        if patch.len() > LIMIT {
            return Err(io::Error::other(
                "The diff is too large for a commit message request. Select fewer chapters.",
            ));
        }
    }
    if patch.is_empty() {
        return Err(io::Error::other("The selection has no text changes."));
    }
    Ok(patch)
}

fn fingerprint(
    directory: &Path,
    report: &Status,
    file: &ChangedChapter,
) -> io::Result<ContentHash> {
    let bytes = read_working_chapter(&directory.join(&file.file_name), 16 * 1024 * 1024)?;
    chapter_fingerprint(report, file, bytes.as_deref().map(ContentHash::of))
}

fn chapter_fingerprint(
    report: &Status,
    file: &ChangedChapter,
    working: Option<ContentHash>,
) -> io::Result<ContentHash> {
    let bytes = serde_json::to_vec(&(
        &report.head,
        &report.branch,
        &file.file_name,
        &file.committed,
        &file.staged,
        working,
    ))
    .map_err(io::Error::other)?;
    Ok(ContentHash::of(&bytes))
}

struct IndexLock(PathBuf);

impl Drop for IndexLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub fn commit(
    directory: &Path,
    files: &[CommitFile],
    message: &str,
    all_chapters: bool,
) -> io::Result<String> {
    let message = message.trim();
    if files.is_empty()
        || files.len() > 2000
        || message.is_empty()
        || message.len() > 4096
        || message.contains('\0')
    {
        return Err(io::Error::other(
            "Choose chapters and enter a commit message of up to 4096 bytes.",
        ));
    }
    let git = Git(directory.to_owned(), None);
    let index = git.output(
        &[],
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        MAX_STATUS,
    )?;
    let index = PathBuf::from(
        std::str::from_utf8(index.strip_suffix(b"\n").unwrap_or(&index))
            .map_err(io::Error::other)?,
    );
    let parent = index
        .parent()
        .filter(|_| index.is_absolute())
        .ok_or_else(|| io::Error::other("Invalid Git index path."))?;
    let mut lock_path = index.as_os_str().to_owned();
    lock_path.push(".lock");
    let lock_path = PathBuf::from(lock_path);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock_path)?;
    let _lock = IndexLock(lock_path);
    let report = status(directory)?.ok_or_else(|| io::Error::other("No Git worktree."))?;
    if all_chapters && files.len() != report.files.len() {
        return Err(io::Error::other(
            "The chapter changes are stale. Reopen the commit form.",
        ));
    }
    let mut untracked = Vec::new();
    let mut paths = Vec::new();
    for selected in files {
        let changed = report
            .files
            .iter()
            .find(|file| file.file_name == selected.file_name && file.state != "conflicted")
            .ok_or_else(|| {
                io::Error::other("The selected changes are stale. Reopen the commit form.")
            })?;
        if paths.contains(&changed.file_name.as_str())
            || fingerprint(directory, &report, changed)? != selected.fingerprint
        {
            return Err(io::Error::other(
                "The selected changes are stale. Reopen the commit form.",
            ));
        }
        paths.push(changed.file_name.as_str());
        if changed.staged.is_none() && directory.join(&changed.file_name).is_file() {
            untracked.push(changed.file_name.as_str());
        }
    }
    for ident in ["GIT_AUTHOR_IDENT", "GIT_COMMITTER_IDENT"] {
        let (exit, _) = git.read(&[], &["var", ident], MAX_STATUS)?;
        if !exit.success() {
            return Err(io::Error::other(
                "Configure your Git user.name and user.email before committing.",
            ));
        }
    }
    // Work on a private copy. A failed commit leaves the real index and its staging intact.
    let temp = tempfile::tempdir_in(parent)?;
    let temporary_index = temp.path().join("index");
    match fs::copy(&index, &temporary_index) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = git.disable_filters()?;
    options.extend([
        "--literal-pathspecs".into(),
        "-c".into(),
        format!("core.hooksPath={}", temp.path().display()),
        "-c".into(),
        "gc.auto=0".into(),
        "-c".into(),
        "maintenance.auto=false".into(),
    ]);
    let isolated = Git(directory.to_owned(), Some(temporary_index.clone()));
    if !untracked.is_empty() {
        let mut args = vec!["add", "--intent-to-add", "--"];
        args.extend(untracked);
        isolated.output(&options, &args, MAX_STATUS)?;
    }
    let mut args = vec![
        "commit",
        "--only",
        "--no-gpg-sign",
        "--no-verify",
        "--no-status",
        "--cleanup=verbatim",
        "-m",
        message,
        "--",
    ];
    args.extend(paths);
    isolated.output(&options, &args, MAX_STATUS).map_err(|error| {
        io::Error::other(format!("Git could not commit these on-disk changes. Check for an ongoing merge or select a chapter with text changes. {error}"))
    })?;
    if let Err(error) = fs::rename(&temporary_index, &index) {
        return Err(io::Error::other(format!(
            "The commit was created, but Git’s index could not be updated: {error}"
        )));
    }
    let head = git.output(&[], &["rev-parse", "--short", "HEAD"], 128)?;
    Ok(String::from_utf8_lossy(&head).trim_end().to_owned())
}

struct Git(PathBuf, Option<PathBuf>);

impl Git {
    fn read(
        &self,
        options: &[String],
        args: &[&str],
        limit: usize,
    ) -> io::Result<(ExitStatus, Vec<u8>)> {
        let mut command = Command::new("git");
        command.current_dir(&self.0);
        for (name, _) in std::env::vars_os() {
            if name
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                command.env_remove(name);
            }
        }
        if let Some(index) = &self.1 {
            command.env("GIT_INDEX_FILE", index);
        }
        command
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "--no-optional-locks",
                "--no-replace-objects",
                "-c",
                "core.fsmonitor=false",
            ])
            .args(options)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command.spawn()?;
        let result = read_bounded(child.stdout.take().expect("piped stdout"), limit);
        if result.is_err() {
            let _ = child.kill();
        }
        let exit = child.wait()?;
        Ok((exit, result?))
    }

    fn output(&self, options: &[String], args: &[&str], limit: usize) -> io::Result<Vec<u8>> {
        let (exit, bytes) = self.read(options, args, limit)?;
        if !exit.success() {
            return Err(io::Error::other(
                "Git could not read the manuscript changes.",
            ));
        }
        Ok(bytes)
    }

    fn disable_filters(&self) -> io::Result<Vec<String>> {
        // Status may otherwise run repository-configured clean filters when refreshing a file.
        let (exit, keys) = self.read(
            &[],
            &[
                "config",
                "--null",
                "--name-only",
                "--get-regexp",
                r"^filter\..*\.(clean|process|required)$",
            ],
            MAX_STATUS,
        )?;
        if !exit.success() && exit.code() != Some(1) {
            return Err(io::Error::other(
                "Git could not read its filter configuration.",
            ));
        }
        let options = keys
            .split(|byte| *byte == 0)
            .filter_map(|bytes| std::str::from_utf8(bytes).ok())
            .filter_map(|key| {
                let value = match key.rsplit_once('.')?.1 {
                    "clean" | "process" => "",
                    "required" => "false",
                    _ => return None,
                };
                Some(["-c".to_owned(), format!("{key}={value}")])
            })
            .flatten()
            .collect();
        Ok(options)
    }

    fn resolve_object(&self, revision: &str) -> io::Result<Option<String>> {
        let (exit, bytes) = self.read(&[], &["rev-parse", "--verify", "--quiet", revision], 128)?;
        Ok(exit
            .success()
            .then(|| object_id(bytes.trim_ascii_end()))
            .flatten())
    }

    fn blob(&self, object: Option<&str>) -> io::Result<Option<String>> {
        object
            .map(|object| text(self.output(&[], &["cat-file", "blob", object], MAX_TEXT)?))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(directory: &Path, args: &[&str]) {
        let output = Command::new("git")
            .current_dir(directory)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let manuscript = temp.path().join("writing").join("manuscript");
        fs::create_dir_all(&manuscript).unwrap();
        git(temp.path(), &["init", "-b", "fiction"]);
        git(temp.path(), &["config", "core.autocrlf", "false"]);
        (temp, manuscript)
    }

    fn commit(root: &Path) {
        git(root, &["add", "--all"]);
        git(
            root,
            &[
                "-c",
                "user.name=Plume Test",
                "-c",
                "user.email=plume@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "First draft",
            ],
        );
    }

    #[test]
    fn project_requires_its_own_worktree_even_inside_another_repository() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        fs::write(root.join("README.md"), "# Parent repository\n").unwrap();
        commit(root);
        assert!(status(&manuscript).unwrap().is_some());
        assert!(!is_project_worktree(&manuscript).unwrap());

        let project = manuscript.parent().unwrap();
        fs::create_dir(project.join(".git")).unwrap();
        assert!(!is_project_worktree(&manuscript).unwrap());
        git(project, &["init", "-b", "manuscript"]);
        assert!(is_project_worktree(&manuscript).unwrap());

        let worktree = root.join("linked-project");
        git(
            root,
            &["worktree", "add", "--detach", "linked-project", "HEAD"],
        );
        let manuscript = worktree.join("manuscript");
        fs::create_dir(&manuscript).unwrap();
        assert!(worktree.join(".git").is_file());
        assert!(is_project_worktree(&manuscript).unwrap());
    }

    #[test]
    fn previews_the_approved_disk_bytes_and_keeps_showing_them_after_commit() {
        let (temp, manuscript) = fixture();
        let manuscript = fs::canonicalize(manuscript).unwrap();
        git(temp.path(), &["config", "user.name", "Plume Test"]);
        git(
            temp.path(),
            &["config", "user.email", "plume@example.invalid"],
        );
        let path = manuscript.join("Écluse.md");
        fs::write(&path, "Avant.\n").unwrap();
        commit(temp.path());
        fs::write(&path, "Index.\n").unwrap();
        git(&manuscript, &["add", "--", "Écluse.md"]);
        fs::write(&path, "Après.\n").unwrap();
        let files = super::commit_files(&manuscript).unwrap();
        let preview = super::commit_preview(&manuscript, &files[0], None).unwrap();
        assert_eq!(preview.before.as_deref(), Some("Avant.\n"));
        assert_eq!(preview.after.as_deref(), Some("Après.\n"));

        fs::write(&path, "Trop tard.\n").unwrap();
        assert!(super::commit_preview(&manuscript, &files[0], None).is_err());
        fs::write(&path, "Après.\n").unwrap();
        let revision = super::commit(&manuscript, &files, "Update chapter", true).unwrap();
        fs::write(&path, "Brouillon suivant.\n").unwrap();
        let preview = super::commit_preview(&manuscript, &files[0], Some(&revision)).unwrap();
        assert_eq!(preview.before.as_deref(), Some("Avant.\n"));
        assert_eq!(preview.after.as_deref(), Some("Après.\n"));
        assert!(super::commit_preview(&manuscript, &files[0], Some("HEAD")).is_err());
    }

    #[test]
    fn scope_and_diff_cover_untracked_deleted_staged_and_working_chapters() {
        let (temp, manuscript) = fixture();
        let manuscript = fs::canonicalize(manuscript).unwrap();
        let root = temp.path();
        let chapter = manuscript.join("Écluse.md");
        let deleted = manuscript.join("Signal.md");
        let outside = root.join("Outside.md");
        let notes = manuscript.join("Notes.txt");
        fs::write(&chapter, "Premier texte\r\n").unwrap();
        fs::write(&deleted, "Ancien signal.\n").unwrap();
        fs::write(&outside, "Outside manuscript.\n").unwrap();
        fs::write(&notes, "Notes.\n").unwrap();
        commit(root);
        assert!(status(&manuscript).unwrap().unwrap().files.is_empty());
        fs::write(&chapter, "Texte indexé\r\n").unwrap();
        git(&manuscript, &["add", "--", "Écluse.md"]);
        fs::write(&chapter, "Texte sur le disque\r\n").unwrap();
        fs::remove_file(deleted).unwrap();
        fs::write(manuscript.join("Suivant.md"), "Scène suivante.\n").unwrap();
        fs::write(outside, "Changed outside manuscript.\n").unwrap();
        fs::write(notes, "Changed notes.\n").unwrap();
        fs::create_dir(manuscript.join("archive")).unwrap();
        fs::write(
            manuscript.join("archive/Ébauche.md"),
            "Draft from elsewhere.",
        )
        .unwrap();
        let index = root.join(".git/index");
        let before = fs::read(&index).unwrap();

        let report = status(&manuscript).unwrap().unwrap();
        assert_eq!(report.branch, "fiction");
        let files: Vec<_> = report
            .files
            .iter()
            .map(|file| (file.file_name.as_str(), file.state))
            .collect();
        assert_eq!(
            files,
            [
                ("Signal.md", "deleted"),
                ("Suivant.md", "untracked"),
                ("Écluse.md", "modified")
            ]
        );
        let diff = chapter_diff(&manuscript, "Écluse.md").unwrap().unwrap();
        assert_eq!(diff.committed.as_deref(), Some("Premier texte\r\n"));
        assert_eq!(diff.staged.as_deref(), Some("Texte indexé\r\n"));
        assert_eq!(diff.disk.as_deref(), Some("Texte sur le disque\r\n"));
        let removed = chapter_diff(&manuscript, "Signal.md").unwrap().unwrap();
        assert_eq!(removed.staged, removed.committed);
        assert!(removed.disk.is_none());
        let untracked = chapter_diff(&manuscript, "Suivant.md").unwrap().unwrap();
        assert!(untracked.committed.is_none() && untracked.staged.is_none());
        assert_eq!(untracked.disk.as_deref(), Some("Scène suivante.\n"));
        assert!(
            chapter_diff(&manuscript, "../../Outside.md")
                .unwrap()
                .is_none()
        );
        assert_eq!(fs::read(index).unwrap(), before);
    }

    #[test]
    fn detects_unborn_branch_and_detached_linked_worktree() {
        let (temp, manuscript) = fixture();
        let report = status(&manuscript).unwrap().unwrap();
        assert_eq!(report.branch, "fiction");
        assert!(!report.detached);
        fs::write(manuscript.join("Scene.md"), "A scene.").unwrap();
        commit(temp.path());
        let worktree = temp.path().join("worktree");
        git(
            temp.path(),
            &[
                "worktree",
                "add",
                "--detach",
                worktree.to_str().unwrap(),
                "HEAD",
            ],
        );
        let report = status(&worktree.join("writing/manuscript"))
            .unwrap()
            .unwrap();
        assert!(report.detached);
        assert_eq!(report.branch.len(), 12);
        assert!(report.files.is_empty());
    }

    #[test]
    fn status_does_not_run_repository_clean_filters() {
        let (temp, manuscript) = fixture();
        fs::write(manuscript.join("Scene.md"), "A scene.\n").unwrap();
        commit(temp.path());
        fs::write(
            manuscript.join(".gitattributes"),
            "*.md filter=plume-test\n",
        )
        .unwrap();
        git(temp.path(), &["config", "filter.plume-test.clean", "false"]);
        git(
            temp.path(),
            &["config", "filter.plume-test.required", "true"],
        );
        fs::write(manuscript.join("Scene.md"), "A changed scene.\n").unwrap();
        assert_eq!(status(&manuscript).unwrap().unwrap().files.len(), 1);
    }

    #[test]
    fn commits_all_changed_chapters_and_preserves_staging_outside_the_manuscript() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        git(root, &["config", "user.name", "Plume Test"]);
        git(root, &["config", "user.email", "plume@example.invalid"]);
        fs::write(manuscript.join("Scene.md"), "Before\n").unwrap();
        fs::write(root.join("Other.md"), "Other before\n").unwrap();
        commit(root);
        fs::write(root.join("Other.md"), "Other staged\n").unwrap();
        git(root, &["add", "--", "Other.md"]);
        fs::write(manuscript.join("Scene.md"), "To commit\n").unwrap();
        fs::write(manuscript.join("New [scene].md"), "New\n").unwrap();
        let select = || commit_files(&manuscript).unwrap();
        let stale = select();
        fs::write(manuscript.join("Scene.md"), "Latest\n").unwrap();
        assert!(super::commit(&manuscript, &stale, "Stale", true).is_err());
        assert!(super::commit(&manuscript, &select()[..1], "Incomplete", true).is_err());
        super::commit(&manuscript, &select(), "Update chapters", true).unwrap();
        let git = Git(manuscript.clone(), None);
        assert_eq!(
            git.output(&[], &["show", "HEAD:./Scene.md"], 128).unwrap(),
            b"Latest\n"
        );
        assert_eq!(
            git.output(&[], &["show", "HEAD:./New [scene].md"], 128)
                .unwrap(),
            b"New\n"
        );
        assert_eq!(
            git.output(&[], &["show", "HEAD:Other.md"], 128).unwrap(),
            b"Other before\n"
        );
        assert_eq!(
            git.output(&[], &["show", ":Other.md"], 128).unwrap(),
            b"Other staged\n"
        );
        assert!(status(&manuscript).unwrap().unwrap().files.is_empty());
    }

    #[test]
    fn a_saga_shows_and_commits_the_chapters_in_its_book_folders() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        git(root, &["config", "user.name", "Plume Test"]);
        git(root, &["config", "user.email", "plume@example.invalid"]);
        let book = manuscript.join("Tome 1");
        fs::create_dir_all(book.join("deeper")).unwrap();
        fs::write(book.join("01.md"), "Avant\n").unwrap();
        commit(root);
        fs::write(book.join("01.md"), "Après\n").unwrap();
        fs::write(book.join("deeper/note.md"), "Note\n").unwrap();
        // Folders of a single book are not chapters.
        assert!(status(&manuscript).unwrap().unwrap().files.is_empty());

        fs::create_dir_all(manuscript.parent().unwrap().join(".narrative/books")).unwrap();
        let files = commit_files(&manuscript).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name, "Tome 1/01.md");
        let diff = chapter_diff(&manuscript, "Tome 1/01.md").unwrap().unwrap();
        assert_eq!(diff.committed.as_deref(), Some("Avant\n"));
        assert_eq!(diff.disk.as_deref(), Some("Après\n"));
        super::commit(&manuscript, &files, "Reprendre le tome 1", true).unwrap();
        assert!(status(&manuscript).unwrap().unwrap().files.is_empty());
        for outside in ["../01.md", "/01.md", "Tome 1/../01.md", "a/b/01.md"] {
            assert!(chapter_diff(&manuscript, outside).unwrap().is_none());
        }
    }

    #[test]
    fn can_commit_a_chapter_on_a_branch_without_commits() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        git(root, &["config", "user.name", "Plume Test"]);
        git(root, &["config", "user.email", "plume@example.invalid"]);
        fs::write(manuscript.join("First.md"), "A beginning.\n").unwrap();
        fs::write(root.join("Outside.md"), "Unrelated.\n").unwrap();
        let files = commit_files(&manuscript).unwrap();
        let revision = super::commit(&manuscript, &files, "First scene", true).unwrap();
        let preview = super::commit_preview(&manuscript, &files[0], Some(&revision)).unwrap();
        assert_eq!(preview.before, None);
        assert_eq!(preview.after.as_deref(), Some("A beginning.\n"));
        let git = Git(manuscript.clone(), None);
        assert_eq!(
            git.output(&[], &["show", "HEAD:./First.md"], 128).unwrap(),
            b"A beginning.\n"
        );
        assert!(status(&manuscript).unwrap().unwrap().files.is_empty());
        assert!(git.output(&[], &["show", "HEAD:Outside.md"], 128).is_err());
    }

    #[test]
    fn manual_commit_can_leave_another_changed_chapter_staged() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        git(root, &["config", "user.name", "Plume Test"]);
        git(root, &["config", "user.email", "plume@example.invalid"]);
        fs::write(manuscript.join("First.md"), "First.\n").unwrap();
        fs::write(manuscript.join("Second.md"), "Second.\n").unwrap();
        commit(root);
        fs::write(manuscript.join("First.md"), "First edit.\n").unwrap();
        fs::write(manuscript.join("Second.md"), "Second edit.\n").unwrap();
        git(&manuscript, &["add", "--", "Second.md"]);
        let files = commit_files(&manuscript).unwrap();
        assert_eq!(files[0].file_name, "First.md");
        super::commit(&manuscript, &files[..1], "Update first chapter", false).unwrap();
        let git = Git(manuscript, None);
        assert_eq!(
            git.output(&[], &["show", "HEAD:./First.md"], 128).unwrap(),
            b"First edit.\n"
        );
        assert_eq!(
            git.output(&[], &["show", "HEAD:./Second.md"], 128).unwrap(),
            b"Second.\n"
        );
        assert_eq!(
            git.output(&[], &["show", ":./Second.md"], 128).unwrap(),
            b"Second edit.\n"
        );
    }

    #[test]
    fn message_patch_contains_only_selected_changes_without_unchanged_context() {
        let (temp, manuscript) = fixture();
        let chapter = manuscript.join("Scene.md");
        fs::write(&chapter, "Keep private context.\nOld line.\n").unwrap();
        commit(temp.path());
        fs::write(&chapter, "Keep private context.\r\nNew line.\r\n").unwrap();
        fs::write(temp.path().join("Other.md"), "Unselected text.\n").unwrap();
        let files = commit_files(&manuscript).unwrap();
        let patch = commit_patch(&manuscript, &files).unwrap();
        let overview = commit_overview(&manuscript).unwrap();
        assert_eq!(overview.len(), 1);
        assert_eq!((overview[0].added, overview[0].removed), (Some(1), Some(1)));
        assert!(patch.contains("-Old line.\n+New line."));
        assert!(!patch.contains("private context") && !patch.contains("Unselected text"));
        assert_eq!(patch, commit_patch(&manuscript, &files).unwrap());
    }

    #[test]
    fn staged_deletion_and_recreated_file_are_one_chapter_with_two_changes() {
        let (temp, manuscript) = fixture();
        let path = manuscript.join("Scene.md");
        fs::write(&path, "First scene.\n").unwrap();
        commit(temp.path());
        git(&manuscript, &["rm", "--cached", "--", "Scene.md"]);
        fs::write(path, "New scene.\n").unwrap();
        let report = status(&manuscript).unwrap().unwrap();
        assert_eq!(report.files.len(), 1);
        let diff = chapter_diff(&manuscript, "Scene.md").unwrap().unwrap();
        assert_eq!(diff.committed.as_deref(), Some("First scene.\n"));
        assert!(diff.staged.is_none());
        assert_eq!(diff.disk.as_deref(), Some("New scene.\n"));
    }

    #[test]
    fn conflict_uses_the_current_commit_and_keeps_git_conflict_markers() {
        let (temp, manuscript) = fixture();
        let root = temp.path();
        let chapter = manuscript.join("Scene.md");
        fs::write(&chapter, "Original\n").unwrap();
        commit(root);
        git(root, &["checkout", "-b", "alternate"]);
        fs::write(&chapter, "Alternate\n").unwrap();
        commit(root);
        git(root, &["checkout", "fiction"]);
        fs::write(&chapter, "Current\n").unwrap();
        commit(root);
        let merge = Command::new("git")
            .current_dir(root)
            .args([
                "-c",
                "user.name=Plume Test",
                "-c",
                "user.email=plume@example.invalid",
                "merge",
                "alternate",
            ])
            .output()
            .unwrap();
        assert_eq!(merge.status.code(), Some(1));
        let report = status(&manuscript).unwrap().unwrap();
        assert_eq!(report.files[0].state, "conflicted");
        let diff = chapter_diff(&manuscript, "Scene.md").unwrap().unwrap();
        assert!(diff.conflicted);
        assert_eq!(diff.committed.as_deref(), Some("Current\n"));
        assert!(diff.staged.is_none());
        assert!(diff.disk.unwrap().contains("<<<<<<<"));
    }
}
