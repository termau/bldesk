//! Confirmation gates and unforgeable mutation tokens (owned by `@core-domain-b`).

/// Proof that a mutating API action passed explicit confirmation (and History logging when requested).
#[derive(Debug)]
pub struct ConfirmedMutationToken(());

/// Proof that a Create Server request passed the Create Server review form.
#[derive(Debug)]
pub struct ReviewedCreateServer(());

/// Proof that a command palette batch passed target-list review.
#[derive(Debug)]
pub struct ReviewedPalettePlan(());
