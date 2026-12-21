//! Writing PAK archives.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};

use crate::entry::ENTRY_SIZE;
use crate::header::HEADER_SIZE;
use crate::{Compression, PakEntry, PakError, PathHash, MAGIC};

/// zstd level used for compressed entries; favours speed.
const ZSTD_LEVEL: i32 = 3;

/// How the writer stores entry payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteCompression {
    /// Store payloads as-is, like community patch PAK writers do. This is
    /// the safe choice for patch PAKs.
    #[default]
    Store,
    /// Compress with zstd, falling back to storing when that is not smaller.
    /// Streamed media is always stored (see [`is_streamed_media`]).
    Zstd,
}

/// Whether `data` is media the game streams straight from the PAK (movies,
/// Wwise sound banks and packages). Such entries must be stored
/// uncompressed: a compressed movie can hang the game on start-up.
///
/// The magic numbers are the ones REE.Packer checks before compressing.
pub fn is_streamed_media(data: &[u8]) -> bool {
    let (Some(first), Some(second)) = (data.get(0..4), data.get(4..8)) else {
        return false;
    };
    matches!(
        first,
        // ASF/WMV header GUID start, "REMV", "BKHD" (Wwise bank), "AKPK" (Wwise package)
        [0x30, 0x26, 0xB2, 0x75] | b"REMV" | b"BKHD" | b"AKPK"
    ) || second == b"ftyp" // MP4/MOV
}

/// Streams a v4.0 PAK with no feature flags and an unencrypted entry table,
/// the layout community tools use for patch PAKs (see `docs/pak-format.md`).
///
/// The number of entries must be known up front: space for the header and
/// entry table is reserved first, payloads are written as they are added,
/// and the table is filled in by [`PakWriter::finish`].
pub struct PakWriter<W: Write + Seek> {
    inner: W,
    expected_entries: u32,
    compression: WriteCompression,
    entries: Vec<PakEntry>,
    seen: HashSet<PathHash>,
    position: u64,
}

impl<W: Write + Seek> PakWriter<W> {
    /// Starts a PAK that will hold exactly `entry_count` entries.
    pub fn new(
        mut inner: W,
        entry_count: u32,
        compression: WriteCompression,
    ) -> Result<Self, PakError> {
        let data_start = (HEADER_SIZE + entry_count as usize * ENTRY_SIZE) as u64;
        inner.seek(SeekFrom::Start(0))?;
        // Write zeros so the reserved area exists even if no payload follows.
        std::io::copy(&mut std::io::repeat(0).take(data_start), &mut inner)?;
        Ok(Self {
            inner,
            expected_entries: entry_count,
            compression,
            entries: Vec::with_capacity(entry_count as usize),
            seen: HashSet::new(),
            position: data_start,
        })
    }

    /// Adds an entry for a game path such as `natives/stm/foo.tex.123`.
    pub fn add(&mut self, path: &str, data: &[u8]) -> Result<(), PakError> {
        self.add_hash(PathHash::of(path), data)
    }

    /// Adds an entry identified by its path hash.
    ///
    /// Each hash may be added once; resolving conflicts between mods is the
    /// caller's job.
    pub fn add_hash(&mut self, hash: PathHash, data: &[u8]) -> Result<(), PakError> {
        if self.entries.len() as u32 >= self.expected_entries {
            return Err(PakError::EntryCountMismatch {
                expected: self.expected_entries,
                actual: self.entries.len() as u32 + 1,
            });
        }
        if !self.seen.insert(hash) {
            return Err(PakError::DuplicateEntry(hash));
        }

        let compressed = match self.compression {
            WriteCompression::Store => None,
            WriteCompression::Zstd if is_streamed_media(data) => None,
            WriteCompression::Zstd => {
                Some(zstd::bulk::compress(data, ZSTD_LEVEL)?).filter(|c| c.len() < data.len())
            }
        };
        let (payload, compression) = match &compressed {
            Some(bytes) => (bytes.as_slice(), Compression::Zstd),
            None => (data, Compression::None),
        };

        self.inner.write_all(payload)?;
        self.entries.push(PakEntry {
            hash,
            offset: self.position,
            compressed_size: payload.len() as u64,
            uncompressed_size: data.len() as u64,
            attributes: compression.attribute_bits(),
            checksum: 0,
        });
        self.position += payload.len() as u64;
        Ok(())
    }

