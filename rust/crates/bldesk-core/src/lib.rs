//! Core shared constants, typed API client, and domain logic for the BLDesk Rune rewrite.
//!
//! Distinct from the Electron app (`bldesk`) so both can coexist safely.

#![forbid(unsafe_code)]

/// Distinct app identity, config directory, URL scheme, and zoom bounds.
pub mod identity {
    /// Reverse-DNS app ID (distinct from Electron BLDesk).
    pub const APP_ID: &str = "au.com.binarylane.bldesk-rune";

    /// Human-readable application name.
    pub const APP_NAME: &str = "BLDesk (Rune)";

    /// Config/preferences directory name (distinct from Electron `bldesk`).
    pub const CONFIG_DIR: &str = "bldesk-rune";

    /// Custom URL scheme for deep links (distinct from Electron `bldesk://`).
    pub const URL_SCHEME: &str = "bldesk-rune";

    /// Supported desktop zoom bounds (matching BLDesk's `src/main/zoom.ts`).
    pub const ZOOM_MIN: f32 = 0.80;
    pub const ZOOM_MAX: f32 = 1.50;
    pub const ZOOM_DEFAULT: f32 = 1.00;
}

pub use identity::{APP_ID, APP_NAME, CONFIG_DIR, URL_SCHEME, ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};

// Owned by @core-api:
pub mod api;

// Owned by @core-domain-a:
pub mod backups;
pub mod firewall;
pub mod fleet;
pub mod pricing;

// Owned by @core-domain-b:
pub mod commands;
pub mod confirm;
pub mod deeplink;
pub mod failures;
pub mod help;
pub mod history;
pub mod pty;
pub mod ssh;
pub mod storage;
pub mod tags;
pub mod templates;
