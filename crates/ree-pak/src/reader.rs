//! Reading PAK archives.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};

use crate::entry::ENTRY_SIZE;
use crate::header::HEADER_SIZE;
use crate::{Compression, PakEntry, PakError, PakHeader, PathHash};

/// Reads the entry table of a PAK and extracts entries on demand.
pub struct PakReader<R> {
    inner: R,
    header: PakHeader,
    entries: Vec<PakEntry>,
    index: HashMap<PathHash, usize>,
    file_len: u64,
}

impl<R: Read + Seek> PakReader<R> {
    /// Parses the header and entry table from the start of `inner`.
    pub fn new(mut inner: R) -> Result<Self, PakError> {
        let file_len = inner.seek(SeekFrom::End(0))?;
        inner.seek(SeekFrom::Start(0))?;

        let header = PakHeader::read(&mut inner)?;

        let table_len = u64::from(header.total_files) * ENTRY_SIZE as u64;
        if HEADER_SIZE as u64 + table_len > file_len {
            return Err(PakError::Corrupt(format!(
                "entry table of {} entries does not fit in {file_len} bytes",
                header.total_files
            )));
        }

        let mut entries = Vec::with_capacity(header.total_files as usize);
        let mut buf = [0u8; ENTRY_SIZE];
        for _ in 0..header.total_files {
            inner.read_exact(&mut buf)?;
            entries.push(PakEntry::from_bytes(&buf));
        }
        // Trailers after the table (extra u32, extra data, remap table) are not
        // needed: payloads are located through absolute entry offsets.

        for entry in &entries {
            let end = entry.offset.checked_add(entry.compressed_size);
            if end.is_none_or(|end| end > file_len) {
                return Err(PakError::Corrupt(format!(
                    "entry {} lies outside the file",
                    entry.hash
                )));
            }
        }

        // Later duplicates win, matching how the game overrides entries.
        let index = entries
            .iter()
            .enumerate()
            .map(|(i, entry)| (entry.hash, i))
            .collect();

        Ok(Self {
            inner,
            header,
            entries,
            index,
            file_len,
        })
    }

    pub fn header(&self) -> &PakHeader {
        &self.header
    }

    /// All entries, in table order.
    pub fn entries(&self) -> &[PakEntry] {
        &self.entries
    }

    /// Looks up an entry by its path hash.
    pub fn find(&self, hash: PathHash) -> Option<&PakEntry> {
        self.index.get(&hash).map(|&i| &self.entries[i])
    }

    /// Looks up an entry by game path.
    pub fn find_path(&self, path: &str) -> Option<&PakEntry> {
        self.find(PathHash::of(path))
    }

    /// Reads and decompresses an entry's payload.
    pub fn read_entry(&mut self, entry: &PakEntry) -> Result<Vec<u8>, PakError> {
        if entry.is_encrypted() {
            return Err(PakError::EncryptedEntry(entry.hash));
        }
        let compression = entry.compression()?;
        debug_assert!(entry.offset + entry.compressed_size <= self.file_len);

        self.inner.seek(SeekFrom::Start(entry.offset))?;
        let mut raw = Vec::new();
        (&mut self.inner)
            .take(entry.compressed_size)
            .read_to_end(&mut raw)?;

        // Read one byte past the expected size to detect oversized output
        // without unbounded allocation.
        let limit = entry.uncompressed_size.saturating_add(1);
        let data = match compression {
            Compression::None => raw,
            Compression::Deflate => {
                read_limited(flate2::read::DeflateDecoder::new(raw.as_slice()), limit)?
            }
            Compression::Zstd => read_limited(zstd::Decoder::new(raw.as_slice())?, limit)?,
        };

        if data.len() as u64 != entry.uncompressed_size {
            return Err(PakError::SizeMismatch {
                hash: entry.hash,
                expected: entry.uncompressed_size,
                actual: data.len() as u64,
            });
        }
        Ok(data)
    }

    /// Reads an entry by game path; `Ok(None)` if the PAK does not contain it.
    pub fn read_path(&mut self, path: &str) -> Result<Option<Vec<u8>>, PakError> {
        match self.find_path(path).copied() {
            Some(entry) => self.read_entry(&entry).map(Some),
            None => Ok(None),
        }
    }

    /// Returns the underlying reader.
    pub fn into_inner(self) -> R {
        self.inner
    }
}

