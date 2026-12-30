//! Reads the text of a Word document and where its chapters start.

mod body;
mod numbering;
mod parts;
mod styles;
mod titles;

use super::{
    Block, BookFile, BookFileError,
    archive::Archive,
    find_chapters,
    headings::{clean_title, headings, matter},
    markup::{Event, read as each_tag},
    settle,
};
use body::{Body, Parts, Shape};
use numbering::Numbering;
pub(super) use parts::{read_as_chapter, read_parts, sort_chapters};
use std::collections::HashMap;
use styles::Styles;

/// Word can write a tag for every word, so a novel takes much more room than its text.
const MAX_PART_BYTES: usize = 256 * 1024 * 1024;

/// How the documents of Word before 2007 start, and those that need a password.
pub(super) const OLD_WORD: [u8; 8] = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1];

/// Why a document that starts like `OLD_WORD` cannot be read.
pub(super) fn why_old(bytes: &[u8]) -> BookFileError {
    let name: Vec<u8> = "EncryptedPackage"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    if bytes.windows(name.len()).any(|it| it == name) {
        BookFileError::Protected
    } else {
        BookFileError::OldWord
    }
}

/// The files that a file of the document names, by their identifier, with what they are for.
struct Links(HashMap<String, (String, String)>);

impl Links {
    fn read(archive: &Archive, file: &str) -> Self {
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
        let source = archive
            .text(&join(folder, &format!("_rels/{name}.rels")))
            .unwrap_or_default();
        let mut links = HashMap::new();
        each_tag(&source, |event| {
            if let Event::Open(it) = event
                && it.name == "relationship"
                && let (Some(id), Some(kind), Some(target)) =
                    (it.get("id"), it.get("type"), it.get("target"))
            {
                let kind = kind.rsplit('/').next().unwrap_or_default();
                links.insert(id.to_owned(), (kind.to_owned(), join(folder, target)));
            }
        });
        Self(links)
    }

    fn first(&self, kind: &str) -> Option<&str> {
        self.0
            .values()
            .find(|(other, _)| other == kind)
            .map(|(_, target)| target.as_str())
    }
}

/// The name in the archive of a file named from a folder.
fn join(folder: &str, target: &str) -> String {
    let (mut parts, target) = match target.strip_prefix('/') {
        Some(target) => (Vec::new(), target),
        None => (folder.split('/').collect(), target),
    };
    for part in target.split('/') {
        match part {
            ".." => {
                parts.pop();
            }
            "." => {}
            part => parts.push(part),
        }
    }
    parts.retain(|it| !it.is_empty());
    parts.join("/")
}

/// The file with the text, when the archive is a Word document.
pub(super) fn document(archive: &Archive) -> Option<String> {
    let links = Links::read(archive, "");
    let named = links.first("officeDocument").map(str::to_owned);
    named
        .or_else(|| Some("word/document.xml".to_owned()))
        .filter(|it| archive.has(it))
}

/// The title that the properties of the document give.
fn title(archive: &Archive) -> Option<String> {
    let name = Links::read(archive, "")
        .first("core-properties")
        .unwrap_or("docProps/core.xml")
        .to_owned();
    let mut title = String::new();
    let mut is_title = false;
    each_tag(&archive.text(&name).ok()?, |event| match event {
        Event::Open(it) => is_title = it.name == "title",
        Event::Close(_) => is_title = false,
        Event::Text(text) if is_title => title.push_str(&text),
        Event::Text(_) => {}
    });
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    clean_title(&title)
}

/// The text of a document, before its chapters are found.
struct Text {
    blocks: Vec<Block>,
    shapes: Vec<Shape>,
    /// The blocks that start a page.
    starts: Vec<usize>,
    notes: HashMap<usize, String>,
    images: usize,
    has_changes: bool,
    languages: HashMap<String, usize>,
}

impl Text {
    fn read(
        archive: &Archive,
        document: &str,
        earlier_notes: usize,
    ) -> Result<Self, BookFileError> {
        let links = Links::read(archive, document);
        let part = |kind| -> Result<String, BookFileError> {
            match links.first(kind).filter(|it| archive.has(it)) {
                Some(name) => archive.text_within(name, MAX_PART_BYTES),
                None => Ok(String::new()),
            }
        };
        let picture = |name: &str| match archive.checksum(name) {
            Some((sum, size)) => format!("{sum:08x}-{size}"),
            None => name.to_owned(),
        };
        let parts = Parts {
            styles: Styles::read(&part("styles")?),
            numbering: Numbering::read(&part("numbering")?),
            images: links
                .0
                .iter()
                .filter(|(_, (kind, _))| kind == "image")
                .map(|(id, (_, target))| (id.clone(), picture(target)))
                .collect(),
        };
        let source = archive.text_within(document, MAX_PART_BYTES)?;
        let body = Body::read(&source, &parts, earlier_notes);
        drop(source);
        let files = [part("footnotes")?, part("endnotes")?];
        Ok(Self {
            notes: body::notes(&files, &body.notes, &parts),
            blocks: body.blocks,
            shapes: body.shapes,
            starts: body.starts,
            images: body.images,
            has_changes: body.has_changes,
            languages: body.languages,
        })
    }

    fn has_words(&self) -> bool {
        self.blocks.iter().any(|block| block.words() > 0)
    }

    /// The language that most of the text is marked with.
    fn language(&self) -> Option<String> {
        let most = self.languages.iter().max_by_key(|(_, count)| **count)?;
        Some(most.0.clone())
    }
}

pub(super) fn read(archive: &Archive, document: &str) -> Result<BookFile, BookFileError> {
    let mut text = Text::read(archive, document, 0)?;
    if !text.has_words() {
        return Err(BookFileError::Empty);
    }
    titles::settle_blanks(&mut text.blocks, &text.shapes);
    let named = titles::settle_titles(&mut text);
    let images = text.images + settle(&mut text.blocks);
    let mut found = headings(&text.blocks);
    let matter = matter(&text.blocks, &mut found);
    // A single heading would leave the rest of the book without a name.
    if found.len() < 2 {
        found.clear();
    }
    let chapters = find_chapters(&text.blocks, &found, &text.starts, &matter);
    Ok(BookFile {
        files: 1,
        is_pdf: false,
        has_changes: text.has_changes,
        title: named.or_else(|| title(archive)),
        language: text.language(),
        images,
        blocks: text.blocks,
        notes: text.notes,
        chapters,
    })
}
