use narrative_core::ContentHash;
use narrative_project::{
    Error, MANIFEST_VERSION, Project,
    merge::{MergeSource, PageAnswers},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const MANIFEST: &str = ".narrative/manifest.json";
const PACKS: &str = ".narrative/history";

struct Book {
    _scratch: tempfile::TempDir,
    root: PathBuf,
    project: Project,
}

impl Book {
    /// Two chapters of thirty paragraphs, the first in two scenes.
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path().join("book");
        let project = Project::init(&root, "en-GB".parse().unwrap(), "***".into()).unwrap();
        for (name, place) in [("01.md", 12), ("02.md", 99)] {
            let path = scratch.path().join(name);
            fs::write(&path, text(name, place, 0)).unwrap();
            project.import(&path).unwrap();
        }
        Self {
            _scratch: scratch,
            root,
            project,
        }
    }

    fn save(&self, chapter: usize, save: usize) {
        let base = self.project.chapter(chapter).unwrap().revision().id;
        self.project
            .save_chapter(chapter, base, &text("01.md", 12, save))
            .unwrap();
    }

    fn manifest(&self) -> Vec<u8> {
        fs::read(self.root.join(MANIFEST)).unwrap()
    }

    fn packs(&self) -> Vec<PathBuf> {
        names(&self.root.join(PACKS))
    }
}

fn names(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).map_or_else(
        |_| Vec::new(),
        |entries| entries.map(|entry| entry.unwrap().path()).collect(),
    )
}

/// A chapter where each save changes one paragraph, somewhere else each time.
fn text(name: &str, scene: usize, save: usize) -> String {
    let mut text = format!("# {name}\n\n");
    for index in 0..30 {
        if index == scene {
            text += "***\n\n";
        }
        let last = (0..=save).rev().find(|save| save % 30 == index);
        let again = last.map_or(0, |last| last / 30 + 1);
        text += &format!("Paragraph {index} was written {again} times.\n\n");
    }
    text
}

fn everything(project: &Project) -> String {
    let manifest = project.manifest().unwrap();
    serde_json::to_string(&(&manifest.chapters, &manifest.archived_chapters)).unwrap()
}

/// Writes the manifest as the first format had it.
fn write_first_format(book: &Book) -> Vec<u8> {
    let mut manifest = book.project.manifest().unwrap();
    manifest.schema_version = 1;
    let bytes = serde_json::to_vec_pretty(&manifest).unwrap();
    fs::write(book.root.join(MANIFEST), &bytes).unwrap();
    for pack in book.packs() {
        fs::remove_file(pack).unwrap();
    }
    bytes
}

#[test]
fn a_long_history_leaves_the_manifest_short() {
    let book = Book::new();
    let mut kept: Vec<String> = Vec::new();
    for save in 1..=200 {
        book.save(1, save);
        let chapter = book.project.chapter(1).unwrap();
        kept.push(serde_json::to_string(chapter.revision()).unwrap());
    }
    let whole = everything(&book.project).len();
    assert!(book.manifest().len() * 10 < whole);
    assert!(book.packs().len() > 1);

    // Another run of Plume reads them all from the files.
    let project = Project::open(&book.root).unwrap();
    let manifest = project.manifest().unwrap();
    let revisions = &manifest.chapters[0].revisions;
    assert_eq!(revisions.len(), 201);
    for (revision, kept) in revisions[1..].iter().zip(&kept) {
        assert_eq!(serde_json::to_string(&**revision).unwrap(), *kept);
        project.load_snapshot(revision).unwrap();
    }

    // An old one still comes back whole.
    let (old, latest) = (revisions[5].id, revisions[200].id);
    project.restore_chapter(1, latest, old).unwrap();
    let back = project.chapter(1).unwrap();
    assert_eq!(back.source(), text("01.md", 12, 5));
    assert_eq!(
        serde_json::to_string(&back.revision().scenes).unwrap(),
        serde_json::to_string(&revisions[5].scenes).unwrap()
    );
}

