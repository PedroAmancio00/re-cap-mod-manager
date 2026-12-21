//! Reader and writer for RE Engine PAK archives.
//!
//! This crate is game-agnostic: it must not contain any Street Fighter 6
//! specific logic. The format is described in `docs/pak-format.md`.

mod entry;
mod error;
mod hash;
mod header;
pub mod patch;
mod reader;
mod writer;

#[cfg(test)]
mod test_util;

pub use entry::{Compression, PakEntry, ENTRY_SIZE};
pub use error::PakError;
pub use hash::{murmur3_32, PathHash};
pub use header::{FeatureFlags, PakHeader, MAGIC};
pub use reader::PakReader;
pub use writer::{is_streamed_media, PakWriter, WriteCompression};
