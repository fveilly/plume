use crate::{Editor, Error, Result};
use narrative_project::{Entity, Project, normalize_catalog_name};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, html};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};
use uuid::Uuid;

#[derive(Serialize)]
pub struct WikiPage {
    pub entry: Entity,
    pub body: String,
    pub html: String,
    pub backlinks: Vec<WikiReference>,
    pub outgoing: Vec<WikiReference>,
}

#[derive(Serialize)]
pub struct WikiReference {
    id: Uuid,
    name: String,
    kind: String,
}

impl From<&Entity> for WikiReference {
    fn from(entry: &Entity) -> Self {
        Self {
            id: entry.id,
            name: entry.metadata.name.clone(),
            kind: entry.metadata.kind.clone(),
        }
    }
}

const HOME: &str = "Story Bible";
const WIKI: &str = "http://www.mediawiki.org/xml/export-0.11/";

fn wiki_title(name: &str) -> String {
    let simplified = name.replace(
        [
            '<', '>', '[', ']', '|', '{', '}', '#', ':', '_', '&', '%', '/', '\\', '?',
        ],
        " ",
    );
    let name = simplified
        .trim_matches([' ', '.'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut end = name.len().min(180);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    if end == 0 {
        "Page".into()
    } else {
        name[..end].to_owned()
    }
}

struct WikiLinks {
    by_name: BTreeMap<String, Option<Uuid>>,
    titles: BTreeMap<Uuid, String>,
}

impl WikiLinks {
    fn new(entries: &[Entity]) -> Self {
        let mut links = Self {
            by_name: BTreeMap::new(),
            titles: BTreeMap::new(),
        };
        let mut used = BTreeSet::from([normalize_catalog_name(HOME)]);
        let mut counts = BTreeMap::new();
        for entry in entries {
            *counts
                .entry(normalize_catalog_name(&wiki_title(&entry.metadata.name)))
                .or_insert(0) += 1;
        }
        for entry in entries {
            let name = wiki_title(&entry.metadata.name);
            let key = normalize_catalog_name(&name);
            let mut title = if counts[&key] > 1 || used.contains(&key) {
                format!(
                    "{name} ({})",
                    wiki_title(&entry.metadata.kind)
                        .chars()
                        .take(24)
                        .collect::<String>()
                )
            } else {
                name
            };
            if !used.insert(normalize_catalog_name(&title)) {
                title = format!("{} ({})", wiki_title(&entry.metadata.name), entry.id);
                let mut suffix = 2;
                while !used.insert(normalize_catalog_name(&title)) {
                    title = format!("Page {} {suffix}", entry.id);
                    suffix += 1;
                }
            }
            links.titles.insert(entry.id, title);
            for name in std::iter::once(&entry.metadata.name).chain(&entry.metadata.aliases) {
                links
                    .by_name
                    .entry(normalize_catalog_name(name))
                    .and_modify(|id| {
                        if *id != Some(entry.id) {
                            *id = None;
                        }
                    })
                    .or_insert(Some(entry.id));
            }
        }
        links
    }

    fn targets<'a>(&'a self, body: &'a str) -> impl Iterator<Item = Uuid> + 'a {
        Parser::new_ext(body, Options::ENABLE_WIKILINKS).filter_map(|event| {
            let Event::Start(Tag::Link {
                link_type: LinkType::WikiLink { .. },
                dest_url,
                ..
            }) = event
            else {
                return None;
            };
            self.by_name
                .get(&normalize_catalog_name(&dest_url))
                .copied()
                .flatten()
        })
    }
}

fn escape_xml(value: &str) -> String {
    let mut result = String::new();
    for ch in value.chars() {
        match ch {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            '\t' | '\n' => result.push(ch),
            '\r' => result.push_str("&#13;"),
            '\u{0}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => result.push('\u{fffd}'),
            _ => result.push(ch),
        }
    }
    result
}

fn wiki_literal(value: &str) -> String {
    escape_xml(value)
        .replace('[', "&#91;")
        .replace(']', "&#93;")
        .replace('{', "&#123;")
        .replace('}', "&#125;")
        .replace('|', "&#124;")
        .replace('_', "&#95;")
        .replace('~', "&#126;")
}

fn render_body(body: &str, links: &WikiLinks, exported: bool) -> String {
    let mut link_end = Vec::new();
    let mut rendered = String::new();
    let options =
        Options::ENABLE_WIKILINKS | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES;
    let events = Parser::new_ext(body, options).filter_map(|event| match event {
        Event::Start(Tag::Link {
            link_type,
            dest_url,
            ..
        }) => {
            let wiki_link = matches!(link_type, LinkType::WikiLink { .. });
            let (opening, closing) = if wiki_link {
                match links.by_name.get(&normalize_catalog_name(&dest_url)) {
                    Some(Some(id)) if exported => (format!("[[{}|", links.titles[id]), "]]"),
                    Some(Some(id)) => (
                        format!("<a href=\"#wiki-{id}\" data-wiki-page=\"{id}\">"),
                        "</a>",
                    ),
                    state if !exported => {
                        let description = if state.is_some() {
                            "Ambiguous page name"
                        } else {
                            "Page not found"
                        };
                        (
                            format!("<span class=\"wiki-unresolved\" title=\"{description}\">"),
                            "</span>",
                        )
                    }
                    Some(None) => (String::new(), " (ambiguous page link)"),
                    None => (String::new(), " (page not found)"),
                }
            } else if exported
                && (dest_url.starts_with("https://") || dest_url.starts_with("http://"))
                && !dest_url.contains(|c: char| {
                    c.is_whitespace()
                        || c.is_control()
                        || matches!(c, '[' | ']' | '{' | '}' | '<' | '>')
                })
            {
                (format!("[{} ", escape_xml(&dest_url)), "]")
            } else {
                (String::new(), "")
            };
            link_end.push(closing);
            Some(Event::Html(CowStr::from(opening)))
        }
        Event::End(TagEnd::Link) => link_end.pop().map(|end| Event::Html(end.into())),
        Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => None,
        Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) if exported => {
            Some(Event::Html(wiki_literal(&text).into()))
        }
        Event::Html(text) | Event::InlineHtml(text) => Some(Event::Text(text)),
        other => Some(other),
    });
    html::push_html(&mut rendered, events);
    rendered
}

pub(crate) fn page(project: &Project, id: Uuid, revision: Option<Uuid>) -> Result<WikiPage> {
    let entry = project.catalog_entity(id, revision)?;
    let entries = project.catalog_entities(None)?;
    let links = WikiLinks::new(&entries);
    let body = entry.body()?.to_owned();
    let html = render_body(&body, &links, false);
    let destinations = links.targets(&body).collect::<BTreeSet<_>>();
    let mut backlinks = Vec::new();
    let mut outgoing = Vec::new();
    for other in entries.iter().filter(|other| other.id != id) {
        let source = other.body()?;
        if source.contains("[[") && links.targets(source).any(|target| target == id) {
            backlinks.push(other.into());
        }
        if destinations.contains(&other.id) {
            outgoing.push(other.into());
        }
    }
    Ok(WikiPage {
        entry,
        body,
        html,
        backlinks,
        outgoing,
    })
}

impl Editor {
    pub(crate) fn wiki_page(&self, id: Uuid, revision: Option<Uuid>) -> Result<WikiPage> {
        page(&self.project().reopen()?, id, revision)
    }

    pub fn export_story_bible(&self, timestamp: &str) -> Result<String> {
        let project = self.project().reopen()?;
        let settings = project.manuscript_settings();
        let entries = project.catalog_entities(None)?;
        if entries.is_empty() {
            return Err(Error::InvalidTask(
                "Approve a Story Bible page before exporting the wiki.",
            ));
        }
        let links = WikiLinks::new(&entries);
        let mut categories = BTreeMap::<String, Vec<&str>>::new();
        let mut dump = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mediawiki xmlns=\"{WIKI}\" version=\"0.11\" xml:lang=\"{}\">\n<siteinfo><sitename>{}</sitename><generator>Plume</generator></siteinfo>\n",
            settings.source_locale.as_str(),
            escape_xml(&settings.name)
        );
        for (index, entry) in entries.iter().enumerate() {
            let title = &links.titles[&entry.id];
            let category = wiki_title(&entry.metadata.kind);
            categories.entry(category.clone()).or_default().push(title);
            let mut body = render_body(entry.body()?, &links, true);
            if !entry.metadata.aliases.is_empty() {
                let _ = write!(
                    body,
                    "\n<p><b>Aliases</b> {}</p>\n",
                    wiki_literal(&entry.metadata.aliases.join(", "))
                );
            }
            if !entry.metadata.properties.is_empty() {
                body.push_str("\n<dl>\n");
                for (key, value) in &entry.metadata.properties {
                    let _ = writeln!(
                        body,
                        "<dt>{}</dt><dd>{}</dd>",
                        wiki_literal(key),
                        wiki_literal(value)
                    );
                }
                body.push_str("</dl>\n");
            }
            let _ = write!(body, "\n[[Category:{category}]]\n");
            write_page(&mut dump, index + 2, title, timestamp, &body);
        }
        let mut home = String::new();
        for (category, pages) in categories {
            let _ = writeln!(home, "== {category} ==");
            for title in pages {
                let _ = writeln!(home, "* [[{title}]]");
            }
        }
        write_page(&mut dump, 1, HOME, timestamp, &home);
        dump.push_str("</mediawiki>\n");
        Ok(dump)
    }
}

