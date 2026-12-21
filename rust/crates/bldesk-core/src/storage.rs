//! Isolated `bldesk-rune` config directory, profile persistence, and keyring-first
//! token vault (port of BLDesk's `src/main/safeStorage.ts` and `src/main/ownerFiles.ts`).
//!
//! Security invariants:
//! - Uses the isolated [`crate::identity::CONFIG_DIR`] (`bldesk-rune`), NEVER Electron's `bldesk`.
//! - Refuses unencrypted token storage unless the user explicitly sets `allow_unencrypted = true`.
//! - Always labels unencrypted profiles with [`TokenStatus::Unencrypted`].
//! - Writes vault files atomically with `0600` permissions (dir `0700`) on Unix.

use std::fs;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::history::{ensure_owner_dir, utc_now_iso, write_owner_file_atomic};
use crate::identity::CONFIG_DIR;

/// Returns the isolated OS config directory for BLDesk Rune (`.../bldesk-rune`).
pub fn default_config_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join(CONFIG_DIR);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join(CONFIG_DIR);
        }
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join(CONFIG_DIR);
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".config").join(CONFIG_DIR);
    }
    PathBuf::from(".").join(CONFIG_DIR)
}

/// How a profile's API token is protected on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenStatus {
    Encrypted,
    Unencrypted,
    Unreadable,
}

/// Public profile summary (without the decrypted API token).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    pub created_at: String,
    pub token_status: TokenStatus,
}

/// Active profile including its decrypted token (empty string if unreadable).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActiveProfile {
    pub summary: ProfileSummary,
    pub token: String,
}

/// Request to create or update a profile.
#[derive(Clone, Debug)]
pub struct SaveProfileRequest {
    pub name: String,
    pub token: String,
    pub email: Option<String>,
    pub is_default: Option<bool>,
    pub profile_id: Option<String>,
    /// Must be explicitly opted in by the user when no OS keyring is available.
    pub allow_unencrypted: bool,
}

/// Errors returned by [`VaultStore`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum VaultError {
    #[error(
        "This system has no working keyring, so BLDesk cannot encrypt the token. Unlock a Secret Service keyring or explicitly opt in to unencrypted storage."
    )]
    EncryptionUnavailable,
    #[error(
        "A profile named \"{name}\" already exists. Use the update action on that profile to replace its API key."
    )]
    DuplicateName { name: String },
    #[error("Profile \"{id}\" was not found.")]
    NotFound { id: String },
    #[error("Vault I/O failed: {0}")]
    Io(String),
}

/// Trait implemented by OS keyring backends (Secret Service, Keychain, Credential Manager, or tests).
pub trait KeyringBackend: Send + Sync {
    /// Returns `true` only when real OS-backed encryption is available (never `basic_text` obfuscation).
    fn is_available(&self) -> bool;
    fn encrypt(&self, plaintext: &str) -> Result<Vec<u8>, String>;
    fn decrypt(&self, ciphertext: &[u8]) -> Result<String, String>;
}

/// Default backend when no OS Secret Service integration is wired yet: reports unavailable
/// so the keyring-first policy refuses silent unencrypted storage.
pub struct UnavailableKeyring;

impl KeyringBackend for UnavailableKeyring {
    fn is_available(&self) -> bool {
        false
    }

    fn encrypt(&self, _plaintext: &str) -> Result<Vec<u8>, String> {
        Err("No OS keyring backend available.".to_owned())
    }

