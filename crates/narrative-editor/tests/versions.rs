use narrative_editor::{Editor, Error, VersionEnd};
use std::fs;

#[test]
fn an_earlier_version_comes_back_and_the_newer_text_stays() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Drafts");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let id = uuid::Uuid::new_v4();
    editor
        .create_blank_chapter(None, id, "01-le-quai.md")
        .unwrap();
    let long = format!("# Le quai\r\n\r\n{}\r\n", "Maëlle attend. ".repeat(60));
    let short = "# Le quai\r\n\r\nMaëlle part.\r\n";

    let blank = editor.chapter(id).unwrap();
    let written = editor.save(&blank.binding, &long).unwrap();
    assert!(editor.chapter_versions(id).unwrap().is_empty());
    let cut = editor.save(&written.binding, short).unwrap();
    let versions = editor.chapter_versions(id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].end, VersionEnd::Cut);
    let version = versions[0].revision_id;
    assert_eq!(editor.version_text(id, version).unwrap(), long);
    assert!(editor.version_text(id, uuid::Uuid::new_v4()).is_err());

    // The chapter that the author compared must still be the current one.
    assert!(matches!(
        editor.restore_version(&written.binding, version),
        Err(Error::ChangedChapter)
    ));
    assert_eq!(editor.chapter(id).unwrap().text, short);

    let back = editor.restore_version(&cut.binding, version).unwrap();
    assert_eq!(back.text, long);
    assert_eq!(
        fs::read_to_string(root.join("manuscript/01-le-quai.md")).unwrap(),
        long
    );
    let versions = editor.chapter_versions(id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].end, VersionEnd::Return);
    assert_eq!(
        editor.version_text(id, versions[0].revision_id).unwrap(),
        short
    );
}

#[test]
fn a_text_changed_outside_plume_is_not_overwritten() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("Drafts");
    let editor = Editor::create(&root, "fr-FR".parse().unwrap()).unwrap();
    let id = uuid::Uuid::new_v4();
    editor.create_blank_chapter(None, id, "01.md").unwrap();
    let blank = editor.chapter(id).unwrap();
    let first = editor.save(&blank.binding, "Un.\n").unwrap();
    let second = editor.save(&first.binding, "Deux.\n").unwrap();
    let path = root.join("manuscript/01.md");
    fs::write(&path, "Écrit ailleurs.\n").unwrap();
    assert!(matches!(
        editor.restore_version(&second.binding, first.binding.revision_id),
        Err(Error::ChangedChapter)
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), "Écrit ailleurs.\n");
}
