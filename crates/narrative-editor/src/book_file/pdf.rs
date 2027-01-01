//! Reads the text of a PDF and where its chapters start.

mod layout;
mod page;

use super::{
    Block, BookFile, BookFileError, Entry, Kind, find_chapters,
    headings::{clean_title, headings, matter},
    letters, outline, settle, tag_titles,
};
use hayro_interpret::{
    InterpreterCache, TransformExt,
    hayro_syntax::{
        LoadPdfError, Pdf,
        object::{Array, Dict, Name, Object, ObjectIdentifier, String as PdfString},
        page::Page,
    },
    kurbo::Point,
};
use layout::{Layout, Place, lay_out};
use page::{Sheet, UNKNOWN, read_page, sheets};
use std::collections::{HashMap, HashSet};

/// More lines than any table of contents has.
const MAX_ENTRIES: usize = 5000;
pub(super) fn read(bytes: Vec<u8>) -> Result<BookFile, BookFileError> {
    // The library reads what any program wrote. If it fails on a damaged file, the author has to
    // hear about it instead of losing the window.
    std::panic::catch_unwind(|| read_book(bytes)).unwrap_or(Err(BookFileError::Unreadable))
}

fn read_book(bytes: Vec<u8>) -> Result<BookFile, BookFileError> {
    let pdf = Pdf::new(bytes).map_err(|error| match error {
        LoadPdfError::Decryption(_) => BookFileError::Protected,
        LoadPdfError::Invalid => BookFileError::Unreadable,
    })?;
    let pages = pdf.pages();
    let cache = InterpreterCache::new();
    let drawn: Vec<_> = pages.iter().map(|page| read_page(page, &cache)).collect();
    let images: usize = drawn.iter().map(|page| page.images).sum();
    let sheets = sheets(drawn);
    check_letters(&sheets)?;
    let Layout {
        mut blocks,
        places,
        notes,
    } = lay_out(sheets);
    let words: usize = blocks.iter().map(Block::words).sum();
    if words == 0 || images * 5 > pages.len() * 4 && words < pages.len() * 10 {
        return Err(BookFileError::Empty);
    }
    settle(&mut blocks);
    for (block, place) in blocks.iter_mut().zip(&places) {
        block.page = Some(place.page + 1);
    }
    let catalog = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id());
    let entries = catalog
        .as_ref()
        .map(|catalog| bookmarks(catalog, pages, &places, &blocks))
        .unwrap_or_default();
    let mut found = outline(&blocks, &entries);
    if found.len() > 1 {
        tag_titles(&mut blocks, &found, &[]);
    } else {
        found = headings(&blocks);
    }
    let matter = matter(&blocks, &mut found);
    let chapters = find_chapters(&blocks, &found, &[], &matter);
    Ok(BookFile {
        files: 1,
        is_pdf: true,
        has_changes: false,
        title: pdf
            .metadata()
            .title
            .as_deref()
            .and_then(|title| clean_title(&decode(title))),
        language: catalog
            .and_then(|it| it.get::<PdfString<'_>>("Lang"))
            .map(|it| decode(it.as_bytes()))
            .filter(|it| !it.is_empty()),
        images,
        blocks,
        notes,
        chapters,
    })
}

/// A file can show letters without saying which ones they are.
fn check_letters(sheets: &[Sheet]) -> Result<(), BookFileError> {
    let (mut all, mut unknown) = (0, 0);
    let lines = sheets.iter().flat_map(|sheet| &sheet.lines);
    for letter in lines.flat_map(|line| &line.letters) {
        all += 1;
        unknown += usize::from(letter.letter == UNKNOWN);
    }
    if unknown * 20 > all {
        Err(BookFileError::Garbled)
    } else {
        Ok(())
    }
}

/// Text of the file itself: UTF-16, UTF-8, or one byte for each letter.
fn decode(bytes: &[u8]) -> String {
    let text = match bytes {
        [0xfe, 0xff, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|it| u16::from_be_bytes(*it));
            char::decode_utf16(units).filter_map(Result::ok).collect()
        }
        [0xff, 0xfe, rest @ ..] => {
            let units = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|it| u16::from_le_bytes(*it));
            char::decode_utf16(units).filter_map(Result::ok).collect()
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => bytes
            .iter()
            .map(|byte| match byte {
                0x84 => '—',
                0x85 => '–',
                0x8d => '“',
                0x8e => '”',
                0x8f => '‘',
                0x90 => '’',
                0x96 => 'Œ',
                0x9c => 'œ',
                byte => char::from(*byte),
            })
            .collect(),
    };
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(char::is_control, "")
}

struct Bookmarks<'a, 'b> {
    pages: HashMap<ObjectIdentifier, usize>,
    /// Places that have a name.
    named: HashMap<Vec<u8>, Object<'a>>,
    all: &'b [Page<'a>],
}

