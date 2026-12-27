//! Shared environment switches for stderr progress disclosure (#21570).
//!
//! Lives outside `cli` so analysis producers can honor `RIPR_QUIET` without
//! importing CLI adapters.

pub(crate) const QUIET_ENV: &str = "RIPR_QUIET";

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
