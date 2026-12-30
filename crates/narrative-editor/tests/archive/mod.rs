//! Writes the ZIP files that hold books.

/// Writes an archive with every second file deflated.
pub fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let (mut archive, mut list) = (Vec::new(), Vec::new());
    for (index, (name, text)) in files.iter().enumerate() {
        let packed = match index % 2 {
            0 => text.as_bytes().to_vec(),
            _ => miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6),
        };
        let mut common = vec![
            20,
            0,
            0,
            0,
            if index % 2 == 0 { 0 } else { 8 },
            0,
            0,
            0,
            0,
            0,
        ];
        common.extend(crc32fast::hash(text.as_bytes()).to_le_bytes());
        common.extend((packed.len() as u32).to_le_bytes());
        common.extend((text.len() as u32).to_le_bytes());
        common.extend((name.len() as u16).to_le_bytes());
        common.extend([0, 0]);
        list.extend(b"PK\x01\x02\x14\0");
        list.extend(&common);
        list.extend([0; 10]);
        list.extend((archive.len() as u32).to_le_bytes());
        list.extend(name.as_bytes());
        archive.extend(b"PK\x03\x04");
        archive.extend(&common);
        archive.extend(name.as_bytes());
        archive.extend(packed);
    }
    let start = archive.len() as u32;
    archive.extend(&list);
    archive.extend(b"PK\x05\x06\0\0\0\0");
    archive.extend([(files.len() as u16).to_le_bytes(); 2].concat());
    archive.extend((list.len() as u32).to_le_bytes());
    archive.extend(start.to_le_bytes());
    archive.extend([0, 0]);
    archive
}