    fn decrypt(&self, _ciphertext: &[u8]) -> Result<String, String> {
        Err("No OS keyring backend available.".to_owned())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredProfileRecord {
    id: String,
    name: String,
    encrypted_token: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unencrypted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(default)]
    is_default: bool,
    created_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VaultFile {
    active_profile_id: Option<String>,
    profiles: Vec<StoredProfileRecord>,
}

/// Persistent, keyring-first account profile store rooted inside `config_dir`.
pub struct VaultStore {
    vault_path: PathBuf,
    keyring: Box<dyn KeyringBackend>,
}

impl VaultStore {
    pub fn new(config_dir: impl AsRef<Path>, keyring: Box<dyn KeyringBackend>) -> Self {
        Self {
            vault_path: config_dir.as_ref().join("vault.json"),
            keyring,
        }
    }

    pub fn vault_path(&self) -> &Path {
        &self.vault_path
    }

    pub fn can_encrypt(&self) -> bool {
        self.keyring.is_available()
    }

    /// Lists all profiles without exposing raw tokens.
    pub fn list_profiles(&self) -> Vec<ProfileSummary> {
        self.read_vault()
            .profiles
            .iter()
            .map(|r| self.to_summary(r))
            .collect()
    }

    /// Returns the active profile (or default/first), with `token: ""` if unreadable.
    pub fn active_profile(&self) -> Option<ActiveProfile> {
        let vault = self.read_vault();
        if vault.profiles.is_empty() {
            return None;
        }
        let record = vault
            .active_profile_id
            .as_deref()
            .and_then(|id| vault.profiles.iter().find(|p| p.id == id))
            .or_else(|| vault.profiles.iter().find(|p| p.is_default))
            .or_else(|| vault.profiles.first())?;
        let token = self.decrypt_record(record).unwrap_or_default();
        Some(ActiveProfile {
            summary: self.to_summary(record),
            token,
        })
    }

    /// Saves a new profile or updates an existing profile by `profile_id`.
    ///
    /// Refuses unencrypted fallback when the keyring is unavailable unless
    /// `req.allow_unencrypted == true`.
    pub fn save_profile(&self, req: SaveProfileRequest) -> Result<String, VaultError> {
        let mut vault = self.read_vault();
        let (encrypted_token, unencrypted) =
            self.encode_token(&req.token, req.allow_unencrypted)?;

        let wanted = req.name.trim().to_ascii_lowercase();
        let existing_idx = req
            .profile_id
            .as_deref()
            .and_then(|id| vault.profiles.iter().position(|p| p.id == id));

        if existing_idx.is_none()
            && let Some(dup) = vault
                .profiles
                .iter()
                .find(|p| p.name.trim().to_ascii_lowercase() == wanted)
        {
            return Err(VaultError::DuplicateName {
                name: dup.name.clone(),
            });
        }

        if let Some(idx) = existing_idx {
            let profile_id = vault.profiles[idx].id.clone();
            {
                let existing = &mut vault.profiles[idx];
                existing.encrypted_token = encrypted_token;
                existing.unencrypted = unencrypted;
                if req.email.is_some() {
                    existing.email = req.email;
                }
                if !req.name.trim().is_empty() {
                    existing.name = req.name.trim().to_owned();
                }
            }
            if req.is_default == Some(true) {
                for p in &mut vault.profiles {
                    p.is_default = p.id == profile_id;
                }
                vault.active_profile_id = Some(profile_id.clone());
            }
            self.write_vault(&vault)?;
            return Ok(profile_id);
        }

        let new_id = format!(
            "profile_{}_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            vault.profiles.len() + 1
        );
        let make_default = req.is_default.unwrap_or(vault.profiles.is_empty());
        if make_default {
            for p in &mut vault.profiles {
                p.is_default = false;
            }
            vault.active_profile_id = Some(new_id.clone());
        }
        vault.profiles.push(StoredProfileRecord {
            id: new_id.clone(),
            name: req.name.trim().to_owned(),
            encrypted_token,
            unencrypted,
            email: req.email,
            is_default: make_default,
            created_at: utc_now_iso(),
        });
        self.write_vault(&vault)?;
        Ok(new_id)
    }

    pub fn set_active_profile(&self, profile_id: &str) -> Result<(), VaultError> {
        let mut vault = self.read_vault();
        if !vault.profiles.iter().any(|p| p.id == profile_id) {
            return Err(VaultError::NotFound {
                id: profile_id.to_owned(),
            });
        }
        vault.active_profile_id = Some(profile_id.to_owned());
        self.write_vault(&vault)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), VaultError> {
        let mut vault = self.read_vault();
        vault.profiles.retain(|p| p.id != profile_id);
        if vault.active_profile_id.as_deref() == Some(profile_id) {
            vault.active_profile_id = vault.profiles.first().map(|p| p.id.clone());
        }
        self.write_vault(&vault)
    }

    fn encode_token(
        &self,
        token: &str,
        allow_unencrypted: bool,
    ) -> Result<(String, bool), VaultError> {
        if self.keyring.is_available() {
            let cipher = self
                .keyring
                .encrypt(token)
                .map_err(|_| VaultError::EncryptionUnavailable)?;
            return Ok((hex_encode(&cipher), false));
        }
        if !allow_unencrypted {
            return Err(VaultError::EncryptionUnavailable);
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(token.as_bytes());
        Ok((b64, true))
    }

    fn decrypt_record(&self, record: &StoredProfileRecord) -> Option<String> {
        if record.unencrypted {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&record.encrypted_token)
                .ok()?;
            return String::from_utf8(bytes).ok();
        }
        if !self.keyring.is_available() {
            return None;
        }
        let cipher = hex_decode(&record.encrypted_token)?;
        self.keyring.decrypt(&cipher).ok()
    }

    fn to_summary(&self, record: &StoredProfileRecord) -> ProfileSummary {
        let status = if record.unencrypted {
            TokenStatus::Unencrypted
        } else if self.decrypt_record(record).is_some() {
            TokenStatus::Encrypted
        } else {
            TokenStatus::Unreadable
        };
        ProfileSummary {
            id: record.id.clone(),
            name: record.name.clone(),
            email: record.email.clone(),
            is_default: record.is_default,
            created_at: record.created_at.clone(),
            token_status: status,
        }
    }

    fn read_vault(&self) -> VaultFile {
        if !self.vault_path.exists() {
            return VaultFile::default();
        }
        let Ok(raw) = fs::read_to_string(&self.vault_path) else {
            return VaultFile::default();
        };
        match serde_json::from_str::<VaultFile>(&raw) {
            Ok(v) => v,
            Err(_) => {
                // Move corrupt vault aside so the next save never silently wipes profiles.
                let aside = self.vault_path.with_extension(format!(
                    "json.unreadable-{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0)
                ));
                let _ = fs::rename(&self.vault_path, aside);
                VaultFile::default()
            }
        }
    }

    fn write_vault(&self, vault: &VaultFile) -> Result<(), VaultError> {
        if let Some(parent) = self.vault_path.parent() {
            ensure_owner_dir(parent).map_err(|e| VaultError::Io(e.to_string()))?;
        }
        let json =
            serde_json::to_string_pretty(vault).map_err(|e| VaultError::Io(e.to_string()))?;
        write_owner_file_atomic(&self.vault_path, json.as_bytes())
            .map_err(|e| VaultError::Io(e.to_string()))
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) || hex.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        let byte = u8::from_str_radix(&hex[i..i + 2], 16).ok()?;
        out.push(byte);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeKeyring {
        available: bool,
    }

    impl KeyringBackend for FakeKeyring {
        fn is_available(&self) -> bool {
            self.available
        }

        fn encrypt(&self, plaintext: &str) -> Result<Vec<u8>, String> {
            Ok(plaintext.bytes().map(|b| b ^ 0xAA).collect())
        }

        fn decrypt(&self, ciphertext: &[u8]) -> Result<String, String> {
            let bytes: Vec<u8> = ciphertext.iter().map(|b| b ^ 0xAA).collect();
            String::from_utf8(bytes).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn config_dir_is_isolated_as_bldesk_rune() {
        let dir = default_config_dir();
        assert_eq!(
            dir.file_name().and_then(|n| n.to_str()),
            Some("bldesk-rune")
        );
    }

    #[test]
    fn refuses_unencrypted_fallback_unless_explicitly_opted_in() {
        let tmp = std::env::temp_dir().join(format!("bldesk_vault_unenc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let store = VaultStore::new(&tmp, Box::new(UnavailableKeyring));
        let err = store.save_profile(SaveProfileRequest {
            name: "Work".into(),
            token: "fake-token".into(),
            email: None,
            is_default: None,
            profile_id: None,
            allow_unencrypted: false,
        });
        assert_eq!(err, Err(VaultError::EncryptionUnavailable));
        assert!(store.list_profiles().is_empty());

        let id = store
            .save_profile(SaveProfileRequest {
                name: "Work".into(),
                token: "fake-token".into(),
                email: Some("ops@example.com".into()),
                is_default: None,
                profile_id: None,
                allow_unencrypted: true,
            })
            .unwrap();
        let active = store.active_profile().unwrap();
        assert_eq!(active.summary.id, id);
        assert_eq!(active.summary.token_status, TokenStatus::Unencrypted);
        assert_eq!(active.token, "fake-token");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn encrypts_when_keyring_available_and_rejects_duplicate_names() {
        let tmp = std::env::temp_dir().join(format!("bldesk_vault_enc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        let store = VaultStore::new(&tmp, Box::new(FakeKeyring { available: true }));
        let id = store
            .save_profile(SaveProfileRequest {
                name: "Prod".into(),
                token: "dummy-secret".into(),
                email: None,
                is_default: None,
                profile_id: None,
                allow_unencrypted: false,
            })
            .unwrap();
        assert!(matches!(
            store.save_profile(SaveProfileRequest {
                name: "prod".into(),
                token: "other".into(),
                email: None,
                is_default: None,
                profile_id: None,
                allow_unencrypted: false,
            }),
            Err(VaultError::DuplicateName { .. })
        ));
        let active = store.active_profile().unwrap();
        assert_eq!(active.summary.id, id);
        assert_eq!(active.summary.token_status, TokenStatus::Encrypted);
        assert_eq!(active.token, "dummy-secret");

        // Reopen with locked keyring -> marked Unreadable, token is empty.
        let locked = VaultStore::new(&tmp, Box::new(FakeKeyring { available: false }));
        let locked_active = locked.active_profile().unwrap();
        assert_eq!(locked_active.summary.token_status, TokenStatus::Unreadable);
        assert_eq!(locked_active.token, "");

        let _ = fs::remove_dir_all(&tmp);
    }
}
