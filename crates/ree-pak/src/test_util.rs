//! Builds small synthetic PAKs for tests, independent of any writer.

use std::io::Write;

use crate::entry::ENTRY_SIZE;
use crate::header::HEADER_SIZE;
use crate::{Compression, PakEntry, PathHash, MAGIC};

pub(crate) struct TestEntry {
    pub path: String,
    pub data: Vec<u8>,
    pub compression: Compression,
    pub uncompressed_size_override: Option<u64>,
    pub extra_attributes: u64,
}

impl TestEntry {
    pub fn new(path: &str, data: &[u8], compression: Compression) -> Self {
        Self {
            path: path.into(),
            data: data.to_vec(),
            compression,
            uncompressed_size_override: None,
            extra_attributes: 0,
        }
    }
}

fn compress(data: &[u8], compression: Compression) -> Vec<u8> {
    match compression {
        Compression::None => data.to_vec(),
        Compression::Deflate => {
            let mut enc =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data).unwrap();
            enc.finish().unwrap()
        }
        Compression::Zstd => zstd::encode_all(data, 3).unwrap(),
    }
}

/// Returns the bytes of a v4.0 PAK with no feature flags.
pub(crate) fn build_pak(entries: &[TestEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&[4, 0]);
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let mut offset = (HEADER_SIZE + entries.len() * ENTRY_SIZE) as u64;
    let mut payloads = Vec::new();
    for e in entries {
        let payload = compress(&e.data, e.compression);
        let entry = PakEntry {
            hash: PathHash::of(&e.path),
            offset,
            compressed_size: payload.len() as u64,
            uncompressed_size: e.uncompressed_size_override.unwrap_or(e.data.len() as u64),
            attributes: e.compression.attribute_bits() | e.extra_attributes,
            checksum: 0,
        };
        out.extend_from_slice(&entry.to_bytes());
        offset += payload.len() as u64;
        payloads.extend_from_slice(&payload);
    }
    out.extend_from_slice(&payloads);
    out
}
