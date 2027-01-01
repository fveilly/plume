//! The author's documents: what they read to write the book, kept beside it.
//!
//! Each document has a folder named after its ID, with a record, the bytes of every version the
//! author gave and the text read from each. The bytes are never written again. The text can be read
//! again from them. The manuscript, its history, the Story Bible and the exports never read any of
//! it, and Git leaves the folder out.

use crate::{Error, Project, Result, SCHEMA_VERSION, json_bytes, merge::names_in, storage};
use narrative_core::ContentHash;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const LIBRARY: &str = ".narrative/library";
const RECORD: &str = "document.json";
const MAX_RECORD_BYTES: u64 = 256 * 1024;
pub const MOST_DOCUMENTS: usize = 200;
/// The largest file a document can come from.
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024 * 1024;
/// The longest text read from one.
pub const MAX_DOCUMENT_TEXT: usize = 8 * 1024 * 1024;
const MAX_TITLE_BYTES: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("this document has no text")]
    Empty,
    #[error("this document is too large")]
    TooLarge,
    #[error("the title of a document is a single line of up to 512 bytes")]
    InvalidTitle,
    #[error("the library already has this document")]
    Duplicate,
    #[error("the library is full")]
    Full,
    #[error("the document is not in the library any more")]
    Unknown,
    #[error("the document changed since; look at it again before using it")]
    Changed,
    #[error("this document cannot be read; its files were left as they are")]
    Unreadable,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentFormat {
    Markdown,
    Text,
    Pdf,
    Docx,
    Html,
}

/// Where a page of the Web came from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WebOrigin {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    pub fetched_at_unix_ms: u64,
}

/// A part of a document with one place to cite: under one heading, and on one page.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    /// The heading it is under, after those that hold it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headings: Vec<String>,
    /// Counted from 1, in a document that has pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// Paragraphs, with an empty line between two.
    pub text: String,
}

/// What a reader found in a document.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentText {
    /// The version of the reader. Another one reads the document again.
    pub reader: u32,
    pub sections: Vec<Section>,
    /// What it could not read, by code.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub schema_version: u32,
    pub project_id: Uuid,
    pub id: Uuid,
    pub title: String,
    /// The name of the file it came from. Its folder is not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    pub format: DocumentFormat,
    pub added_at_unix_ms: u64,
    pub sha256: ContentHash,
    pub bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web: Option<WebOrigin>,
    /// The versions before this one, the last first. Their bytes are kept with the document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<ContentHash>,
}

/// A document to keep.
pub struct NewDocument<'a> {
    pub title: &'a str,
    pub file_name: Option<&'a str>,
    pub format: DocumentFormat,
    pub web: Option<WebOrigin>,
    pub bytes: &'a [u8],
    pub text: &'a DocumentText,
}

#[derive(Debug, Default, Serialize)]
pub struct Library {
    pub documents: Vec<Document>,
    /// The names of the folders that could not be read.
    pub unreadable: Vec<String>,
}

impl NewDocument<'_> {
    fn check(&self) -> Result<&str> {
        let title = self.title.trim();
        if title.is_empty() || title.len() > MAX_TITLE_BYTES || title.chars().any(char::is_control)
        {
            return Err(LibraryError::InvalidTitle.into());
        }
        let length: usize = self.text.sections.iter().map(|it| it.text.len()).sum();
        if self.bytes.len() > MAX_DOCUMENT_BYTES || length > MAX_DOCUMENT_TEXT {
            return Err(LibraryError::TooLarge.into());
        }
        if self
            .text
            .sections
            .iter()
            .all(|it| it.text.trim().is_empty())
        {
            return Err(LibraryError::Empty.into());
        }
        Ok(title)
    }
}

impl Project {
    /// Every document, by title.
    pub fn library(&self) -> Result<Library> {
        let mut library = Library::default();
        for name in names_in(&self.path(LIBRARY)?)? {
            let read = name.parse().ok().map(|id| self.document(id));
            match read {
                Some(Ok(document)) => library.documents.push(document),
                _ => library.unreadable.push(name),
            }
        }
        library
            .documents
            .sort_by(|left, right| (&left.title, left.id).cmp(&(&right.title, right.id)));
        Ok(library)
    }

    pub fn document(&self, id: Uuid) -> Result<Document> {
        let path = self.document_path(id, RECORD)?;
        if storage::metadata(&path)?.is_none() {
            return Err(LibraryError::Unknown.into());
        }
        let bytes = storage::read(&path, MAX_RECORD_BYTES)?;
        serde_json::from_slice::<Document>(&bytes)
            .ok()
            .filter(|document| {
                document.schema_version == SCHEMA_VERSION
                    && document.id == id
                    && document.project_id == self.config.project_id
            })
            .ok_or_else(|| LibraryError::Unreadable.into())
    }

    /// The document in the version its reader saw, or an error that says it changed.
    pub fn document_version(&self, id: Uuid, sha256: &ContentHash) -> Result<Document> {
        let document = self.document(id)?;
        if document.sha256 != *sha256 {
            return Err(LibraryError::Changed.into());
        }
        Ok(document)
    }

    /// The bytes of a version as the author gave them.
    pub fn document_bytes(&self, id: Uuid, sha256: &ContentHash) -> Result<Vec<u8>> {
        let path = self.document_original(id, sha256)?;
        let bytes = storage::read(&path, MAX_DOCUMENT_BYTES as u64)?;
        if ContentHash::of(&bytes) != *sha256 {
            return Err(LibraryError::Unreadable.into());
        }
        Ok(bytes)
    }

