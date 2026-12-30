//! The ZIP container of an EPUB or a Word document. Only what they use is read: stored and deflated
//! files.

use super::BookFileError;
use std::collections::HashMap;

/// The largest text file read from an EPUB. A novel in one file is far below it.
const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

struct Entry {
    method: u16,
    is_encrypted: bool,
    checksum: u32,
    packed: usize,
    size: usize,
    header: usize,
}

pub(super) struct Archive {
    bytes: Vec<u8>,
    entries: HashMap<String, Entry>,
}

fn number<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..at.checked_add(N)?)?.try_into().ok()
}

fn short(bytes: &[u8], at: usize) -> Option<usize> {
    number(bytes, at).map(|it| u16::from_le_bytes(it).into())
}

fn long(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(u32::from_le_bytes(number(bytes, at)?)).ok()
}

impl Archive {
    pub(super) fn new(bytes: Vec<u8>) -> Result<Self, BookFileError> {
        let entries = Self::list(&bytes).ok_or(BookFileError::Unreadable)?;
        Ok(Self { bytes, entries })
    }

    /// Reads the list of files, which stands at the end of the archive.
    fn list(bytes: &[u8]) -> Option<HashMap<String, Entry>> {
        const END: usize = 22;
        let last = bytes.len().checked_sub(END)?;
        let end = (last.saturating_sub(u16::MAX.into())..=last)
            .rev()
            .find(|at| bytes[*at..].starts_with(b"PK\x05\x06"))?;
        let mut at = long(bytes, end + 16)?;
        let mut entries = HashMap::new();
        for _ in 0..short(bytes, end + 10)? {
            if !bytes.get(at..)?.starts_with(b"PK\x01\x02") {
                return None;
            }
            let length = short(bytes, at + 28)?;
            let name = bytes.get(at + 46..at + 46 + length)?;
            entries.insert(
                String::from_utf8_lossy(name).into_owned(),
                Entry {
                    is_encrypted: short(bytes, at + 8)? & 1 != 0,
                    method: u16::from_le_bytes(number(bytes, at + 10)?),
                    checksum: u32::from_le_bytes(number(bytes, at + 16)?),
                    packed: long(bytes, at + 20)?,
                    size: long(bytes, at + 24)?,
                    header: long(bytes, at + 42)?,
                },
            );
            at += 46 + length + short(bytes, at + 30)? + short(bytes, at + 32)?;
        }
        Some(entries)
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// What tells the contents of a file from those of another.
    pub(super) fn checksum(&self, name: &str) -> Option<(u32, usize)> {
        self.entries.get(name).map(|it| (it.checksum, it.size))
    }

    pub(super) fn text(&self, name: &str) -> Result<String, BookFileError> {
        self.text_within(name, MAX_TEXT_BYTES)
    }

    /// The text of a file of at most `limit` bytes: UTF-8, or UTF-16 with a byte order mark.
    pub(super) fn text_within(&self, name: &str, limit: usize) -> Result<String, BookFileError> {
        let entry = self.entries.get(name).ok_or(BookFileError::Unreadable)?;
        if entry.is_encrypted {
            return Err(BookFileError::Protected);
        }
        if entry.size > limit {
            return Err(BookFileError::TooLarge);
        }
        let bytes = self.unpack(entry).ok_or(BookFileError::Unreadable)?;
        let wide = |read: fn([u8; 2]) -> u16| {
            let (units, _) = bytes[2..].as_chunks();
            String::from_utf16(&units.iter().copied().map(read).collect::<Vec<_>>()).ok()
        };
        match bytes.as_slice() {
            [0xff, 0xfe, ..] => wide(u16::from_le_bytes),
            [0xfe, 0xff, ..] => wide(u16::from_be_bytes),
            [0xef, 0xbb, 0xbf, text @ ..] => String::from_utf8(text.to_vec()).ok(),
            _ => String::from_utf8(bytes).ok(),
        }
        .ok_or(BookFileError::Unreadable)
    }

    fn unpack(&self, entry: &Entry) -> Option<Vec<u8>> {
        let header = self.bytes.get(entry.header..)?;
        if !header.starts_with(b"PK\x03\x04") {
            return None;
        }
        let start = 30 + short(header, 26)? + short(header, 28)?;
        let packed = header.get(start..start.checked_add(entry.packed)?)?;
        let bytes = match entry.method {
            0 => packed.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(packed, entry.size).ok()?,
            _ => return None,
        };
        (crc32fast::hash(&bytes) == entry.checksum).then_some(bytes)
    }
}
