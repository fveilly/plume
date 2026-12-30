//! An EPUB 3 book. The size and the font of the text stay the choice of the reader.

mod parts;

use super::{
    Chapter, ExportOptions, Manuscript,
    markdown::{Notes, address, after_title, end_of, escape, levels, notes, parse},
    zip::zip,
};
use narrative_project::bitmap_type;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Tag, TagEnd, html};
use std::ops::Range;
use uuid::Uuid;

/// A page of the book, and its line in the table of contents.
struct Page {
    file: String,
    title: String,
    /// It stands under the volume before it.
    is_inside: bool,
}

struct Image {
    file: String,
    media: &'static str,
    bytes: Vec<u8>,
}

/// The pictures of the whole book. The same one is kept once.
#[derive(Default)]
struct Images {
    kept: Vec<Image>,
    left_out: usize,
}

impl Images {
    fn keep(&mut self, bytes: Vec<u8>) -> Option<String> {
        if let Some(image) = self.kept.iter().find(|it| it.bytes == bytes) {
            return Some(image.file.clone());
        }
        let media = bitmap_type(&bytes)?;
        let kind = media.strip_prefix("image/")?;
        let file = format!("images/{}.{kind}", self.kept.len() + 1);
        self.kept.push(Image {
            file: file.clone(),
            media,
            bytes,
        });
        Some(file)
    }
}

