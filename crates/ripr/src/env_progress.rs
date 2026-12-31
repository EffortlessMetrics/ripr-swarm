//! Shared environment switches for stderr progress disclosure (#21570).
//!
//! Lives outside `cli` so analysis producers can honor `RIPR_QUIET` and the
//! check `--quiet` flag without importing CLI adapters.

use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const QUIET_ENV: &str = "RIPR_QUIET";

/// Covers the whole `ripr check` invocation (analysis worker, route passes).
static CHECK_VOLUNTARY_STDERR_SUPPRESSED: AtomicBool = AtomicBool::new(false);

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

/// Voluntary progress disclosure suppressed by `RIPR_QUIET`, check `--quiet`, or
/// an explicit check-scoped guard.
pub(crate) fn voluntary_progress_suppressed() -> bool {
    progress_suppressed_by_env() || CHECK_VOLUNTARY_STDERR_SUPPRESSED.load(Ordering::Relaxed)
}

/// Install voluntary stderr suppression for one check invocation.
pub(crate) struct CheckVoluntaryStderrGuard;

impl CheckVoluntaryStderrGuard {
    pub(crate) fn new(suppressed: bool) -> Self {
        CHECK_VOLUNTARY_STDERR_SUPPRESSED.store(suppressed, Ordering::Relaxed);
        Self
    }
}

impl Drop for CheckVoluntaryStderrGuard {
    fn drop(&mut self) {
        CHECK_VOLUNTARY_STDERR_SUPPRESSED.store(false, Ordering::Relaxed);
    }
}
