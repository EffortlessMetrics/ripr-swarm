//! Stale markers for the reads that keep answering from a retained snapshot
//! (#20781).
//!
//! `ripr.collectRepairPacket` refuses a snapshot that is not current. The
//! read-only routes still answer from it, because its findings remain useful,
//! so the answer itself has to say that it is older than the latest refresh.

use super::Backend;
use crate::lsp::lens::{LensViewIdentity, lens_view_identity};
use crate::lsp::state::{AnalysisHealth, AnalysisSnapshot};
use tower_lsp_server::ls_types::{CodeLens, LSPAny};

/// Leads the title of a lens whose snapshot outlived a failed refresh.
const STALE_LENS_PREFIX: &str = "stale · ";

/// The `stale` value of a read answered from a snapshot that is not current,
/// or `None` when it is current. `refresh_state` and `attempt_state` are the
/// repair packet's own values, so one check covers all routes.
fn stale_read_marker_for(health: &AnalysisHealth, refresh_debounced: bool) -> Option<LSPAny> {
    if health.allows_current_repairs() {
        return None;
    }
    let (refresh_state, _) = health.repair_block_guidance(refresh_debounced);
    let recovery = match refresh_state {
        // No committed attempt describes a snapshot, so there is nothing to
        // compare it with; the reads answer `no_snapshot` on their own.
        "no_snapshot" => return None,
        "in_flight" => {
            "A refresh is in progress and this answer is from before it; ask again shortly."
        }
        "terminal" => {
            "The latest refresh did not produce a result, so this answer is from an earlier one; read the cause with ripr.collectWorkspaceStatus, fix it, then run ripr.refresh."
        }
        _ => "This answer is from an earlier refresh; run ripr.refresh, then ask again.",
    };
    Some(serde_json::json!({
        "refresh_state": refresh_state,
        "attempt_state": health.state.as_str(),
        "recovery": recovery,
    }))
}

/// Adds `stale` to a context packet. A current packet stays byte-identical to
/// the one the CLI prints.
pub(super) fn mark_packet_stale(mut packet: LSPAny, stale: Option<LSPAny>) -> LSPAny {
    if let (Some(stale), Some(fields)) = (stale, packet.as_object_mut()) {
        fields.insert("stale".to_string(), stale);
    }
    packet
}

pub(super) fn mark_lenses_stale(lenses: &mut [CodeLens]) {
    for command in lenses.iter_mut().filter_map(|lens| lens.command.as_mut()) {
        command.title.insert_str(0, STALE_LENS_PREFIX);
    }
}

impl Backend {
    pub(super) fn stale_read_marker(&self) -> Option<LSPAny> {
        stale_read_marker_for(
            &self.analysis_health_for_currentness(),
            self.refresh.debounce_is_open(),
        )
    }

    /// Whether the lenses of `snapshot` carry the stale marker. Keyed on the
    /// snapshot, so the next commit clears it, and a retry that is still
    /// running does not blank it.
    pub(super) fn lenses_are_stale(&self, snapshot: &AnalysisSnapshot) -> bool {
        snapshot.refresh.snapshot_id.is_some()
            && self
                .stale_lens_snapshot
                .lock()
                .is_ok_and(|marked| *marked == snapshot.refresh.snapshot_id)
    }

    /// Key the retained snapshot's lenses as stale when a refresh settled
    /// without a published result (#20781, RIPR-SPEC-0100). Returns the stale
    /// lens view when the marker was recorded.
    pub(super) fn record_retained_lens_stale_marker(&self) -> Option<LensViewIdentity> {
        let health = self.analysis_health_for_currentness();
        if health.allows_current_repairs()
            || health
                .repair_block_guidance(self.refresh.debounce_is_open())
                .0
                != "terminal"
        {
            return None;
        }
        let (snapshot, _) = self.latest_pull_snapshot()?;
        if let Ok(mut marked) = self.stale_lens_snapshot.lock() {
            marked.clone_from(&snapshot.refresh.snapshot_id);
        }
        Some(lens_view_identity(&snapshot).into_stale())
    }

    /// Mark the retained snapshot's lenses stale once refreshing has settled
    /// without a result, and ask the client to fetch them again: an editor
    /// keeps a rendered lens until it is told to. Lenses are left alone while
    /// a refresh is queued or running, so they do not flicker on every save.
    pub(super) async fn mark_retained_lenses_stale(&self) {
        let Some(stale_identity) = self.record_retained_lens_stale_marker() else {
            return;
        };
        self.request_code_lens_refresh_if_view_changed(stale_identity)
            .await;
    }

    /// Best-effort `workspace/codeLens/refresh` after a terminal refresh end
    /// when the handler cannot await (`Drop`). Coalescing is skipped: a
    /// duplicate refresh is cheaper than leaving stale lenses on screen.
    pub(super) fn spawn_code_lens_refresh_if_armed(&self) {
        use std::sync::atomic::Ordering;
        if !self.code_lens_refresh_support_enabled()
            || !self.code_lens_refresh_armed.load(Ordering::SeqCst)
        {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let client = self.client.clone();
        runtime.spawn(async move {
            let _ = client.code_lens_refresh().await;
        });
    }

    #[cfg(test)]
    pub(super) fn retained_lens_stale_snapshot_id_for_test(&self) -> Option<String> {
        self.stale_lens_snapshot
            .lock()
            .ok()
            .and_then(|marked| marked.clone())
    }
}

#[cfg(test)]
mod tests;
