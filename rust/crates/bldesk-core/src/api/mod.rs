//! Typed OpenAPI client, error mapping, and HTTP transport (owned by `@core-api`).

pub mod client;
pub mod endpoints;
pub mod errors;
pub mod schema;

#[cfg(test)]
mod tests;

pub use client::{
    BinaryLaneClient, ClientPolicy, Clock, DEFAULT_BACKOFF_BASE, DEFAULT_BASE_URL,
    DEFAULT_MAX_GET_RETRIES, DEFAULT_MAX_RETRY_AFTER, DEFAULT_REQUEST_TIMEOUT, HttpMethod,
    MUTATION_COOLDOWN, RawRequest, RawResponse, SharedTransportState, SystemClock, Transport,
    UreqTransport,
};
pub use endpoints::{
    ACCEPTED_WITHOUT_ACTION, InvoicesPage, PaletteActionResult, PollActionOptions, SettledAction,
    action_failure_message, classify_action, describe_action_failure, read_queued_action,
};
pub use errors::{
    ApiError, NULL_BODY_STATUSES, PageResult, api_failure, clean_ipc_error, describe_api_error,
    fetch_all_pages, is_final_failure, is_final_status, is_null_body_status, parse_retry_after_ms,
    refuses_token,
};
pub use schema::*;