#[test]
fn packs_are_written_once_and_shared_by_what_follows() {
    let book = Book::new();
    (1..=100).for_each(|save| book.save(1, save));
    let packs: Vec<_> = book
        .packs()
        .into_iter()
        .map(|path| (fs::read(&path).unwrap(), path))
        .collect();
    assert_eq!(packs.len(), 1);
    (101..=180).for_each(|save| book.save(1, save));
    assert!(book.packs().len() > 1);
    for (bytes, path) in packs {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn a_project_in_the_first_format_is_read_then_converted_by_a_save() {
    let book = Book::new();
    (1..=120).for_each(|save| book.save(1, save));
    let before = everything(&book.project);
    let old = write_first_format(&book);

    let project = Project::open(&book.root).unwrap();
    assert_eq!(everything(&project), before);
    // Reading converts nothing.
    assert_eq!(book.manifest(), old);
    assert!(book.packs().is_empty());

    let ids = |project: &Project| -> Vec<_> {
        let manifest = project.manifest().unwrap();
        manifest.chapters[0]
            .revisions
            .iter()
            .map(|r| r.id)
            .collect()
    };
    let known = ids(&project);
    book.save(1, 121);
    let project = Project::open(&book.root).unwrap();
    assert_eq!(ids(&project)[..known.len()], known);
    let converted: serde_json::Value = serde_json::from_slice(&book.manifest()).unwrap();
    assert_eq!(converted["schema_version"], MANIFEST_VERSION);
    assert!(!book.packs().is_empty());
    assert_eq!(
        fs::read(book.root.join(".narrative/manifest-v1.json")).unwrap(),
        old
    );
    let mut manifest = project.manifest().unwrap();
    let revisions = manifest.chapters[0].revisions[..known.len()]
        .iter()
        .map(|revision| narrative_project::Revision::clone(revision))
        .collect::<Vec<_>>();
    manifest.chapters[0].revisions = revisions.into();
    assert_eq!(
        serde_json::to_string(&(&manifest.chapters, &manifest.archived_chapters)).unwrap(),
        before
    );
}

#[test]
fn a_damaged_or_newer_history_is_refused_and_left_alone() {
    let book = Book::new();
    (1..=100).for_each(|save| book.save(1, save));
    let pack = &book.packs()[0];
    let bytes = fs::read(pack).unwrap();
    fs::write(pack, &bytes[..bytes.len() / 2]).unwrap();
    let project = Project::open(&book.root).unwrap();
    assert!(matches!(project.manifest(), Err(Error::CorruptHistory(_))));
    fs::remove_file(pack).unwrap();
    assert!(matches!(
        project.manifest(),
        Err(Error::Io { path, .. }) if path.file_name() == pack.file_name()
    ));
    fs::write(pack, &bytes).unwrap();
    project.manifest().unwrap();

    let manifest = book.manifest();
    let newer = String::from_utf8(manifest).unwrap().replacen(
        &format!("\"schema_version\":{MANIFEST_VERSION}"),
        "\"schema_version\":9",
        1,
    );
    fs::write(book.root.join(MANIFEST), &newer).unwrap();
    assert!(matches!(
        project.manifest(),
        Err(Error::UnsupportedManifest(9))
    ));
    assert_eq!(book.manifest(), newer.as_bytes());
}

#[test]
fn a_history_is_known_by_its_revisions_not_by_its_packs() {
    let book = Book::new();
    (1..=100).for_each(|save| book.save(1, save));
    let hash = |project: &Project| project.manifest().unwrap().sha256().unwrap();
    let before: ContentHash = hash(&book.project);
    write_first_format(&book);
    assert_eq!(hash(&Project::open(&book.root).unwrap()), before);
    book.save(1, 101);
    assert_ne!(hash(&book.project), before);
}

#[test]
fn a_book_taken_into_a_saga_brings_its_old_versions() {
    let [host, guest] = [Book::new(), Book::new()];
    for book in [&host, &guest] {
        (1..=100).for_each(|save| book.save(1, save));
    }
    let revisions = |project: &Project, chapter: usize| {
        serde_json::to_string(&project.manifest().unwrap().chapters[chapter].revisions).unwrap()
    };
    let known = [&host, &guest].map(|book| revisions(&book.project, 0));
    let guests = [MergeSource::read(&guest.root).unwrap()];
    host.project
        .import_books(&guests, &PageAnswers::new(), "One")
        .unwrap();
    let saga = Project::open(&host.root).unwrap();
    assert_eq!(saga.books().len(), 2);
    assert_eq!([0, 2].map(|chapter| revisions(&saga, chapter)), known);
}
