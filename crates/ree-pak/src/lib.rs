//! Reader and writer for RE Engine PAK archives.
//!
//! This crate is game-agnostic: it must not contain any Street Fighter 6
//! specific logic. The format notes live in `docs/pak-format.md`.

use thiserror::Error;

/// Errors produced while reading or writing PAK archives.
#[derive(Debug, Error)]
pub enum PakError {
    /// An underlying I/O operation failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
