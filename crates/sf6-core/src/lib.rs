//! Core logic for the Street Fighter 6 mod manager.
//!
//! This crate knows nothing about the GUI. It covers game detection, the mod
//! library, deployment and profiles.

pub mod config;
pub mod deploy;
pub mod diagnostics;
pub mod game;
pub mod library;
pub mod model;
pub mod profile;
pub mod reframework;
pub mod running;
pub mod steam;

pub use config::{Config, Theme};
pub use deploy::{DeployError, Deployer};
pub use game::{detect_game, detect_game_for_current_user, DetectError, GameInstall};
pub use library::{ImportError, ModLibrary};
pub use model::{Category, Mod, ModFile, ModId, ModKind, ModOption, OptionRole};
pub use profile::{Profile, ProfileEntry, ProfileStore};

/// Steam app id of Street Fighter 6.
pub const SF6_APP_ID: u32 = 1_364_780;
