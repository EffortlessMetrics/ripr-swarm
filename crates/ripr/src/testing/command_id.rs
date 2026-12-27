//! Test helpers for [`crate::domain::CommandId`] fixtures.

use crate::domain::CommandId;

/// Parse when valid; otherwise store the literal for negative wire tests.
pub fn fixture_command_id(value: &str) -> CommandId {
    CommandId::parse(value).unwrap_or_else(|_| CommandId::from_stored(value.to_string()))
}
