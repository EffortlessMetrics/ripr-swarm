mod context_packet;
mod finding_alignment;
pub(crate) mod findings_priority;
mod formatter;
mod report;
mod terse;

pub(crate) use context_packet::CONTEXT_PACKET_VERSION_CONTRACT;
pub use context_packet::render_context_packet;
pub(crate) use context_packet::{
    render_context_packet_with_explain_command, render_selected_context_packet,
};
// Test-only since #5994: production surfaces render through
// `render_context_packet_with_explain_command`; the raw-DTO render is the
// parity oracle for the LSP packet tests.
#[cfg(test)]
pub(crate) use context_packet::render_context_packet_dto;
#[cfg(test)]
pub(crate) use report::FindingsBudgetSource;
pub use report::render;
pub(crate) use report::typescript_repair_packet_value;
pub(crate) use report::{
    CHECK_FINDINGS_BYTES_ENV, FINDINGS_BOUND_RUN_STATUS, check_findings_byte_budget,
    render_with_config,
};
#[cfg(test)]
pub(crate) use terse::restore_terse_row_tables;
pub(crate) use terse::{render_terse, restore_terse_document};

pub(crate) use formatter::{array_field, escape, escape_into, field, float_field, number_field};

/// Renders a serializable JSON value with the repository's pretty-printing
/// convention and a consistent contextual error message.
pub(crate) fn render_pretty<T>(value: &T, context: &str) -> Result<String, String>
where
    T: serde::Serialize + ?Sized,
{
    serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to render {context} JSON: {err}"))
}

/// Renders pretty JSON and appends the trailing newline expected by artifact
/// writers that are consumed as line-oriented files.
pub(crate) fn render_pretty_with_newline<T>(value: &T, context: &str) -> Result<String, String>
where
    T: serde::Serialize + ?Sized,
{
    render_pretty(value, context).map(|mut rendered| {
        rendered.push('\n');
        rendered
    })
}

#[cfg(test)]
mod tests;
