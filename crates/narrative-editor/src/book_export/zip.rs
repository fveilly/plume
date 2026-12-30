//! Writes the ZIP container of a document.

use miniz_oxide::deflate::compress_to_vec;

const LEVEL: u8 = 6;
/// The first day a ZIP file can name. The real one would make each export differ.
const DAY: [u8; 4] = [0, 0, 0x21, 0];

fn length(value: usize) -> [u8; 4] {
    // A book is far below 4 GB.
    u32::try_from(value).unwrap_or(u32::MAX).to_le_bytes()
}

fn count(value: usize) -> [u8; 2] {
    u16::try_from(value).unwrap_or(u16::MAX).to_le_bytes()
}

/// Files that compression makes no smaller, such as pictures, stay as they are.
pub(super) fn zip(files: &[(impl AsRef<str>, impl AsRef<[u8]>)]) -> Vec<u8> {
    let (mut archive, mut list) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let (name, bytes) = (name.as_ref(), bytes.as_ref());
        let deflated = compress_to_vec(bytes, LEVEL);
        let (method, packed) = if deflated.len() < bytes.len() {
            (8, &*deflated)
        } else {
            (0, bytes)
        };
        // Version 2.0, no flags.
        let mut common = vec![20, 0, 0, 0, method, 0];
        common.extend(DAY);
        common.extend(crc32fast::hash(bytes).to_le_bytes());
        common.extend(length(packed.len()));
        common.extend(length(bytes.len()));
        common.extend(count(name.len()));
        common.extend([0; 2]);
        list.extend(b"PK\x01\x02\x14\0");
        list.extend(&common);
        list.extend([0; 10]);
        list.extend(length(archive.len()));
        list.extend(name.as_bytes());
        archive.extend(b"PK\x03\x04");
        archive.extend(&common);
        archive.extend(name.as_bytes());
        archive.extend(packed);
    }
    let start = length(archive.len());
    archive.extend(&list);
    archive.extend(b"PK\x05\x06\0\0\0\0");
    archive.extend([count(files.len()); 2].concat());
    archive.extend(length(list.len()));
    archive.extend(start);
    archive.extend([0; 2]);
    archive
}
