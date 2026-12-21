//! Core logic for the Street Fighter 6 mod manager.
//!
//! This crate knows nothing about the GUI. It covers game detection, the mod
//! library, deployment and profiles.

pub mod config;
pub mod game;
pub mod steam;

pub use config::Config;
pub use game::{detect_game, detect_game_for_current_user, DetectError, GameInstall};

/// Steam app id of Street Fighter 6.
pub const SF6_APP_ID: u32 = 1_364_780;