    /// Writes the header and entry table, and returns the underlying writer.
    ///
    /// The table is sorted by hash (upper half, then lower half), as in the
    /// game's own PAKs and those of community tools: the game may search it
    /// by hash instead of reading it in order.
    pub fn finish(mut self) -> Result<W, PakError> {
        let count = self.entries.len() as u32;
        if count != self.expected_entries {
            return Err(PakError::EntryCountMismatch {
                expected: self.expected_entries,
                actual: count,
            });
        }

        self.entries.sort_by_key(|e| e.hash.as_u64());
        let mut head = Vec::with_capacity(HEADER_SIZE + self.entries.len() * ENTRY_SIZE);
        head.extend_from_slice(&MAGIC);
        head.extend_from_slice(&[4, 0]); // version 4.0
        head.extend_from_slice(&0u16.to_le_bytes()); // no feature flags
        head.extend_from_slice(&count.to_le_bytes());
        head.extend_from_slice(&0u32.to_le_bytes()); // header hash, unused
        for entry in &self.entries {
            head.extend_from_slice(&entry.to_bytes());
        }

        self.inner.seek(SeekFrom::Start(0))?;
        self.inner.write_all(&head)?;
        self.inner.seek(SeekFrom::Start(self.position))?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::PakReader;

    fn write(entries: &[(&str, Vec<u8>)], compression: WriteCompression) -> Vec<u8> {
        let mut writer =
            PakWriter::new(Cursor::new(Vec::new()), entries.len() as u32, compression).unwrap();
        for (path, data) in entries {
            writer.add(path, data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn sample_entries() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("natives/stm/chara/a.tex.1", b"tiny".to_vec()),
            ("natives/stm/chara/b.mesh.2", b"repeat ".repeat(500)),
            ("natives/stm/empty.bin", Vec::new()),
            (
                "natives/stm/sound/c.bnk.3",
                (0..=255u8).cycle().take(4096).collect(),
            ),
        ]
    }

    #[test]
    fn round_trips_stored_and_zstd() {
        for compression in [WriteCompression::Store, WriteCompression::Zstd] {
            let entries = sample_entries();
            let bytes = write(&entries, compression);
            let mut pak = PakReader::new(Cursor::new(bytes)).unwrap();

            assert_eq!(pak.header().major_version, 4);
            assert_eq!(pak.header().minor_version, 0);
            assert_eq!(pak.entries().len(), entries.len());
            for (path, data) in &entries {
                assert_eq!(&pak.read_path(path).unwrap().unwrap(), data, "{path}");
            }
        }
    }

    #[test]
    fn zstd_only_used_when_smaller() {
        let bytes = write(
            &[
                ("compressible", b"aaaa".repeat(1000)),
                ("tiny", b"x".to_vec()),
            ],
            WriteCompression::Zstd,
        );
        let pak = PakReader::new(Cursor::new(bytes)).unwrap();
        let compression = |p| pak.find_path(p).unwrap().compression().unwrap();
        assert_eq!(compression("compressible"), Compression::Zstd);
        assert_eq!(compression("tiny"), Compression::None);
    }

    #[test]
    fn entry_table_is_sorted_by_hash() {
        let names: Vec<String> = (0..40)
            .map(|i| format!("natives/stm/file_{i}.tex.1"))
            .collect();
        let entries: Vec<(&str, Vec<u8>)> = names
            .iter()
            .map(|n| (n.as_str(), n.clone().into_bytes()))
            .collect();
        let bytes = write(&entries, WriteCompression::Store);
        let mut reader = PakReader::new(Cursor::new(bytes)).unwrap();
        let keys: Vec<u64> = reader.entries().iter().map(|e| e.hash.as_u64()).collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted);
        for (name, data) in &entries {
            assert_eq!(&reader.read_path(name).unwrap().unwrap(), data);
        }
    }

    #[test]
    fn streamed_media_is_never_compressed() {
        // An MP4/MOV header followed by very compressible data.
        let mut movie = b"\0\0\0\x20ftypqt  ".to_vec();
        movie.extend(std::iter::repeat_n(0u8, 4096));
        let mut bank = b"BKHD".to_vec();
        bank.extend(std::iter::repeat_n(7u8, 4096));
        assert!(is_streamed_media(&movie) && is_streamed_media(&bank));
        assert!(!is_streamed_media(b"MESH\0\0\0\0"));
        assert!(!is_streamed_media(b"tiny"));

        let bytes = write(
            &[
                ("natives/stm/streaming/title_start.mov.1", movie.clone()),
                ("natives/stm/sound.bnk.2.x64", bank.clone()),
            ],
            WriteCompression::Zstd,
        );
        let mut reader = PakReader::new(Cursor::new(bytes)).unwrap();
        for entry in reader.entries() {
            assert!(matches!(entry.compression(), Ok(Compression::None)));
        }
        assert_eq!(
            reader
                .read_path("natives/stm/streaming/title_start.mov.1")
                .unwrap()
                .unwrap(),
            movie
        );
    }

    #[test]
    fn empty_pak_round_trips() {
        let bytes = write(&[], WriteCompression::Store);
        assert_eq!(bytes.len(), HEADER_SIZE);
        assert!(PakReader::new(Cursor::new(bytes))
            .unwrap()
            .entries()
            .is_empty());
    }

    #[test]
    fn output_is_deterministic() {
        let a = write(&sample_entries(), WriteCompression::Zstd);
        let b = write(&sample_entries(), WriteCompression::Zstd);
        assert_eq!(a, b);
    }

    #[test]
    fn rejects_duplicates_and_wrong_counts() {
        let mut writer =
            PakWriter::new(Cursor::new(Vec::new()), 2, WriteCompression::Store).unwrap();
        writer.add("natives/a", b"1").unwrap();
        assert!(matches!(
            writer.add("NATIVES/A", b"2"),
            Err(PakError::DuplicateEntry(_))
        ));
        assert!(matches!(
            writer.finish(),
            Err(PakError::EntryCountMismatch {
                expected: 2,
                actual: 1
            })
        ));

        let mut writer =
            PakWriter::new(Cursor::new(Vec::new()), 1, WriteCompression::Store).unwrap();
        writer.add("a", b"1").unwrap();
        assert!(matches!(
            writer.add("b", b"2"),
            Err(PakError::EntryCountMismatch { .. })
        ));
    }

    #[test]
    fn writes_to_a_real_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("re_chunk_000.pak.patch_001.pak");

        let file = std::fs::File::create(&path).unwrap();
        let mut writer = PakWriter::new(file, 1, WriteCompression::Zstd).unwrap();
        writer
            .add("natives/stm/x.txt", &b"data".repeat(100))
            .unwrap();
        writer.finish().unwrap();

        let mut pak = PakReader::new(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(
            pak.read_path("natives/stm/x.txt").unwrap().unwrap(),
            b"data".repeat(100)
        );
    }
}