impl<'a> Bookmarks<'a, '_> {
    /// The page and height that a bookmark leads to.
    fn place(&self, target: Object<'a>, depth: usize) -> Option<(usize, Option<f64>)> {
        if depth > 4 {
            return None;
        }
        match target {
            Object::Name(name) => self.place(self.named.get(name.as_ref())?.clone(), depth + 1),
            Object::String(name) => self.place(self.named.get(name.as_bytes())?.clone(), depth + 1),
            Object::Dict(it) => self.place(it.get("D")?, depth + 1),
            Object::Array(place) => {
                let page = place.raw_iter().next()?;
                let page = match page.as_obj_ref() {
                    Some(page) => *self.pages.get(&page.into())?,
                    None => usize::try_from(place.iter::<i32>().next()?).ok()?,
                };
                let items: Vec<Object<'_>> = place.iter::<Object<'_>>().collect();
                let number = |at: usize| match items.get(at)? {
                    Object::Number(it) => Some(it.as_f64()),
                    _ => None,
                };
                let height = match items.get(1)? {
                    Object::Name(kind) if kind.as_str() == "XYZ" => number(3),
                    Object::Name(kind) if ["FitH", "FitBH"].contains(&kind.as_str()) => number(2),
                    Object::Name(kind) if kind.as_str() == "FitR" => number(5),
                    _ => None,
                };
                let shape = self.all.get(page)?.initial_transform(true).to_kurbo();
                Some((page, height.map(|it| (shape * Point::new(0.0, it)).y)))
            }
            _ => None,
        }
    }
}

/// Collects the places with a name from a tree of lists.
fn collect_names<'a>(node: &Dict<'a>, depth: usize, named: &mut HashMap<Vec<u8>, Object<'a>>) {
    if let Some(names) = node.get::<Array<'a>>("Names") {
        let items: Vec<Object<'a>> = names.iter::<Object<'a>>().collect();
        for [name, place] in items.as_chunks::<2>().0 {
            if let Object::String(name) = name {
                named.insert(name.as_bytes().to_vec(), place.clone());
            }
        }
    }
    if depth < 16
        && let Some(kids) = node.get::<Array<'a>>("Kids")
    {
        for kid in kids.filter_iter::<Dict<'a>>() {
            collect_names(&kid, depth + 1, named);
        }
    }
}

/// The table of contents that a reader shows beside the pages.
fn bookmarks<'a>(
    catalog: &Dict<'a>,
    pages: &[Page<'a>],
    places: &[Place],
    blocks: &[Block],
) -> Vec<Entry> {
    let Some(first) = catalog
        .get::<Dict<'a>>("Outlines")
        .and_then(|it| it.get::<Dict<'a>>("First"))
    else {
        return Vec::new();
    };
    let mut named = HashMap::new();
    if let Some(tree) = catalog
        .get::<Dict<'a>>("Names")
        .and_then(|it| it.get::<Dict<'a>>("Dests"))
    {
        collect_names(&tree, 0, &mut named);
    }
    if let Some(names) = catalog.get::<Dict<'a>>("Dests") {
        for name in names.keys() {
            if let Some(place) = names.get::<Object<'a>>(name.as_ref()) {
                named.insert(name.as_ref().to_vec(), place);
            }
        }
    }
    let book = Bookmarks {
        pages: pages
            .iter()
            .enumerate()
            .filter_map(|(number, page)| Some((page.raw().obj_id()?, number)))
            .collect(),
        named,
        all: pages,
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut seen = HashSet::new();
    let mut open = vec![(first, 0)];
    while let Some((item, depth)) = open.pop() {
        // A damaged file can have a bookmark that leads back to itself.
        if entries.len() > MAX_ENTRIES || item.obj_id().is_some_and(|id| !seen.insert(id)) {
            break;
        }
        if let Some(next) = item.get::<Dict<'a>>("Next") {
            open.push((next, depth));
        }
        if depth < 16
            && let Some(first) = item.get::<Dict<'a>>("First")
        {
            open.push((first, depth + 1));
        }
        let label = item
            .get::<PdfString<'a>>("Title")
            .map(|it| decode(it.as_bytes()))
            .unwrap_or_default();
        let target = item.get::<Object<'a>>("Dest").or_else(|| {
            let action = item.get::<Dict<'a>>("A")?;
            let kind = action.get::<Name<'a>>("S")?;
            (kind.as_str() == "GoTo").then(|| action.get::<Object<'a>>("D"))?
        });
        if let Some((page, height)) = target.and_then(|it| book.place(it, 0))
            && let Some(at) = find_block(places, blocks, page, height, &label)
        {
            entries.push(Entry {
                at,
                depth,
                label: with_spaces(label, &blocks[at]),
            });
        }
    }
    // Two bookmarks can lead to one place. The first is the part, and the last the chapter.
    entries
}

/// Some programs lose the space of a title that has two lines.
fn with_spaces(label: String, block: &Block) -> String {
    let same = |a: &str, b: &str| {
        let letters = |text: &str| text.replace(char::is_whitespace, "");
        letters(a) == letters(b)
    };
    match block.kind {
        Kind::Heading(_) if same(&label, &block.text) => block.text.clone(),
        _ => label,
    }
}

/// The block a bookmark means: the heading on its page that says the same, or the first block
/// below its height.
fn find_block(
    places: &[Place],
    blocks: &[Block],
    page: usize,
    height: Option<f64>,
    label: &str,
) -> Option<usize> {
    let own =
        || (0..places.len()).filter(|at| places[*at].page == page && blocks[*at].is_visible());
    let label = letters(label);
    let says = |at: &usize| {
        let text = match &blocks[*at].line {
            Some(line) => letters(&line.text),
            None if matches!(blocks[*at].kind, Kind::Heading(_)) => letters(&blocks[*at].text),
            None => return false,
        };
        !text.is_empty() && text == label
    };
    own()
        .find(says)
        .or_else(|| own().find(|at| height.is_none_or(|height| places[*at].y >= height)))
        .or_else(|| {
            (0..places.len()).find(|at| places[*at].page > page && blocks[*at].is_visible())
        })
}