fn write_page(output: &mut String, id: usize, title: &str, timestamp: &str, text: &str) {
    let hash = wiki_sha1(text);
    let _ = writeln!(
        output,
        "<page><title>{}</title><ns>0</ns><id>{id}</id><revision><id>{id}</id><timestamp>{}</timestamp><contributor><username>Plume</username></contributor><origin>{id}</origin><model>wikitext</model><format>text/x-wiki</format><text xml:space=\"preserve\" bytes=\"{}\" sha1=\"{hash}\">{}</text><sha1>{hash}</sha1></revision></page>",
        escape_xml(title),
        escape_xml(timestamp),
        text.len(),
        escape_xml(text)
    );
}

fn wiki_sha1(text: &str) -> String {
    // MediaWiki represents SHA-1 in base 36, padded to 31 digits.
    let mut digest = Sha1::digest(text.as_bytes());
    let mut encoded = [b'0'; 31];
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    for digit in encoded.iter_mut().rev() {
        let mut remainder = 0u16;
        for byte in &mut digest {
            let value = (remainder << 8) | u16::from(*byte);
            *byte = (value / 36) as u8;
            remainder = value % 36;
        }
        *digit = digits[usize::from(remainder)];
    }
    String::from_utf8_lossy(&encoded).into_owned()
}