fn read_limited(reader: impl Read, limit: u64) -> Result<Vec<u8>, PakError> {
    let mut out = Vec::new();
    reader.take(limit).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::test_util::{build_pak, TestEntry};
    use crate::FeatureFlags;

    fn reader(bytes: Vec<u8>) -> PakReader<Cursor<Vec<u8>>> {
        PakReader::new(Cursor::new(bytes)).unwrap()
    }

    #[test]
    fn reads_stored_deflate_and_zstd_entries() {
        let text = b"hello hello hello hello hello".repeat(10);
        let bytes = build_pak(&[
            TestEntry::new("natives/stm/a.txt", b"plain", Compression::None),
            TestEntry::new("natives/stm/b.txt", &text, Compression::Deflate),
            TestEntry::new("natives/stm/c.txt", &text, Compression::Zstd),
        ]);
        let mut pak = reader(bytes);

        assert_eq!(pak.entries().len(), 3);
        assert_eq!(
            pak.read_path("natives/stm/a.txt").unwrap().unwrap(),
            b"plain"
        );
        assert_eq!(pak.read_path("natives/STM/B.txt").unwrap().unwrap(), text);
        assert_eq!(pak.read_path("natives/stm/c.txt").unwrap().unwrap(), text);
        assert_eq!(pak.read_path("natives/stm/missing").unwrap(), None);
        assert_eq!(
            pak.find_path("natives/stm/c.txt")
                .unwrap()
                .compression()
                .unwrap(),
            Compression::Zstd
        );
    }

    #[test]
    fn empty_pak_has_no_entries() {
        assert!(reader(build_pak(&[])).entries().is_empty());
    }

    #[test]
    fn rejects_bad_magic() {
        let mut bytes = build_pak(&[]);
        bytes[0] = b'X';
        assert!(matches!(
            PakReader::new(Cursor::new(bytes)),
            Err(PakError::BadMagic(_))
        ));
    }

    #[test]
    fn rejects_unsupported_version_and_features() {
        let mut bytes = build_pak(&[]);
        bytes[4] = 2;
        assert!(matches!(
            PakReader::new(Cursor::new(bytes)),
            Err(PakError::UnsupportedVersion { major: 2, .. })
        ));

        for flag in [
            FeatureFlags::ENTRY_ENCRYPTION,
            FeatureFlags::CHUNK_TABLE,
            0x8000,
        ] {
            let mut bytes = build_pak(&[]);
            bytes[6..8].copy_from_slice(&flag.to_le_bytes());
            assert!(matches!(
                PakReader::new(Cursor::new(bytes)),
                Err(PakError::UnsupportedFeatures(bits)) if bits == flag
            ));
        }
    }

    #[test]
    fn rejects_truncated_entry_table() {
        let mut bytes = build_pak(&[TestEntry::new("a", b"x", Compression::None)]);
        bytes[8..12].copy_from_slice(&1000u32.to_le_bytes());
        assert!(matches!(
            PakReader::new(Cursor::new(bytes)),
            Err(PakError::Corrupt(_))
        ));
    }

    #[test]
    fn rejects_entry_outside_file() {
        let mut bytes = build_pak(&[TestEntry::new("a", b"x", Compression::None)]);
        // Entry offset field of the first entry.
        bytes[16 + 8..16 + 16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(matches!(
            PakReader::new(Cursor::new(bytes)),
            Err(PakError::Corrupt(_))
        ));
    }

    #[test]
    fn reports_size_mismatch_and_encryption() {
        let mut entry = TestEntry::new("a", b"abc", Compression::None);
        entry.uncompressed_size_override = Some(10);
        let mut pak = reader(build_pak(&[entry]));
        let e = pak.entries()[0];
        assert!(matches!(
            pak.read_entry(&e),
            Err(PakError::SizeMismatch {
                expected: 10,
                actual: 3,
                ..
            })
        ));

        let mut entry = TestEntry::new("b", b"abc", Compression::None);
        entry.extra_attributes = 0x0001_0000;
        let mut pak = reader(build_pak(&[entry]));
        let e = pak.entries()[0];
        assert!(matches!(
            pak.read_entry(&e),
            Err(PakError::EncryptedEntry(_))
        ));
    }

    #[test]
    fn unknown_compression_is_an_error() {
        let mut entry = TestEntry::new("a", b"abc", Compression::None);
        entry.extra_attributes = 0x7;
        let mut pak = reader(build_pak(&[entry]));
        let e = pak.entries()[0];
        assert!(matches!(
            pak.read_entry(&e),
            Err(PakError::UnknownCompression { method: 7, .. })
        ));
    }

    #[test]
    fn later_duplicate_entry_wins() {
        let bytes = build_pak(&[
            TestEntry::new("dup", b"first", Compression::None),
            TestEntry::new("dup", b"second", Compression::None),
        ]);
        assert_eq!(reader(bytes).read_path("dup").unwrap().unwrap(), b"second");
    }
}
