//! Shared environment switches for stderr progress disclosure (#21570).
//!
//! Lives outside `cli` so analysis producers can honor `RIPR_QUIET` and the
//! check `--quiet` flag without importing CLI adapters.

use std::cell::Cell;

pub(crate) const QUIET_ENV: &str = "RIPR_QUIET";

thread_local! {
    static CLI_QUIET_STDERR: Cell<bool> = const { Cell::new(false) };
}

fn env_switch_on(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        let trimmed = raw.trim();
        !(trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("false"))
    })
}

pub(crate) fn quiet_env_value(value: Option<&str>) -> bool {
    env_switch_on(value)
}

/// True when `RIPR_QUIET` suppresses voluntary stderr status not tied to errors.
pub(crate) fn progress_suppressed_by_env() -> bool {
    quiet_env_value(std::env::var(QUIET_ENV).ok().as_deref())
}

/// True when the check `--quiet` flag suppresses voluntary stderr on this thread.
pub(crate) fn progress_suppressed_by_cli_flag() -> bool {
    CLI_QUIET_STDERR.with(|flag| flag.get())
}

/// Voluntary progress disclosure suppressed by `RIPR_QUIET` or `--quiet`.
pub(crate) fn voluntary_progress_suppressed() -> bool {
    progress_suppressed_by_env() || progress_suppressed_by_cli_flag()
}

/// Install check `--quiet` for the lifetime of the returned guard.
pub(crate) struct CliQuietGuard;

impl CliQuietGuard {
    pub(crate) fn new(quiet: bool) -> Self {
        CLI_QUIET_STDERR.with(|flag| flag.set(quiet));
        Self
    }
}

impl Drop for CliQuietGuard {
    fn drop(&mut self) {
        CLI_QUIET_STDERR.with(|flag| flag.set(false));
    }
}
