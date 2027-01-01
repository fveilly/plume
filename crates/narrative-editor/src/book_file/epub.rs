//! Reads the text of an EPUB and where its chapters start.

mod package;
mod text;

use super::{
    Block, BookFile, BookFileError, Entry, archive::Archive, find_chapters, outline, settle,
    tag_titles,
};
use package::{Package, Target};
use std::collections::{BTreeMap, HashMap};
use text::Reader;

const MAX_BOOK_BYTES: usize = 64 * 1024 * 1024;

/// Takes the notes that the text calls out of it. One that nothing calls stays a paragraph.
fn notes(
    blocks: &mut [Block],
    owners: &BTreeMap<usize, Target>,
    numbers: &HashMap<Target, usize>,
) -> HashMap<usize, String> {
    let mut notes: HashMap<usize, String> = HashMap::new();
    for (at, owner) in owners {
        let Some(number) = numbers.get(owner) else {
            continue;
        };
        let block = &mut blocks[*at];
        if block.is_visible() {
            let note = notes.entry(*number).or_default();
            if !note.is_empty() {
                note.push_str("\n\n    ");
            }
            note.push_str(&block.text);
        }
        block.is_note = true;
    }
    notes
}

fn find(anchors: &HashMap<Target, usize>, target: &Target) -> Option<usize> {
    anchors.get(target).copied().or_else(|| {
        let whole = Target {
            file: target.file.clone(),
            id: None,
        };
        anchors.get(&whole).copied()
    })
}

pub(super) fn read(archive: &Archive) -> Result<BookFile, BookFileError> {
    let package = Package::read(archive)?;
    let mut reader = Reader::default();
    for sheet in &package.styles {
        // Without its styles a book loses some italics, and keeps its text.
        if let Ok(sheet) = archive.text(sheet) {
            reader.styles.add(&sheet);
        }
    }
    let mut size = 0;
    for file in &package.files {
        let source = archive.text(file)?;
        size += source.len();
        if size > MAX_BOOK_BYTES {
            return Err(BookFileError::TooLarge);
        }
        reader.read(file, &source);
    }
    let mut blocks = reader.blocks;
    if !blocks.iter().any(|block| block.words() > 0) {
        return Err(BookFileError::Empty);
    }
    let images = reader.images + settle(&mut blocks);
    let notes = notes(&mut blocks, &reader.owners, &reader.notes);
    let starts: Vec<_> = package
        .files
        .iter()
        .filter_map(|file| {
            let whole = Target {
                file: file.clone(),
                id: None,
            };
            reader.anchors.get(&whole).copied()
        })
        .collect();
    let mut matter = reader.matter;
    matter.extend(package.matter.iter().filter_map(|target| {
        let start = find(&reader.anchors, target)?;
        let end = starts.iter().find(|other| **other > start);
        Some(start..*end.unwrap_or(&blocks.len()))
    }));
    let entries: Vec<_> = package
        .contents
        .into_iter()
        .filter_map(|it| {
            Some(Entry {
                at: find(&reader.anchors, &it.target)?,
                depth: it.depth,
                label: it.label,
            })
        })
        .filter(|it| it.at < blocks.len())
        .collect();
    let outline = outline(&blocks, &entries);
    tag_titles(&mut blocks, &outline, &starts);
    let chapters = find_chapters(&blocks, &outline, &starts, &matter);
    Ok(BookFile {
        files: 1,
        is_pdf: false,
        has_changes: false,
        title: package.title,
        language: package.language,
        images,
        blocks,
        notes,
        chapters,
    })
}

/// The text of one page of the Web. Its scripts, styles and menus are left out.
pub(super) fn read_page(source: &str) -> BookFile {
    let mut reader = Reader::default();
    reader.read("", source);
    let mut blocks = reader.blocks;
    settle(&mut blocks);
    BookFile {
        files: 1,
        is_pdf: false,
        has_changes: false,
        title: None,
        language: None,
        images: reader.images,
        blocks,
        notes: HashMap::new(),
        chapters: Vec::new(),
    }
}