/// Returns the book and how many pictures it leaves out. `load` finds the picture that a chapter
/// links to.
pub(super) fn write(
    book: &Manuscript,
    id: Uuid,
    load: impl Fn(Uuid, &str) -> Option<Vec<u8>>,
) -> (Vec<u8>, usize) {
    let (title, language) = (&*book.title, &*book.language);
    let mut images = Images::default();
    let mut pages = Vec::new();
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    let mut add = |page: Page, kind: &str, body: &str| {
        let text = parts::page(&page.title, language, kind, body);
        files.push((format!("EPUB/{}", page.file), text.into_bytes()));
        pages.push(page);
    };
    let (mut chapters, mut saved_at) = (0, 0);
    for (at, volume) in book.volumes.iter().enumerate() {
        if let Some(title) = &volume.title {
            let page = Page {
                file: format!("volume-{}.xhtml", at + 1),
                title: title.clone(),
                is_inside: false,
            };
            add(page, "part", &format!("<h1>{}</h1>", escape(title)));
        }
        for chapter in &volume.chapters {
            chapters += 1;
            saved_at = saved_at.max(chapter.saved_at_unix_ms);
            let (title, body) = write_chapter(chapter, book.options, &mut images, &load);
            let page = Page {
                file: format!("chapter-{chapters}.xhtml"),
                title,
                is_inside: volume.title.is_some(),
            };
            add(page, "chapter", &body);
        }
    }
    let heading = format!("<h1>{}</h1>", escape(title));
    let front = parts::page(title, language, "titlepage", &heading);
    let package = parts::package(book, id, saved_at, &pages, &images.kept);
    let mut all = vec![
        // The format wants this one first and not compressed, which its few letters never are.
        ("mimetype".to_owned(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".to_owned(),
            parts::CONTAINER.as_bytes().to_vec(),
        ),
        ("EPUB/package.opf".to_owned(), package.into_bytes()),
        (
            "EPUB/contents.xhtml".to_owned(),
            parts::contents(title, language, &pages).into_bytes(),
        ),
        (
            "EPUB/contents.ncx".to_owned(),
            parts::old_contents(title, id, &pages).into_bytes(),
        ),
        (
            "EPUB/style.css".to_owned(),
            parts::STYLE.as_bytes().to_vec(),
        ),
        ("EPUB/title.xhtml".to_owned(), front.into_bytes()),
    ];
    all.append(&mut files);
    let images_left_out = images.left_out;
    let pictures = images.kept.into_iter();
    all.extend(pictures.map(|it| (format!("EPUB/{}", it.file), it.bytes)));
    (zip(&all), images_left_out)
}

/// Returns the title of the chapter and its page.
fn write_chapter(
    chapter: &Chapter,
    options: ExportOptions,
    images: &mut Images,
    load: &impl Fn(Uuid, &str) -> Option<Vec<u8>>,
) -> (String, String) {
    let events = parse(&chapter.text);
    let (opening, above) = levels(&events);
    let notes = notes(&events);
    let mut title = String::new();
    if opening.is_some() {
        for event in &events[..end_of(&events, 0)] {
            match event {
                Event::Text(text) | Event::Code(text) => title += &clean(text),
                Event::SoftBreak | Event::HardBreak => title.push(' '),
                _ => {}
            }
        }
    }
    let title = title.trim();
    let title = if title.is_empty() {
        &chapter.name
    } else {
        title
    };
    let mut body = String::new();
    if opening.is_none() && options.chapter_titles {
        body += &format!("<h1>{}</h1>\n", escape(title));
    }
    let start = if options.chapter_titles {
        0
    } else {
        after_title(&events, opening)
    };
    let mut writer = Writer {
        options,
        events: &events,
        notes: &notes,
        above,
        called: Vec::new(),
        images,
        load: &|link| load(chapter.id, link),
    };
    html::push_html(
        &mut body,
        writer.write(start..events.len(), false).into_iter(),
    );
    let called = std::mem::take(&mut writer.called);
    if !called.is_empty() {
        body += "<section class=\"notes\" epub:type=\"footnotes\">\n";
        for (at, label) in called.iter().enumerate() {
            let number = at + 1;
            let mark = format!(
                r##"<a epub:type="backlink" role="doc-backlink" href="#call-{number}">{number}.</a> "##
            );
            let mut own = writer.write(notes[label].0.clone(), true);
            if matches!(own.first(), Some(Event::Start(Tag::Paragraph))) {
                own.insert(1, Event::InlineHtml(mark.into()));
            } else {
                own.insert(0, Event::Html(format!("<p>{mark}</p>\n").into()));
            }
            body +=
                &format!(r#"<aside epub:type="footnote" role="doc-footnote" id="note-{number}">"#);
            html::push_html(&mut body, own.into_iter());
            body += "</aside>\n";
        }
        body += "</section>\n";
    }
    (title.to_owned(), body)
}

/// Text without the characters that XML refuses, even as entities.
fn clean(text: &str) -> String {
    let is_allowed = |letter: &char| {
        !matches!(letter, '\u{fffe}' | '\u{ffff}')
            && (!letter.is_ascii_control() || matches!(letter, '\t' | '\n'))
    };
    text.chars().filter(is_allowed).collect()
}

struct Writer<'a, 'b> {
    options: ExportOptions,
    events: &'a [Event<'b>],
    notes: &'a Notes,
    /// How many levels of headings stand above those of the text.
    above: usize,
    /// The notes in the order of their first call, which gives them their numbers.
    called: Vec<String>,
    images: &'a mut Images,
    load: &'a dyn Fn(&str) -> Option<Vec<u8>>,
}

impl<'b> Writer<'_, 'b> {
    fn level(&self, level: HeadingLevel) -> HeadingLevel {
        let own = (level as usize + 1).saturating_sub(self.above).clamp(1, 6);
        HeadingLevel::try_from(own).unwrap_or(level)
    }

    /// The mark that leads to a note.
    fn call(&mut self, label: &str) -> Event<'b> {
        let key = label.to_lowercase();
        let known = self.called.iter().position(|it| *it == key);
        let number = known.unwrap_or(self.called.len()) + 1;
        // The note leads back to its first call.
        let mut id = String::new();
        if known.is_none() {
            self.called.push(key);
            id = format!(r#" id="call-{number}""#);
        }
        let mark = format!(
            r##"<sup{id}><a epub:type="noteref" role="doc-noteref" href="#note-{number}">{number}</a></sup>"##
        );
        Event::InlineHtml(mark.into())
    }

    /// The events that make a page any reader accepts.
    fn write(&mut self, own: Range<usize>, is_note: bool) -> Vec<Event<'b>> {
        let mut out: Vec<Event> = Vec::new();
        let mut is_link = false;
        let mut at = own.start;
        while at < own.end {
            let events = self.events;
            match &events[at] {
                Event::Rule if !self.options.scene_marks => {
                    out.push(Event::Html("<hr class=\"blank\" />\n".into()));
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    out.push(Event::Start(Tag::Heading {
                        level: self.level(*level),
                        id: None,
                        classes: Vec::new(),
                        attrs: Vec::new(),
                    }));
                }
                Event::End(TagEnd::Heading(level)) => {
                    out.push(Event::End(TagEnd::Heading(self.level(*level))));
                }
                // The note stands after the text. One that nothing calls stays where it is.
                Event::Start(Tag::FootnoteDefinition(label)) => {
                    if self.notes.get(&label.to_lowercase()).is_some_and(|it| it.1) {
                        at = end_of(events, at);
                    }
                }
                Event::End(TagEnd::FootnoteDefinition) => {}
                Event::FootnoteReference(label) => {
                    let is_defined = self.notes.contains_key(&label.to_lowercase());
                    out.push(if is_note || !is_defined {
                        Event::Text(format!("[^{label}]").into())
                    } else {
                        self.call(label)
                    });
                }
                Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    ..
                }) => {
                    if let Some(target) = address(*link_type, dest_url) {
                        is_link = true;
                        out.push(Event::Start(Tag::Link {
                            link_type: LinkType::Inline,
                            dest_url: target.into(),
                            title: "".into(),
                            id: "".into(),
                        }));
                    }
                }
                Event::End(TagEnd::Link) => {
                    if std::mem::take(&mut is_link) {
                        out.push(Event::End(TagEnd::Link));
                    }
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    if let Some(file) = (self.load)(dest_url).and_then(|it| self.images.keep(it)) {
                        out.push(Event::Start(Tag::Image {
                            link_type: LinkType::Inline,
                            dest_url: file.into(),
                            title: "".into(),
                            id: "".into(),
                        }));
                    } else {
                        self.images.left_out += 1;
                        at = end_of(events, at);
                    }
                }
                Event::Start(Tag::BlockQuote(_)) => out.push(Event::Start(Tag::BlockQuote(None))),
                Event::Start(Tag::CodeBlock(_)) => {
                    out.push(Event::Start(Tag::CodeBlock(CodeBlockKind::Indented)));
                }
                Event::End(TagEnd::Paragraph)
                    if matches!(out.last(), Some(Event::Start(Tag::Paragraph))) =>
                {
                    // Only a picture that is left out stood in it.
                    out.pop();
                }
                // The preview shows the marks of a web page as they are written.
                Event::Start(Tag::HtmlBlock) => out.push(Event::Start(Tag::Paragraph)),
                Event::End(TagEnd::HtmlBlock) => {
                    if matches!(out.last(), Some(Event::HardBreak)) {
                        out.pop();
                    }
                    out.push(Event::End(TagEnd::Paragraph));
                }
                Event::Html(text) => {
                    out.push(Event::Text(clean(text.trim_end()).into()));
                    out.push(Event::HardBreak);
                }
                Event::InlineHtml(text) | Event::Text(text) => {
                    out.push(Event::Text(clean(text).into()));
                }
                Event::Code(text) => out.push(Event::Code(clean(text).into())),
                Event::TaskListMarker(is_done) => {
                    let mark = if *is_done { "☑ " } else { "☐ " };
                    out.push(Event::Text(mark.into()));
                }
                event => out.push(event.clone()),
            }
            at += 1;
        }
        out
    }
}
