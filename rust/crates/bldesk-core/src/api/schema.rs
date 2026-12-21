//! Typed API schemas generated from `openapi.json`, plus the documented
//! accepted exception (`UnpublishedActionBody::EnableRescueMode`) and
//! read-only `DiagnosticAction` enum.
//!
//! # Compile-time safety (`AGENTS.md` "Typed bodies")
//!
//! Misspelled fields on `ServerActionBody` fail to compile:
//! ```compile_fail
//! use bldesk_core::api::schema::ServerActionBody;
//! let _bad = ServerActionBody::ChangePartner { partner_id: Some(12) };
//! ```
//!
//! Misspelled disk size field fails to compile:
//! ```compile_fail
//! use bldesk_core::api::schema::ServerActionBody;
//! let _bad = ServerActionBody::AddDisk { size: 20, description: None };
//! ```
//!
//! Missing required field on `Rename` fails to compile:
//! ```compile_fail
//! use bldesk_core::api::schema::ServerActionBody;
//! let _bad = ServerActionBody::Rename {};
//! ```
//!
//! `enable_rescue_mode` is NOT a `ServerActionBody` variant (it lives in
//! [`UnpublishedActionBody`]):
//! ```compile_fail
//! use bldesk_core::api::schema::ServerActionBody;
//! let _bad = ServerActionBody::EnableRescueMode;
//! ```
//!
//! Misspelled field on a firewall rule request (`FwRuleRequest`) fails to compile:
//! ```compile_fail
//! use bldesk_core::api::schema::{
//!     AdvancedFirewallRuleAction, AdvancedFirewallRuleProtocol, FwRuleRequest,
//! };
//! let _bad = FwRuleRequest {
//!     source_address: vec!["0.0.0.0/0".into()],
//!     destination_addresses: vec!["0.0.0.0/0".into()],
//!     destination_ports: None,
//!     protocol: AdvancedFirewallRuleProtocol::Tcp,
//!     action: AdvancedFirewallRuleAction::Accept,
//!     description: None,
//! };
//! ```

#![allow(missing_docs, clippy::doc_markdown)]

include!(concat!(env!("OUT_DIR"), "/openapi_gen.rs"));

/// The one server action BLDesk sends that BinaryLane's public OpenAPI reference does not list.
///
/// Recorded exception per `AGENTS.md` ("Accepted exceptions", #129 — maintainer decision
/// on 2 October 2026). Kept as a dedicated enum rather than loosening [`ServerActionBody`].
/// Confirmations for this action must include the unpublished-action warning note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum UnpublishedActionBody {
    /// Boot into Rescue Mode (not documented in `openapi.json`; AGENTS.md #129).
    #[serde(rename = "enable_rescue_mode")]
    EnableRescueMode,
}

impl UnpublishedActionBody {
    /// The exact wire `type` discriminator for this unpublished action.
    pub fn action_type(&self) -> &'static str {
        match self {
            Self::EnableRescueMode => "enable_rescue_mode",
        }
    }
}

/// Everything the action submission API accepts: the OpenAPI spec's [`ServerActionBody`]
/// plus the single documented [`UnpublishedActionBody`] exception.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
pub enum SubmittableActionBody {
    /// A server action defined in `openapi.json`.
    Spec(ServerActionBody),
    /// The single accepted unpublished exception (`enable_rescue_mode`, AGENTS.md #129).
    Unpublished(UnpublishedActionBody),
}

impl SubmittableActionBody {
    /// The exact wire `type` discriminator for this action.
    pub fn action_type(&self) -> &'static str {
        match self {
            Self::Spec(body) => body.action_type(),
            Self::Unpublished(body) => body.action_type(),
        }
    }
}

impl From<ServerActionBody> for SubmittableActionBody {
    fn from(value: ServerActionBody) -> Self {
        Self::Spec(value)
    }
}

impl From<UnpublishedActionBody> for SubmittableActionBody {
    fn from(value: UnpublishedActionBody) -> Self {
        Self::Unpublished(value)
    }
}

/// Read-only diagnostic actions that change nothing on a server and therefore
/// do not require a [`crate::confirm::ConfirmedMutationToken`].
///
/// Matches `AGENTS.md` ("Diagnostics (ping, uptime, is_running) do not confirm.").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum DiagnosticAction {
    /// Test network reachability to the server (`ping`).
    #[serde(rename = "ping")]
    Ping,
    /// Check whether the server is responding (`is_running`).
    #[serde(rename = "is_running")]
    IsRunning,
    /// Read the server's reported uptime (`uptime`).
    #[serde(rename = "uptime")]
    Uptime,
}

impl DiagnosticAction {
    /// The exact wire `type` discriminator for this diagnostic.
    pub fn action_type(&self) -> &'static str {
        match self {
            Self::Ping => "ping",
            Self::IsRunning => "is_running",
            Self::Uptime => "uptime",
        }
    }

    /// Convert to the corresponding OpenAPI [`ServerActionBody`] variant.
    pub fn into_body(self) -> ServerActionBody {
        match self {
            Self::Ping => ServerActionBody::Ping,
            Self::IsRunning => ServerActionBody::IsRunning,
            Self::Uptime => ServerActionBody::Uptime,
        }
    }
}

/// Query parameters for `GET /v2/sizes`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SizesFilter {
    /// Filter stock availability for a specific operating system image ID or slug.
    pub image: Option<String>,
    /// Narrow to sizes a specific server can resize to.
    pub server_id: Option<i64>,
}

/// Query parameters for `GET /v2/samplesets/{server_id}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleSetsQuery {
    /// Aggregation interval (defaults to `five-minute`).
    pub data_interval: DataInterval,
    /// Optional RFC 3339 start timestamp.
    pub start: Option<String>,
    /// Optional RFC 3339 end timestamp.
    pub end: Option<String>,
}

impl Default for SampleSetsQuery {
    fn default() -> Self {
        Self {
            data_interval: DataInterval::FiveMinute,
            start: None,
            end: None,
        }
    }
}

/// Parameters for `take_backup`, matching BLDesk's `TakeBackupParams`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakeBackupParams {
    /// Optional label for the new backup.
    pub label: Option<String>,
    /// Slot type (`daily`, `weekly`, `monthly`, or `temporary`).
    pub backup_type: Option<BackupSlot>,
    /// Replacement strategy (`none`, `specified`, `oldest`, `newest`).
    pub replacement_strategy: Option<BackupReplacementStrategy>,
    /// Specific backup ID to replace (when strategy is `specified`).
    pub backup_id_to_replace: Option<i64>,
}
