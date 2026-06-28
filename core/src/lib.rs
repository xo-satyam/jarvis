//! J.A.R.V.I.S. core — cross-platform, all-local reasoning agent.
//!
//! This crate holds every piece of platform-agnostic logic so it can be unit
//! tested without a webview, GPU, or microphone. The Tauri shell (`src-tauri`)
//! is a thin adapter that owns the window/tray and forwards events to/from this
//! core via [`JarvisManager`].
//!
//! Architecture mirrors `JARVIS_PLAN_v4.md` §19: one Rust core, thin per-OS
//! abstraction layers, HTML/CSS orb in the webview.

pub mod error;
pub mod settings;
pub mod state;
pub mod manager;

pub mod activation;
pub mod router;
pub mod audio;
pub mod llm;
pub mod vision;
pub mod tools;
pub mod agent;
pub mod memory;
pub mod safety;
pub mod monitor;
pub mod personality;
pub mod plugins;
pub mod observability;
pub mod platform;
pub mod power;
pub mod research;

pub use error::{JarvisError, Recovery, Result};
pub use manager::{AmbientMode, JarvisManager};
pub use settings::Settings;
pub use state::{OrbState, OrbStateName};
