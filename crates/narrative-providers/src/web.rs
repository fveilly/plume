//! What a search on the Web would have to respect, before Plume has one. The author approves the
//! exact words of a query, then each page to open. Nothing here opens a connection: a `Transport`
//! does, and Plume ships none.

use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use url::{Host, Url};

const MOST_REDIRECTS: usize = 3;
/// Queries that one approval of a search covers in all.
pub const MOST_QUERIES: usize = 3;
pub const MAX_QUERY_CHARS: usize = 200;
pub const MAX_PAGE_BYTES: usize = 2 * 1024 * 1024;
/// Words in a row that a query may share with the author's texts. More is a quotation.
const SHARED_WORDS: usize = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum WebError {
    #[error("write a query of up to 200 characters on one line")]
    InvalidQuery,
    #[error("this query quotes the book or the notes; write it with other words")]
    PrivateText,
    #[error("this query was not approved")]
    NotApproved,
    #[error("the approved searches are used up")]
    TooManyQueries,
    #[error("this address is not a public page of the Web")]
    Address,
    #[error("this page leads to too many others")]
    TooManyRedirects,
    #[error("this page is too large")]
    TooLarge,
    #[error("this page is not a text")]
    NotText,
    #[error("this page could not be read")]
    Failed,
}

/// What opens connections. It must connect to `address`, and to nothing else: looking the name up
/// again could give another one.
pub trait Transport {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, WebError>;
    /// Asks for a page without cookies, credentials or a referrer, and stops after `limit` bytes.
    fn get(&self, url: &Url, address: IpAddr, limit: usize) -> Result<Response, WebError>;
}

pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// A query as the author sees it, to approve it or not.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct QueryPreview {
    pub query: String,
    pub provider: String,
    pub approval: ContentHash,
}

/// Checks a query against the author's own texts, whose sentences must not leave with it.
pub fn preview_query(
    provider: &str,
    query: &str,
    private_texts: &[&str],
) -> Result<QueryPreview, WebError> {
    let query = query.trim();
    if query.is_empty()
        || query.chars().count() > MAX_QUERY_CHARS
        || query.chars().any(char::is_control)
    {
        return Err(WebError::InvalidQuery);
    }
    let asked = words(query);
    let quotes = |text: &&str| {
        let text = words(text);
        let mut runs = asked.windows(SHARED_WORDS + 1);
        runs.any(|run| text.windows(run.len()).any(|other| other == run))
    };
    if private_texts.iter().any(quotes) {
        return Err(WebError::PrivateText);
    }
    Ok(QueryPreview {
        approval: approval(provider, query),
        query: query.to_owned(),
        provider: provider.to_owned(),
    })
}

fn words(text: &str) -> Vec<String> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn approval(provider: &str, query: &str) -> ContentHash {
    ContentHash::of(format!("web query\n{provider}\n{query}").as_bytes())
}

/// The queries that the author approved, each for one use.
#[derive(Default)]
pub struct Approved {
    left: Vec<ContentHash>,
    used: usize,
}

impl Approved {
    pub fn add(&mut self, preview: &QueryPreview) {
        self.left.push(preview.approval.clone());
    }

    /// Lets one approved query go, in the very words that were approved.
    pub fn take(&mut self, provider: &str, query: &str) -> Result<(), WebError> {
        if self.used == MOST_QUERIES {
            return Err(WebError::TooManyQueries);
        }
        let asked = approval(provider, query);
        let place = self.left.iter().position(|known| *known == asked);
        self.left.remove(place.ok_or(WebError::NotApproved)?);
        self.used += 1;
        Ok(())
    }
}

/// A page as it was on the day it was read.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    /// The address the author approved.
    pub url: String,
    /// The address that answered.
    pub final_url: String,
    pub fetched_at_unix_ms: u64,
    pub sha256: ContentHash,
    pub is_html: bool,
    pub body: String,
}

