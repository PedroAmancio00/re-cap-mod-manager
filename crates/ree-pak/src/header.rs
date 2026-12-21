//! PAK header and feature flags.

use std::io::Read;

use crate::PakError;

/// Magic bytes at the start of every PAK.
pub const MAGIC: [u8; 4] = *b"KPKA";

/// Size of the header in bytes.
pub(crate) const HEADER_SIZE: usize = 16;

/// Feature flags stored in the header (see `docs/pak-format.md`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FeatureFlags(pub u16);

impl FeatureFlags {
    /// 9 bytes of extra data after the entry table.
    pub const EXTRA_DATA: u16 = 0x04;
    /// The entry table is encrypted.
    pub const ENTRY_ENCRYPTION: u16 = 0x08;
    /// A `u32` after the entry table.
    pub const EXTRA_U32: u16 = 0x10;
    /// A chunk table follows the entry table.
    pub const CHUNK_TABLE: u16 = 0x20;
    /// An entry remap table follows the entry table.
    pub const ENTRY_REMAP: u16 = 0x40;

    /// Flags this reader can handle.
    pub const SUPPORTED: u16 = Self::EXTRA_DATA | Self::EXTRA_U32 | Self::ENTRY_REMAP;

    pub fn contains(self, flag: u16) -> bool {
        self.0 & flag == flag
    }

    /// Bits that are set but not handled by this crate.
    pub fn unsupported_bits(self) -> u16 {
        self.0 & !Self::SUPPORTED
    }
}

/// The fixed 16-byte PAK header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PakHeader {
    pub major_version: u8,
    pub minor_version: u8,
    pub features: FeatureFlags,
    pub total_files: u32,
    pub hash: u32,
}

impl PakHeader {
    pub(crate) fn read(reader: &mut impl Read) -> Result<Self, PakError> {
        let mut buf = [0u8; HEADER_SIZE];
        reader.read_exact(&mut buf)?;

        let magic = [buf[0], buf[1], buf[2], buf[3]];
        if magic != MAGIC {
            return Err(PakError::BadMagic(magic));
        }

        let header = Self {
            major_version: buf[4],
            minor_version: buf[5],
            features: FeatureFlags(u16::from_le_bytes([buf[6], buf[7]])),
            total_files: u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]),
            hash: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
        };

        if header.major_version != 4 || header.minor_version > 2 {
            return Err(PakError::UnsupportedVersion {
                major: header.major_version,
                minor: header.minor_version,
            });
        }
        let unsupported = header.features.unsupported_bits();
        if unsupported != 0 {
            return Err(PakError::UnsupportedFeatures(unsupported));
        }
        Ok(header)
    }
}
