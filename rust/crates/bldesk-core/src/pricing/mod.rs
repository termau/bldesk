//! Pricing, licences, plan radio labels, and create-server hostname helpers.
//!
//! No real prices, unit rates, licence fees, or tax rates are hardcoded here;
//! every monetary figure comes from the API data structures passed in.

pub mod create_hostname;
pub mod licences;
pub mod plan_radio_name;
pub mod server_pricing;

pub use create_hostname::*;
pub use licences::*;
pub use plan_radio_name::*;
pub use server_pricing::*;

#[cfg(test)]
mod tests;
