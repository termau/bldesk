//! Core shared constants and domain helpers for the BLDesk Rune rewrite.
//!
//! Distinct from the Electron app (`bldesk`) so both can coexist safely during Phase 1 spikes.

#![forbid(unsafe_code)]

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
