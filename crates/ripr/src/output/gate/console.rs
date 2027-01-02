//! What a completed gate run says on the console besides the report paths.
//!
//! A blocked run names its first gap in the exit message. A run that exits 0
//! printed only `Wrote ..` lines, so a waived gap, an advisory result and a
//! change nobody judged all looked like a clean pass in a CI log.

use super::model::GateDecisionReport;
use super::{is_preview_unlisted_warning, presentation::gate_decision_should_fail};

/// The lines after the report paths, each to be read after `ripr gate `.
/// The decision itself is left out for a failing run, whose exit message
/// states it.
pub(crate) fn gate_decision_console_lines(report: &GateDecisionReport) -> Vec<String> {
    let mut lines = Vec::new();
    if !gate_decision_should_fail(report) {
        lines.push(format!(
            "decision is {} ({} mode): {}",
            report.status,
            report.mode.as_str(),
            counts(report)
        ));
    }
    lines.extend(
        report
            .warnings
            .iter()
            .filter(|warning| is_preview_unlisted_warning(warning))
            .map(|warning| {
                format!(
                    "did not judge {}: without a gap ledger it reads Rust changes only. \
                     For findings there, run `ripr check` with the same `--base`",
                    preview_files(warning).unwrap_or("the changed preview-language files")
                )
            }),
    );
    lines
}

fn counts(report: &GateDecisionReport) -> String {
    let summary = &report.summary;
    if summary.evaluated == 0 {
        return "no gap was listed for it to judge".to_string();
    }
    let noun = if summary.evaluated == 1 {
        "gap"
    } else {
        "gaps"
    };
    let mut text = format!(
        "{} {noun} listed, {} blocking",
        summary.evaluated, summary.blocking
    );
    for (count, name) in [
        (summary.acknowledged, "acknowledged"),
        (summary.advisory, "advisory"),
        (summary.suppressed, "suppressed"),
        (summary.not_applicable, "not applicable"),
    ] {
        if count > 0 {
            text.push_str(&format!(", {count} {name}"));
        }
    }
    text
}

/// The files the producer listed in its warning.
fn preview_files(warning: &str) -> Option<&str> {
    let (_, rest) = warning.split_once("preview-language files (")?;
    let (files, _) = rest.split_once(") are not ")?;
    (!files.is_empty()).then_some(files)
}

#[cfg(test)]
mod tests;