/// Reads one page that the author approved. Every address on the way is checked, with every place
/// its name leads to.
pub fn fetch(
    transport: &impl Transport,
    address: &str,
    fetched_at_unix_ms: u64,
) -> Result<Snapshot, WebError> {
    let mut url = public_url(address)?;
    for _ in 0..=MOST_REDIRECTS {
        let place = public_place(transport, &url)?;
        let response = transport.get(&url, place, MAX_PAGE_BYTES)?;
        if (300..400).contains(&response.status) {
            let next = response.location.ok_or(WebError::Failed)?;
            let next = url.join(&next).map_err(|_| WebError::Address)?;
            url = public_url(next.as_str())?;
            continue;
        }
        if response.status != 200 {
            return Err(WebError::Failed);
        }
        if response.body.len() > MAX_PAGE_BYTES {
            return Err(WebError::TooLarge);
        }
        let kind = response.content_type.to_ascii_lowercase();
        let kind = kind.split(';').next().unwrap_or_default().trim();
        if !matches!(kind, "text/html" | "text/plain" | "text/markdown") {
            return Err(WebError::NotText);
        }
        let sha256 = ContentHash::of(&response.body);
        return Ok(Snapshot {
            url: address.to_owned(),
            final_url: url.into(),
            fetched_at_unix_ms,
            sha256,
            is_html: kind == "text/html",
            body: String::from_utf8(response.body).map_err(|_| WebError::NotText)?,
        });
    }
    Err(WebError::TooManyRedirects)
}

fn public_url(address: &str) -> Result<Url, WebError> {
    let url = Url::parse(address).map_err(|_| WebError::Address)?;
    let is_plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none();
    let is_public = match url.host() {
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            let last = name.rsplit('.').next().unwrap_or_default();
            name.contains('.')
                && ![
                    "localhost",
                    "local",
                    "internal",
                    "lan",
                    "home",
                    "test",
                    "onion",
                ]
                .contains(&last)
                && !name.ends_with("home.arpa")
        }
        // A page of the Web has a name.
        _ => false,
    };
    if is_plain && is_public {
        Ok(url)
    } else {
        Err(WebError::Address)
    }
}

fn public_place(transport: &impl Transport, url: &Url) -> Result<IpAddr, WebError> {
    let host = url.host_str().ok_or(WebError::Address)?;
    let places = transport.resolve(host)?;
    // One private place among public ones is how a name is turned against the reader.
    if !places.iter().all(|place| is_public(*place)) {
        return Err(WebError::Address);
    }
    places.first().copied().ok_or(WebError::Address)
}

fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => is_public_v6(address),
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_broadcast()
        || address.is_documentation()
        || address.is_multicast()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && (18..20).contains(&b)))
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    if let Some(inside) = address.to_ipv4() {
        return is_public_v4(inside);
    }
    let [first, second, ..] = address.segments();
    // Only global unicast, without the ranges that carry another address or none.
    (first & 0xe000) == 0x2000
        && first != 0x2002
        && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    /// A Web made of set pages. It notes every address it is asked for.
    #[derive(Default)]
    struct Fake {
        names: HashMap<&'static str, Vec<IpAddr>>,
        pages: HashMap<&'static str, (u16, &'static str, &'static str)>,
        asked: RefCell<Vec<String>>,
    }

    impl Transport for Fake {
        fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, WebError> {
            self.names.get(host).cloned().ok_or(WebError::Failed)
        }

        fn get(&self, url: &Url, _: IpAddr, limit: usize) -> Result<Response, WebError> {
            self.asked.borrow_mut().push(url.to_string());
            let (status, kind, body) = self.pages.get(url.as_str()).ok_or(WebError::Failed)?;
            let is_redirect = (300..400).contains(status);
            Ok(Response {
                status: *status,
                content_type: (*kind).to_owned(),
                location: is_redirect.then(|| (*body).to_owned()),
                body: match *body {
                    "huge" => vec![b'a'; limit + 1],
                    "bytes" => vec![0xff, 0xfe],
                    body => body.into(),
                },
            })
        }
    }

    fn web() -> Fake {
        let public = || vec!["93.184.216.34".parse().unwrap()];
        Fake {
            names: HashMap::from([
                ("phares.example.org", public()),
                ("autre.example.org", public()),
                ("maison.example.org", vec!["192.168.1.1".parse().unwrap()]),
                (
                    "double.example.org",
                    vec![
                        "93.184.216.34".parse().unwrap(),
                        "127.0.0.1".parse().unwrap(),
                    ],
                ),
            ]),
            pages: HashMap::from([
                (
                    "https://phares.example.org/",
                    (200, "text/html; charset=utf-8", "<p>Lampe</p>"),
                ),
                ("https://phares.example.org/ici", (302, "", "/")),
                (
                    "https://phares.example.org/maison",
                    (302, "", "https://maison.example.org/"),
                ),
                (
                    "https://phares.example.org/clair",
                    (301, "", "http://autre.example.org/"),
                ),
                (
                    "https://phares.example.org/fichier",
                    (301, "", "file:///etc/passwd"),
                ),
                ("https://phares.example.org/rond", (302, "", "/rond")),
                ("https://phares.example.org/image", (200, "image/png", "x")),
                (
                    "https://phares.example.org/gros",
                    (200, "text/plain", "huge"),
                ),
                (
                    "https://phares.example.org/octets",
                    (200, "text/plain", "bytes"),
                ),
                ("https://phares.example.org/panne", (500, "text/html", "x")),
            ]),
            asked: RefCell::default(),
        }
    }

    #[test]
    fn only_public_pages_are_asked_for_and_every_step_is_checked() {
        let web = web();
        let page = fetch(&web, "https://phares.example.org/ici", 5).unwrap();
        assert_eq!(page.final_url, "https://phares.example.org/");
        assert_eq!((page.fetched_at_unix_ms, page.is_html), (5, true));
        assert_eq!(page.sha256, ContentHash::of(b"<p>Lampe</p>"));
        web.asked.borrow_mut().clear();
        for address in [
            "http://phares.example.org/",
            "file:///etc/passwd",
            "https://moi:secret@phares.example.org/",
            "https://phares.example.org:8443/",
            "https://127.0.0.1/",
            "https://2130706433/",
            "https://[::1]/",
            "https://localhost/",
            "https://routeur.local/",
            "https://maison.example.org/",
            "https://double.example.org/",
            "pas une adresse",
        ] {
            assert_eq!(fetch(&web, address, 0), Err(WebError::Address), "{address}");
        }
        assert!(web.asked.borrow().is_empty());
        for (path, error) in [
            ("maison", WebError::Address),
            ("clair", WebError::Address),
            ("fichier", WebError::Address),
            ("rond", WebError::TooManyRedirects),
            ("image", WebError::NotText),
            ("gros", WebError::TooLarge),
            ("octets", WebError::NotText),
            ("panne", WebError::Failed),
        ] {
            let address = format!("https://phares.example.org/{path}");
            assert_eq!(fetch(&web, &address, 0), Err(error), "{path}");
        }
        let asked = web.asked.borrow();
        assert!(
            asked
                .iter()
                .all(|it| it.starts_with("https://phares.example.org/"))
        );
    }

    #[test]
    fn places_that_are_not_the_public_web_are_told_from_it() {
        for place in [
            "10.0.0.1",
            "172.16.0.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "192.0.2.1",
            "::",
            "::1",
            "fe80::1",
            "fc00::1",
            "::ffff:192.168.0.1",
            "2002:7f00:1::",
            "2001:db8::1",
            "ff02::1",
            "64:ff9b::7f00:1",
        ] {
            assert!(!is_public(place.parse().unwrap()), "{place}");
        }
        for place in ["93.184.216.34", "8.8.8.8", "2606:2800:220:1::1"] {
            assert!(is_public(place.parse().unwrap()), "{place}");
        }
    }

    #[test]
    fn a_query_goes_once_in_the_words_approved_and_never_quotes_the_book() {
        let book = "Iris garde la clé du phare depuis la mort de son père.";
        let preview = |query: &str| preview_query("moteur", query, &[book]);
        assert_eq!(
            preview("Iris garde la clé du phare depuis"),
            Err(WebError::PrivateText)
        );
        for query in ["", " ", "a\nb", &"a".repeat(201)] {
            assert_eq!(preview(query), Err(WebError::InvalidQuery));
        }
        let known = preview(" clé du phare histoire des lampes ").unwrap();
        assert_eq!(known.query, "clé du phare histoire des lampes");
        let mut approved = Approved::default();
        assert_eq!(
            approved.take("moteur", &known.query),
            Err(WebError::NotApproved)
        );
        for _ in 0..4 {
            approved.add(&known);
        }
        assert_eq!(
            approved.take("moteur", "clé du phare"),
            Err(WebError::NotApproved)
        );
        assert_eq!(
            approved.take("autre", &known.query),
            Err(WebError::NotApproved)
        );
        for _ in 0..MOST_QUERIES {
            assert_eq!(approved.take("moteur", &known.query), Ok(()));
        }
        assert_eq!(
            approved.take("moteur", &known.query),
            Err(WebError::TooManyQueries)
        );
    }
}
