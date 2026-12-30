//! The files of an EPUB besides the text of its chapters.

use super::{Image, Page, escape};
use crate::book_export::Manuscript;
use std::fmt::Write;
use uuid::Uuid;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;

pub(super) const CONTAINER: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
    r#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">"#,
    r#"<rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles>"#,
    "</container>"
);

/// The page of a novel. It sets no font, no size and no color, which belong to the reader.
pub(super) const STYLE: &str = "\
h1, h2, h3, h4, h5, h6 { text-align: center; line-height: 1.3; hyphens: none; break-after: avoid; }
h1 { margin: 3em 0 2em; font-size: 1.5em; }
h2, h3, h4, h5, h6 { margin: 2em 0 1em; font-size: 1.15em; }
p { margin: 0; text-indent: 1.5em; }
h1 + p, h2 + p, h3 + p, h4 + p, h5 + p, h6 + p, hr + p { text-indent: 0; }
hr { width: 20%; margin: 1.5em auto; border: 0; border-top: 1px solid; }
hr.blank { border-top-color: transparent; }
blockquote { margin: 1em 1.5em; }
ul, ol { margin: 1em 0; padding-left: 2em; }
nav ol { list-style: none; }
li p, td p, th p, .notes p { text-indent: 0; }
pre { margin: 1em 0; white-space: pre-wrap; }
table { margin: 1em auto; border-collapse: collapse; }
th, td { padding: 0.3em 0.6em; border: 1px solid; text-align: left; vertical-align: top; }
img { max-width: 100%; height: auto; }
sup { font-size: 0.75em; line-height: 0; }
.notes { margin-top: 2em; border-top: 1px solid; padding-top: 1em; font-size: 0.9em; }
.notes aside { margin-bottom: 0.5em; }
.titlepage h1, .part h1 { margin-top: 30%; font-size: 2em; }
";

/// A page of one kind, which is also its class.
pub(super) fn page(title: &str, language: &str, kind: &str, body: &str) -> String {
    let (title, language) = (escape(title), escape(language));
    format!(
        r#"{HEAD}
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{language}" xml:lang="{language}">
<head><title>{title}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>
<section class="{kind}" epub:type="{kind}">
{body}
</section>
</body>
</html>
"#
    )
}

/// The time as the format wants it.
fn date(unix_ms: u64) -> String {
    let seconds = unix_ms / 1000;
    let mut days = seconds / 86_400;
    let is_leap = |year: u64| {
        year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
    };
    let mut year = 1970;
    loop {
        let length = 365 + u64::from(is_leap(year));
        if days < length {
            break;
        }
        days -= length;
        year += 1;
    }
    let february = 28 + u64::from(is_leap(year));
    let mut month = 1;
    for length in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    format!(
        "{year:04}-{month:02}-{:02}T{hour:02}:{minute:02}:{second:02}Z",
        days + 1
    )
}

pub(super) fn package(
    book: &Manuscript,
    id: Uuid,
    saved_at: u64,
    pages: &[Page],
    images: &[Image],
) -> String {
    let (mut items, mut order) = (String::new(), String::new());
    for (at, page) in pages.iter().enumerate() {
        let _ = write!(
            items,
            r#"<item id="page-{at}" href="{}" media-type="application/xhtml+xml"/>"#,
            page.file
        );
        let _ = write!(order, r#"<itemref idref="page-{at}"/>"#);
    }
    for (at, image) in images.iter().enumerate() {
        let _ = write!(
            items,
            r#"<item id="image-{at}" href="{}" media-type="{}"/>"#,
            image.file, image.media
        );
    }
    let (title, language) = (escape(&book.title), escape(&book.language));
    let date = date(saved_at);
    format!(
        r#"{HEAD}
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="book" xml:lang="{language}">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="book">urn:uuid:{id}</dc:identifier><dc:title>{title}</dc:title><dc:language>{language}</dc:language><meta property="dcterms:modified">{date}</meta></metadata>
<manifest><item id="contents" href="contents.xhtml" media-type="application/xhtml+xml" properties="nav"/><item id="ncx" href="contents.ncx" media-type="application/x-dtbncx+xml"/><item id="style" href="style.css" media-type="text/css"/><item id="title" href="title.xhtml" media-type="application/xhtml+xml"/>{items}</manifest>
<spine toc="ncx"><itemref idref="title"/>{order}</spine>
</package>
"#
    )
}

/// The table of contents. Pages inside a volume stand under it.
fn nested(
    pages: &[Page],
    line: impl Fn(usize, &Page) -> String,
    (open, close): (&str, &str),
    end: &str,
) -> String {
    let mut out = String::new();
    let mut pages = pages.iter().enumerate().peekable();
    while let Some((at, page)) = pages.next() {
        out += &line(at, page);
        if !page.is_inside && pages.peek().is_some_and(|(_, next)| next.is_inside) {
            out += open;
            while let Some((at, page)) = pages.next_if(|(_, next)| next.is_inside) {
                out += &line(at, page);
                out += end;
            }
            out += close;
        }
        out += end;
    }
    out
}

pub(super) fn contents(title: &str, language: &str, pages: &[Page]) -> String {
    let line =
        |_, page: &Page| format!(r#"<li><a href="{}">{}</a>"#, page.file, escape(&page.title));
    let lines = nested(pages, line, ("<ol>", "</ol>"), "</li>\n");
    let start = &pages[0].file;
    let (title, language) = (escape(title), escape(language));
    format!(
        r#"{HEAD}
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{language}" xml:lang="{language}">
<head><title>{title}</title><link rel="stylesheet" type="text/css" href="style.css"/></head>
<body>
<nav epub:type="toc"><h1>{title}</h1>
<ol>
{lines}</ol></nav>
<nav epub:type="landmarks" hidden=""><ol><li><a epub:type="bodymatter" href="{start}">{title}</a></li></ol></nav>
</body>
</html>
"#
    )
}

/// The table of contents of EPUB 2, for older readers.
pub(super) fn old_contents(title: &str, id: Uuid, pages: &[Page]) -> String {
    let line = |at, page: &Page| {
        format!(
            r#"<navPoint id="point-{at}" playOrder="{}"><navLabel><text>{}</text></navLabel><content src="{}"/>"#,
            at + 1,
            escape(&page.title),
            page.file
        )
    };
    let lines = nested(pages, line, ("", ""), "</navPoint>\n");
    let depth = 1 + usize::from(pages.iter().any(|it| it.is_inside));
    let title = escape(title);
    format!(
        r#"{HEAD}
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
<head><meta name="dtb:uid" content="urn:uuid:{id}"/><meta name="dtb:depth" content="{depth}"/><meta name="dtb:totalPageCount" content="0"/><meta name="dtb:maxPageNumber" content="0"/></head>
<docTitle><text>{title}</text></docTitle>
<navMap>
{lines}</navMap>
</ncx>
"#
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates_follow_the_calendar() {
        for (unix_ms, expected) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399_999, "2000-02-28T23:59:59Z"),
            (951_782_400_000, "2000-02-29T00:00:00Z"),
            (1_798_675_199_000, "2026-12-30T23:59:59Z"),
            (4_107_542_400_000, "2100-03-01T00:00:00Z"),
        ] {
            assert_eq!(super::date(unix_ms), expected);
        }
    }
}