    /// Where the kept copy of a version is.
    pub fn document_original(&self, id: Uuid, sha256: &ContentHash) -> Result<PathBuf> {
        self.document_path(id, &format!("{sha256}.original"))
    }

    /// The text read from a version, or none when it has to be read again.
    pub fn document_text(
        &self,
        id: Uuid,
        sha256: &ContentHash,
        reader: u32,
    ) -> Result<Option<DocumentText>> {
        let path = self.document_path(id, &format!("{sha256}.text.json"))?;
        if storage::metadata(&path)?.is_none() {
            return Ok(None);
        }
        let Ok(bytes) = storage::read(&path, MAX_DOCUMENT_TEXT as u64 * 4) else {
            return Ok(None);
        };
        Ok(serde_json::from_slice::<DocumentText>(&bytes)
            .ok()
            .filter(|text| text.reader == reader))
    }

    /// Keeps the text read again from a version.
    pub fn keep_document_text(
        &self,
        id: Uuid,
        sha256: &ContentHash,
        text: &DocumentText,
    ) -> Result<()> {
        let _lock = self.lock()?;
        self.document_version(id, sha256)?;
        self.write_document_text(id, sha256, text)
    }

    pub fn add_document(&self, new: &NewDocument<'_>) -> Result<Document> {
        let title = new.check()?;
        let _lock = self.lock()?;
        let sha256 = ContentHash::of(new.bytes);
        let library = self.library()?;
        if library.documents.iter().any(|known| known.sha256 == sha256) {
            return Err(LibraryError::Duplicate.into());
        }
        if library.documents.len() >= MOST_DOCUMENTS {
            return Err(LibraryError::Full.into());
        }
        let document = Document {
            schema_version: SCHEMA_VERSION,
            project_id: self.config.project_id,
            id: Uuid::new_v4(),
            title: title.to_owned(),
            file_name: new.file_name.map(str::to_owned),
            format: new.format,
            added_at_unix_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            sha256,
            bytes: new.bytes.len(),
            web: new.web.clone(),
            earlier: Vec::new(),
        };
        self.update_gitignore()?;
        self.write_version(&document, new, false)?;
        Ok(document)
    }

    /// Takes another version of a document. The one before stays, so what cited it can be opened.
    pub fn renew_document(
        &self,
        id: Uuid,
        expected: &ContentHash,
        new: &NewDocument<'_>,
    ) -> Result<Document> {
        let title = new.check()?;
        let _lock = self.lock()?;
        let known = self.document_version(id, expected)?;
        let sha256 = ContentHash::of(new.bytes);
        if sha256 == known.sha256 {
            return Ok(known);
        }
        let mut document = known.clone();
        document.earlier.retain(|earlier| *earlier != sha256);
        document.earlier.insert(0, known.sha256);
        document.title = title.to_owned();
        document.file_name = new.file_name.map(str::to_owned);
        document.format = new.format;
        document.web.clone_from(&new.web);
        document.bytes = new.bytes.len();
        document.sha256 = sha256;
        self.write_version(&document, new, true)?;
        Ok(document)
    }

    /// Removes a document for good, with every version and the text read from it.
    pub fn remove_document(&self, id: Uuid, expected: &ContentHash) -> Result<()> {
        let _lock = self.lock()?;
        self.document_version(id, expected)?;
        // The record goes first: without it the rest is not a document any more.
        let folder = self.path(&format!("{LIBRARY}/{id}"))?;
        let record = folder.join(RECORD);
        storage::at(&record, fs::remove_file(&record))?;
        for name in names_in(&folder)? {
            if name.ends_with(".original") || name.ends_with(".text.json") {
                let path = self.document_path(id, &name)?;
                storage::at(&path, fs::remove_file(&path))?;
            }
        }
        // Something else in the folder is not Plume's to remove.
        if names_in(&folder)?.is_empty() {
            storage::at(&folder, fs::remove_dir(&folder))?;
        }
        storage::sync_parent(&folder)
    }

    /// The record comes last: a failure before it leaves the document as it was.
    fn write_version(
        &self,
        document: &Document,
        new: &NewDocument<'_>,
        replace: bool,
    ) -> Result<()> {
        let id = document.id;
        storage::mkdir(&self.path(LIBRARY)?)?;
        storage::mkdir(&self.path(&format!("{LIBRARY}/{id}"))?)?;
        let original = self.document_original(id, &document.sha256)?;
        if storage::metadata(&original)?.is_none() {
            storage::write(&original, new.bytes, false)?;
        }
        self.write_document_text(id, &document.sha256, new.text)?;
        let record = self.document_path(id, RECORD)?;
        storage::write(&record, &json_bytes(document)?, replace)?;
        storage::sync_parent(&record)
    }

    fn write_document_text(
        &self,
        id: Uuid,
        sha256: &ContentHash,
        text: &DocumentText,
    ) -> Result<()> {
        let path = self.document_path(id, &format!("{sha256}.text.json"))?;
        let exists = storage::metadata(&path)?.is_some();
        storage::write(&path, &json_bytes(text)?, exists)
    }

    fn document_path(&self, id: Uuid, name: &str) -> Result<PathBuf> {
        self.checked_file_path(&format!("{LIBRARY}/{id}/{name}"))
    }
}

impl From<LibraryError> for Error {
    fn from(error: LibraryError) -> Self {
        Self::Library(error)
    }
}
