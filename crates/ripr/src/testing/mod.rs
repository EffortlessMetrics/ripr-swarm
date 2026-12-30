//! Test-only shared helpers for the `ripr` unit-test suite.
//!
//! This module is compiled for `cargo test` targets only and never ships in
//! the library surface. Integration tests under `tests/` cannot see
//! `pub(crate)` items; their harness-local mirror lives in
//! `tests/common/fixture_git.rs` and keeps the same contract.

#[cfg(unix)]
pub(crate) mod access_denial;
pub(crate) mod command_id;
#[cfg(feature = "lang-rust")]
pub(crate) mod compiler_environment;
pub(crate) use command_id::fixture_command_id;
pub(crate) mod cwd_lock;
pub(crate) mod cwd_placeholder;
pub(crate) mod fixture_git;
pub(crate) mod fixture_workspace;
pub(crate) mod rebless;
pub(crate) mod scale;
pub(crate) mod stage_trace;
pub(crate) mod temp_suffix;
pub(crate) use temp_suffix::{checkout_temp_dir, fixture_temp_dir, unique_temp_suffix};
pub(crate) mod unwritable_output;
pub(crate) mod verify_fixture;
