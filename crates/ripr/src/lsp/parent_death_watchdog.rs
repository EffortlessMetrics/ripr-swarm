//! Periodic parent-process liveness probe for the stdio LSP sidecar (#12575).
//!
//! In-band session ends (`exit`, stdin EOF) already fire [`SessionEnd`]. When
//! the launching client dies without closing stdio, nothing on the wire
//! signals teardown. On Unix, the kernel reparents the server and
//! [`parent_id`](std::os::unix::process::parent_id) changes; detecting that
//! drift runs the same session-end hook, waits briefly for the cancelled
//! analysis to stop, and exits the process.

use std::sync::Arc;
use std::time::Duration;

use super::analysis_thread::AnalysisThread;
use super::session_end::SessionEnd;

const DEFAULT_PROBE_MS: u64 = 250;

fn probe_interval() -> Duration {
    std::env::var("RIPR_LSP_PARENT_DEATH_PROBE_MS")
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_millis(DEFAULT_PROBE_MS))
}

/// Pure decision for the periodic probe (initial parent vs current lookup).
pub(super) fn parent_death_detected(initial: u32, current: Option<u32>) -> bool {
    match current {
        Some(current) if current == initial => false,
        Some(_) => true,
        None => false,
    }
}

#[cfg(unix)]
fn parent_process_id() -> Option<u32> {
    Some(std::os::unix::process::parent_id())
}

#[cfg(not(unix))]
fn parent_process_id() -> Option<u32> {
    // Windows: std and the reviewed safe Windows deps do not expose parent-PID
    // lookup without raw ProcessBasicInformation; out of scope until a safe
    // API is available (#12575).
    None
}

pub(super) fn initial_parent_process_id() -> Option<u32> {
    parent_process_id()
}

pub(super) fn spawn_parent_death_watchdog(
    session_end: SessionEnd,
    analysis_thread: Arc<AnalysisThread>,
    watched_parent: Option<u32>,
) {
    let Some(initial) = watched_parent else {
        return;
    };
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(probe_interval());
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            if parent_death_detected(initial, parent_process_id()) {
                session_end.signal();
                // Let the cancelled analysis stop its Git child (#20780).
                let _ =
                    tokio::task::spawn_blocking(move || analysis_thread.finish_cancelled_jobs())
                        .await;
                std::process::exit(0);
            }
        }
    });
}

#[cfg(test)]
mod tests;
