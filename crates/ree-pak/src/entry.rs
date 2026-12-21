//! Entries of the PAK entry table.

use crate::{PakError, PathHash};

/// Size of a v4 entry in bytes.
pub const ENTRY_SIZE: usize = 48;

const COMPRESSION_MASK: u64 = 0x0000_000F;
const ENCRYPTION_MASK: u64 = 0x00FF_0000;

/// How an entry's payload is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    None,
    /// Raw deflate stream (no zlib header).
    Deflate,
    Zstd,
}

impl Compression {
    pub(crate) fn from_bits(bits: u8) -> Option<Self> {
        match bits {
            0 => Some(Self::None),
            1 => Some(Self::Deflate),
            2 => Some(Self::Zstd),
            _ => None,
        }
    }

    /// Attribute bits that encode this compression method.
    pub fn attribute_bits(self) -> u64 {
        match self {
            Self::None => 0,
            Self::Deflate => 1,
            Self::Zstd => 2,
        }
    }
}

/// One entry of the PAK entry table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PakEntry {
    pub hash: PathHash,
    pub offset: u64,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    /// Raw attribute bits; see [`PakEntry::compression`].
    pub attributes: u64,
    pub checksum: u64,
}

impl PakEntry {
    pub(crate) fn from_bytes(b: &[u8; ENTRY_SIZE]) -> Self {
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        let u64_at = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap());
        Self {
            hash: PathHash {
                lower: u32_at(0),
                upper: u32_at(4),
            },
            offset: u64_at(8),
            compressed_size: u64_at(16),
            uncompressed_size: u64_at(24),
            attributes: u64_at(32),
            checksum: u64_at(40),
        }
    }

    /// Serializes the entry in the 48-byte v4 layout.
    pub fn to_bytes(self) -> [u8; ENTRY_SIZE] {
        let mut b = [0u8; ENTRY_SIZE];
        b[0..4].copy_from_slice(&self.hash.lower.to_le_bytes());
        b[4..8].copy_from_slice(&self.hash.upper.to_le_bytes());
        b[8..16].copy_from_slice(&self.offset.to_le_bytes());
        b[16..24].copy_from_slice(&self.compressed_size.to_le_bytes());
        b[24..32].copy_from_slice(&self.uncompressed_size.to_le_bytes());
        b[32..40].copy_from_slice(&self.attributes.to_le_bytes());
        b[40..48].copy_from_slice(&self.checksum.to_le_bytes());
        b
    }

    /// Compression method of the payload.
    pub fn compression(&self) -> Result<Compression, PakError> {
        let bits = (self.attributes & COMPRESSION_MASK) as u8;
        Compression::from_bits(bits).ok_or(PakError::UnknownCompression {
            hash: self.hash,
            method: bits,
        })
    }

    /// Whether the payload uses per-file resource encryption.
    pub fn is_encrypted(&self) -> bool {
        self.attributes & ENCRYPTION_MASK != 0
    }
}
