//! Render the first-run pilot packet summary.
//!
//! `ripr pilot` joins existing repo-exposure and agent packet artifacts with
//! one small operator summary. For preview-language first-use paths, it may
//! project already-supported diff findings into the summary while keeping the
//! output advisory and source-edit-free.

mod commands;
mod current_change;
mod language_routes;
mod ranking;
mod render;
mod types;

pub(crate) use commands::offers_unreached_start;
pub(crate) use current_change::{ChangeSeams, PilotCurrentChange, PilotScopeLimitation};
pub(crate) use language_routes::{
    CheckBlocker, PilotLanguageRoute, PilotLanguageRoutes, RUST_EXCLUDED_GUIDANCE, RustNotAnalyzed,
};
pub(crate) use ranking::top_actionable_seams;
pub(crate) use render::{
    PilotSummaries, render_pilot_summaries, render_pilot_timeout_summary_json,
    render_pilot_timeout_summary_md, render_pilot_timeout_terminal,
};
#[cfg(test)]
pub(crate) use render::{
    render_pilot_human_summaries, render_pilot_human_summaries_with_premise,
    render_pilot_summary_json, render_pilot_summary_md, render_pilot_terminal,
};
pub(crate) use types::{
    PILOT_SUMMARY_SCHEMA_VERSION, PilotArtifacts, PilotPythonFirstUse, PilotSummaryContext,
};

#[cfg(test)]
mod tests;
