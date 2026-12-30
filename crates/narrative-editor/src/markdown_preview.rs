use crate::{Editor, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use narrative_project::{Project, bitmap_type};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use serde::Serialize;
use std::{collections::HashSet, ops::Range};
use uuid::Uuid;

#[derive(Serialize)]
pub struct MarkdownFootnote {
    label: String,
    body: Range<usize>,
    referenced: bool,
}

impl Editor {
    pub fn markdown_footnotes(&self, markdown: &str) -> Vec<MarkdownFootnote> {
        markdown_footnotes(markdown)
    }

    /// Renders a chapter, whose images are looked up beside it.
    pub fn markdown_preview(&self, chapter: Option<Uuid>, markdown: &str) -> Result<String> {
        let mut project = self.project().reopen()?;
        if let Some(chapter) = chapter {
            project = project.book_of(chapter)?;
        }
        let mut remaining = 8 * 1024 * 1024;
        Ok(render_markdown_preview(markdown, |url| {
            if remaining == 0 {
                return None;
            }
            let bytes = linked_bitmap(&project, url, remaining)?;
            let source = image_source(&bytes)?;
            remaining -= bytes.len() as u64;
            Some(source)
        }))
    }
}

fn markdown_footnotes(markdown: &str) -> Vec<MarkdownFootnote> {
    let text = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let prefix = markdown.len() - text.len();
    let mut notes = Vec::new();
    let mut references = HashSet::new();
    for (event, range) in Parser::new_ext(text, markdown_options()).into_offset_iter() {
        match event {
            Event::FootnoteReference(label) => {
                references.insert(label.into_string());
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let raw = &text[range.clone()];
                let Some(marker) = raw.find("]:") else {
                    continue;
                };
                let body = &raw[marker + 2..];
                let trimmed = body.trim();
                let start =
                    prefix + range.start + marker + 2 + body.len() - body.trim_start().len();
                notes.push(MarkdownFootnote {
                    label: label.into_string(),
                    body: start..start + trimmed.len(),
                    referenced: false,
                });
            }
            _ => {}
        }
    }
    for note in &mut notes {
        note.referenced = references.contains(&note.label);
    }
    notes
}

/// The picture that a link of a chapter leads to, looked up beside the chapters of its book.
pub(crate) fn linked_bitmap(project: &Project, link: &str, max_bytes: u64) -> Option<Vec<u8>> {
    let path = percent_encoding::percent_decode_str(link)
        .decode_utf8()
        .ok()?;
    project.preview_bitmap(&path, max_bytes).ok()
}

/// An image as a page can show it.
pub(crate) fn image_source(bytes: &[u8]) -> Option<String> {
    let media = bitmap_type(bytes)?;
    Some(format!("data:{media};base64,{}", STANDARD.encode(bytes)))
}

pub(super) fn markdown_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_GFM
}

fn render_markdown_preview(
    markdown: &str,
    mut image: impl FnMut(&str) -> Option<String>,
) -> String {
    let mut rendered = String::new();
    let mut image_stack = Vec::new();
    let text = markdown.strip_prefix('\u{feff}').unwrap_or(markdown);
    let prefix_bytes = markdown.len() - text.len();
    let events = Parser::new_ext(text, markdown_options())
        .into_offset_iter()
        .flat_map(|(event, range)| {
            let anchor = matches!(
                &event,
                Event::Start(
                    Tag::Paragraph
                        | Tag::Heading { .. }
                        | Tag::BlockQuote(_)
                        | Tag::List(_)
                        | Tag::Item
                        | Tag::CodeBlock(_)
                        | Tag::Table(_)
                        | Tag::FootnoteDefinition(_)
                ) | Event::Rule
            )
            .then(|| {
                Event::Html(format!("<!--plume-preview:{}-->", prefix_bytes + range.start).into())
            });
            let rendered = match event {
                Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
                Event::Start(Tag::Link { dest_url, .. })
                    if dest_url.starts_with('#')
                        || dest_url.starts_with("https://")
                        || dest_url.starts_with("http://") =>
                {
                    Event::Start(Tag::Link {
                        link_type: pulldown_cmark::LinkType::Inline,
                        dest_url,
                        title: "".into(),
                        id: "".into(),
                    })
                }
                Event::Start(Tag::Link { dest_url, .. }) => Event::Start(Tag::Link {
                    link_type: pulldown_cmark::LinkType::Inline,
                    dest_url: "#".into(),
                    title: dest_url,
                    id: "".into(),
                }),
                Event::Start(Tag::Image {
                    dest_url,
                    title,
                    id,
                    link_type,
                }) => {
                    let source = image(&dest_url);
                    image_stack.push(source.is_some());
                    match source {
                        Some(source) => Event::Start(Tag::Image {
                            dest_url: source.into(),
                            title,
                            id,
                            link_type,
                        }),
                        None => Event::InlineHtml("<span class=\"preview-image\">".into()),
                    }
                }
                Event::End(TagEnd::Image) if !image_stack.pop().unwrap_or(false) => {
                    Event::InlineHtml("</span>".into())
                }
                event => event,
            };
            anchor.into_iter().chain(std::iter::once(rendered))
        });
    html::push_html(&mut rendered, events);
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footnotes_identify_exact_body_bytes_and_ignore_code() {
        let text = "\u{feff}Élan[^note-1].\r\n\r\n[^note-1]: Première ✨.\r\n    Suite.\r\n\r\n```\r\n[^fake]: sample\r\n```\r\n\r\nRetour.";
        let notes = markdown_footnotes(text);
        assert_eq!(notes.len(), 1);
        let note = &notes[0];
        assert_eq!(note.label, "note-1");
        assert!(note.referenced);
        assert_eq!(&text[note.body.clone()], "Première ✨.\r\n    Suite.");
        let preview = render_markdown_preview(text, |_| None);
        assert!(preview.contains("class=\"footnote-reference\""));
        assert!(preview.contains("class=\"footnote-definition\" id=\"note-1\""));
        assert!(!preview.contains("id=\"fake\""));
    }
}
