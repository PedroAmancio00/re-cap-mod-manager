use thiserror::Error;

use crate::PathHash;

/// Errors produced while reading or writing PAK archives.
#[derive(Debug, Error)]
pub enum PakError {
    /// An underlying I/O operation failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The file does not start with the `KPKA` magic.
    #[error("not a PAK file (bad magic {0:02x?})")]
    BadMagic([u8; 4]),
    /// The archive uses a version this crate does not handle.
    #[error("unsupported PAK version {major}.{minor}")]
    UnsupportedVersion { major: u8, minor: u8 },
    /// The archive uses features this crate does not handle.
    #[error("unsupported PAK feature flags {0:#06x}")]
    UnsupportedFeatures(u16),
    /// The header or entry table is inconsistent with the file.
    #[error("corrupt PAK: {0}")]
    Corrupt(String),
    /// An entry uses an unknown compression method.
    #[error("entry {hash} uses unknown compression method {method}")]
    UnknownCompression { hash: PathHash, method: u8 },
    /// An entry is encrypted with per-file resource encryption.
    #[error("entry {0} is encrypted, which is not supported")]
    EncryptedEntry(PathHash),
    /// The same path hash was added twice to a writer.
    #[error("duplicate entry {0}")]
    DuplicateEntry(PathHash),
    /// The number of entries written differs from the number announced.
    #[error("expected {expected} entries, got {actual}")]
    EntryCountMismatch { expected: u32, actual: u32 },
    /// Decompressed data does not have the size recorded in the entry.
    #[error("entry {hash} decompressed to {actual} bytes, expected {expected}")]
    SizeMismatch {
        hash: PathHash,
        expected: u64,
        actual: u64,
    },
}
