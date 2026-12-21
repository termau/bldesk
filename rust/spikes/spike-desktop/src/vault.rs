//! Off-UI-thread OS keyring wrapper over `rune::credentials::Credentials` (Linux Secret Service
//! over D-Bus via `rune-dbus`).
//!
//! Security policy matching BLDesk's `src/main/safeStorage.ts`:
//! - Never silently fall back to plaintext when the OS keyring is unavailable or locked.
//! - Plaintext storage is only permitted when the user explicitly opts in (`allow_unencrypted`).

use rune::credentials::{CredentialError, Credentials};

pub const VAULT_SERVICE: &str = "au.com.binarylane.bldesk-rune-spike.vault";
pub const TEST_ACCOUNT: &str = "spike-selftest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageMode {
    OsKeyring,
    ExplicitUnencryptedOptIn,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VaultError {
    KeyringUnavailable(String),
    Denied,
    Backend(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::KeyringUnavailable(msg) => write!(f, "keyring unavailable: {msg}"),
            Self::Denied => f.write_str("keyring access denied or locked"),
            Self::Backend(msg) => write!(f, "keyring error: {msg}"),
        }
    }
}

/// Evaluates whether saving a token is permitted under BLDesk's no-silent-fallback policy.
/// Never falls back to plaintext unless `allow_unencrypted` is explicitly `true`.
pub fn decide_storage_mode(
    keyring_available: bool,
    allow_unencrypted: bool,
) -> Result<StorageMode, VaultError> {
    if keyring_available {
        return Ok(StorageMode::OsKeyring);
    }
    if allow_unencrypted {
        return Ok(StorageMode::ExplicitUnencryptedOptIn);
    }
    Err(VaultError::KeyringUnavailable(
        "No working Secret Service keyring; refusing silent plaintext fallback without explicit user opt-in".into(),
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoundTripReport {
    pub persistent: bool,
    pub wrote: bool,
    pub read_matched: bool,
    pub deleted: bool,
    pub absent_after_delete: bool,
}

/// Runs write -> read -> verify -> delete -> verify-absent on the supplied `Credentials` store.
/// MUST be called off the UI thread when `store` is `Credentials::system()`.
pub fn run_round_trip(
    store: &Credentials,
    service: &str,
    account: &str,
    fake_token: &[u8],
) -> Result<RoundTripReport, VaultError> {
    let persistent = store.is_persistent();

    // Ensure clean slate before writing.
    store.delete_account(service, account).map_err(map_err)?;

    store
        .write_account(service, account, fake_token)
        .map_err(map_err)?;

    let read_res = store.read_account(service, account).map_err(map_err);
    let read_matched = match read_res {
        Ok(Some(cred)) => cred.account() == account && cred.secret() == fake_token,
        Ok(None) => false,
        Err(e) => {
            // Best-effort cleanup so we never leave a test token behind.
            let _ = store.delete_account(service, account);
            return Err(e);
        }
    };

    let deleted = store.delete_account(service, account).map_err(map_err)?;
    let absent_after_delete = store
        .read_account(service, account)
        .map_err(map_err)?
        .is_none();

    Ok(RoundTripReport {
        persistent,
        wrote: true,
        read_matched,
        deleted,
        absent_after_delete,
    })
}

fn map_err(err: CredentialError) -> VaultError {
    match err {
        CredentialError::Unsupported => VaultError::KeyringUnavailable(err.to_string()),
        CredentialError::Denied => VaultError::Denied,
        other => VaultError::Backend(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_silent_plaintext_fallback_when_keyring_unavailable() {
        assert_eq!(decide_storage_mode(true, false), Ok(StorageMode::OsKeyring));
        assert_eq!(decide_storage_mode(true, true), Ok(StorageMode::OsKeyring));
        assert!(matches!(
            decide_storage_mode(false, false),
            Err(VaultError::KeyringUnavailable(_))
        ));
        assert_eq!(
            decide_storage_mode(false, true),
            Ok(StorageMode::ExplicitUnencryptedOptIn)
        );
    }

    #[test]
    fn round_trip_runs_off_ui_thread_on_memory_store() {
        let handle = std::thread::spawn(|| {
            let store = Credentials::memory();
            run_round_trip(&store, VAULT_SERVICE, TEST_ACCOUNT, b"fake-test-token-0000")
        });
        let report = handle.join().unwrap().unwrap();
        assert!(!report.persistent);
        assert!(report.wrote);
        assert!(report.read_matched);
        assert!(report.deleted);
        assert!(report.absent_after_delete);
    }

    #[test]
    fn credential_debug_redacts_secret() {
        let store = Credentials::memory();
        store
            .write_account(VAULT_SERVICE, TEST_ACCOUNT, b"super-secret-fake-value")
            .unwrap();
        let cred = store
            .read_account(VAULT_SERVICE, TEST_ACCOUNT)
            .unwrap()
            .unwrap();
        let dbg = format!("{cred:?}");
        assert!(!dbg.contains("super-secret-fake-value"));
        assert!(dbg.contains("<redacted>"));
        store.delete_account(VAULT_SERVICE, TEST_ACCOUNT).unwrap();
    }
}
