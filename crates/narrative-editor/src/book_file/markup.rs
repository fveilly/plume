//! The tags and text of the XML and XHTML files of a book or a Word document, in order. The tokenizer of an HTML
//! parser reads both, and forgives what a strict XML parser would refuse a whole book for.

use html5ever::{
    TokenizerResult,
    tendril::StrTendril,
    tokenizer::{
        BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
    },
};
use std::cell::RefCell;

pub(super) struct Element {
    /// In lower case and without a namespace prefix.
    pub(super) name: String,
    attributes: Vec<(String, String)>,
}

impl Element {
    /// The value of an attribute, named in lower case.
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(other, _)| other == name)
            .map(|(_, value)| value.as_str())
    }

    /// The value of an attribute, whatever its namespace prefix.
    pub(super) fn named(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(other, _)| other.rsplit(':').next() == Some(name))
            .map(|(_, value)| value.as_str())
    }

    /// Whether a list of words, such as a class, holds one of these.
    pub(super) fn has(&self, attribute: &str, words: &[&str]) -> bool {
        self.get(attribute).is_some_and(|value| {
            value
                .split_ascii_whitespace()
                .any(|word| words.contains(&word))
        })
    }
}

pub(super) enum Event {
    Open(Element),
    Close(String),
    Text(String),
}

const VOID: [&str; 5] = ["br", "hr", "img", "link", "meta"];

/// Hands over the events one by one, with the pieces of a text joined.
struct Events<F>(RefCell<(String, F)>);

fn local(name: &str) -> String {
    let name = name.rsplit_once(':').map_or(name, |(_, name)| name);
    name.to_ascii_lowercase()
}

impl<F: FnMut(Event)> Events<F> {
    fn tag(&self, tag: Tag) {
        self.end_text();
        let each = &mut self.0.borrow_mut().1;
        let name = local(&tag.name);
        if tag.kind != StartTag {
            // The start of these already closed them.
            if !VOID.contains(&name.as_str()) {
                each(Event::Close(name));
            }
            return;
        }
        // In the package file of a book, `meta` and `link` can hold text. It is not used.
        let is_closed = tag.self_closing || VOID.contains(&name.as_str());
        each(Event::Open(Element {
            name: name.clone(),
            attributes: tag
                .attrs
                .into_iter()
                .map(|it| {
                    (
                        it.name.local.to_ascii_lowercase().to_string(),
                        it.value.into(),
                    )
                })
                .collect(),
        }));
        if is_closed {
            each(Event::Close(name));
        }
    }

    fn end_text(&self) {
        let (text, each) = &mut *self.0.borrow_mut();
        if !text.is_empty() {
            each(Event::Text(std::mem::take(text)));
        }
    }
}

impl<F: FnMut(Event)> TokenSink for Events<F> {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) => self.tag(tag),
            Token::CharacterTokens(text) => self.0.borrow_mut().0.push_str(&text),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// Reads a file from start to end without keeping it: a Word document can hold a million tags.
pub(super) fn read(source: &str, each: impl FnMut(Event)) {
    let input = BufferQueue::default();
    input.push_back(StrTendril::from(source));
    let sink = Events(RefCell::new((String::new(), each)));
    let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
    while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
    tokenizer.end();
    tokenizer.sink.end_text();
}

pub(super) fn events(source: &str) -> Vec<Event> {
    let mut events = Vec::new();
    read(source, |event| events.push(event));
    events
}
