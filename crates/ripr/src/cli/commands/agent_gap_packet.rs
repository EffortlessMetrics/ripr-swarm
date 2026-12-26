use std::path::Path;

pub(super) fn render_agent_packet_from_gap_ledger(
    root: &Path,
    gap_ledger: &Path,
    gap_id: &str,
) -> Result<String, String> {
    crate::app::agent_gap_packet::render_agent_packet_from_gap_ledger(root, gap_ledger, gap_id)
}

#[cfg(test)]
#[path = "agent_gap_packet_tests.rs"]
mod tests;
