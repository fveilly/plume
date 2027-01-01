//! The author's documents, kept beside a book and never part of it.

use narrative_core::ContentHash;
use narrative_project::{
    Project,
    library::{DocumentFormat, DocumentText, NewDocument, Section},
};
use std::{fs, path::Path};
use uuid::Uuid;

fn project(folder: &Path) -> Project {
    let project = Project::init(folder, "fr-FR".parse().unwrap(), "***".into()).unwrap();
    let chapter = folder.join("un.md");
    fs::write(&chapter, "# Un\n\nIris ouvre la porte.\n").unwrap();
    project.import(&chapter).unwrap();
    project
}

fn text(words: &str) -> DocumentText {
    DocumentText {
        reader: 1,
        sections: vec![Section {
            headings: Vec::new(),
            page: None,
            text: words.to_owned(),
        }],
        warnings: Vec::new(),
    }
}

fn new<'a>(title: &'a str, bytes: &'a [u8], text: &'a DocumentText) -> NewDocument<'a> {
    NewDocument {
        title,
        file_name: Some("phares.md"),
        format: DocumentFormat::Markdown,
        web: None,
        bytes,
        text,
    }
}

#[test]
fn a_document_is_kept_renewed_and_removed_without_touching_the_book() {
    let temp = tempfile::tempdir().unwrap();
    let project = project(temp.path());
    let manifest = fs::read(temp.path().join(".narrative/manifest.json")).unwrap();
    let (one, two) = (text("un"), text("deux"));
    let first = project.add_document(&new(" Phares ", b"un", &one)).unwrap();
    assert_eq!(first.title, "Phares");
    let error = |result: narrative_project::Result<_>| -> String {
        result
            .map(|_: narrative_project::library::Document| ())
            .unwrap_err()
            .to_string()
    };
    assert!(error(project.add_document(&new("Encore", b"un", &one))).contains("already"));
    assert!(error(project.add_document(&new("Vide", b" ", &text(" \n")))).contains("no text"));
    assert!(error(project.add_document(&new("a\nb", b"x", &one))).contains("single line"));

    let second = project
        .renew_document(first.id, &first.sha256, &new("Phares", b"deux", &two))
        .unwrap();
    assert_eq!(second.earlier, std::slice::from_ref(&first.sha256));
    // What cited the first version still finds it.
    assert_eq!(
        project.document_bytes(first.id, &first.sha256).unwrap(),
        b"un"
    );
    assert!(error(project.document_version(first.id, &first.sha256)).contains("changed"));
    assert!(
        error(project.renew_document(first.id, &first.sha256, &new("Phares", b"x", &one)))
            .contains("changed")
    );

    // The text can be lost: it is read again from the bytes.
    let folder = temp.path().join(format!(".narrative/library/{}", first.id));
    let kept = folder.join(format!("{}.text.json", second.sha256));
    fs::write(&kept, "{").unwrap();
    assert!(
        project
            .document_text(first.id, &second.sha256, 1)
            .unwrap()
            .is_none()
    );
    project
        .keep_document_text(first.id, &second.sha256, &two)
        .unwrap();
    assert_eq!(
        project.document_text(first.id, &second.sha256, 1).unwrap(),
        Some(two)
    );
    assert!(
        project
            .document_text(first.id, &second.sha256, 2)
            .unwrap()
            .is_none()
    );
    // Bytes that are not those of the version are not used.
    fs::write(
        project.document_original(first.id, &second.sha256).unwrap(),
        "faux",
    )
    .unwrap();
    assert!(project.document_bytes(first.id, &second.sha256).is_err());

    // Nothing of it is in the book, its history or Git.
    assert_eq!(
        fs::read(temp.path().join(".narrative/manifest.json")).unwrap(),
        manifest
    );
    let ignored = fs::read_to_string(temp.path().join(".narrative/.gitignore")).unwrap();
    assert!(ignored.lines().any(|line| line == "/library/"));

    project.remove_document(first.id, &second.sha256).unwrap();
    assert!(!folder.exists());
    assert!(project.library().unwrap().documents.is_empty());
    assert!(error(project.document(first.id)).contains("any more"));
}

#[test]
fn a_document_of_another_project_or_a_broken_one_is_listed_and_not_read() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (here, there) = (project(a.path()), project(b.path()));
    let words = text("un");
    let known = there.add_document(&new("Phares", b"un", &words)).unwrap();
    let target = a.path().join(format!(".narrative/library/{}", known.id));
    fs::create_dir_all(&target).unwrap();
    let source = b
        .path()
        .join(format!(".narrative/library/{}/document.json", known.id));
    fs::copy(source, target.join("document.json")).unwrap();
    fs::create_dir_all(a.path().join(".narrative/library/notes")).unwrap();
    let library = here.library().unwrap();
    assert!(library.documents.is_empty());
    assert_eq!(library.unreadable.len(), 2);
    let sha256 = ContentHash::of(b"un");
    assert!(here.document_bytes(known.id, &sha256).is_err());
    assert!(here.remove_document(Uuid::new_v4(), &sha256).is_err());
    assert!(target.join("document.json").exists());
}

#[test]
fn a_file_of_the_project_cannot_be_a_link_out_of_it() {
    // A folder where a file has to be is refused too: no path of the library follows one.
    let temp = tempfile::tempdir().unwrap();
    let project = project(temp.path());
    let id = Uuid::new_v4();
    fs::create_dir_all(
        temp.path()
            .join(format!(".narrative/library/{id}/document.json")),
    )
    .unwrap();
    assert!(project.document(id).is_err());
}
