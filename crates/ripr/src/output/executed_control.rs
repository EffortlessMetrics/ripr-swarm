//! Bounded JSON and Markdown projections for executed-control packets.
//!
//! Both projections derive from one [`ExecutedControlPacketV1`]. They do not
//! inspect live GitHub, enforce merge eligibility, or rewrite historical
//! execution as pass.

use crate::domain::{
    EXECUTED_CONTROL_PACKET_KIND, EXECUTED_CONTROL_SCHEMA_VERSION, ExecutedControlPacketV1,
    ObligationSatisfaction, ResultState,
};
use crate::output::json;

/// Canonical JSON for one packet. Obligation and result order is sorted first
/// so input/map order cannot change semantic identity. Invalid packets are
/// rejected; this projection does not emit an unvalidated pass claim.
pub(crate) fn render_packet_json(packet: &ExecutedControlPacketV1) -> Result<String, String> {
    let mut canonical = packet.clone();
    canonical.canonicalize();
    canonical.validate().map_err(|error| error.to_string())?;
    json::render_pretty_with_newline(&canonical, "executed-control packet")
}

/// Bounded human projection of the same packet object.
pub(crate) fn render_packet_markdown(packet: &ExecutedControlPacketV1) -> Result<String, String> {
    let mut canonical = packet.clone();
    canonical.canonicalize();
    let evaluation = canonical.validate().map_err(|error| error.to_string())?;
    Ok(render_validated_markdown(
        &canonical,
        &evaluation.satisfactions,
    ))
}

fn render_validated_markdown(
    packet: &ExecutedControlPacketV1,
    satisfactions: &[ObligationSatisfaction],
) -> String {
    let mut lines = Vec::new();
    lines.push("# Executed-control packet".to_string());
    lines.push(String::new());
    lines.push(format!(
        "Schema: `{EXECUTED_CONTROL_PACKET_KIND}` version `{EXECUTED_CONTROL_SCHEMA_VERSION}`"
    ));
    lines.push(format!("Source: `{}`", packet.source_identity));
    lines.push(String::new());
    lines.push(
        "This packet distinguishes executed discriminating controls from ordinary positive tests and review prose. It does not inspect live GitHub, enforce merge eligibility, or rewrite historical execution as pass.".to_string(),
    );
    lines.push(String::new());
    lines.push("## Obligations".to_string());
    lines.push(String::new());
    if packet.obligations.is_empty() {
        lines.push("No obligations declared.".to_string());
    } else {
        for obligation in &packet.obligations {
            let substitute = match &obligation.permitted_substitute {
                None => "none".to_string(),
                Some(value) => format!("`{}` via `{}`", value.substitute_id, value.instrument_id),
            };
            lines.push(format!(
                "- `{}` ({}; {}; expected `{}`; subject `{}` on `{}`; substitute {substitute})",
                obligation.obligation_id,
                obligation.requiredness.as_str(),
                obligation.control_class.as_str(),
                obligation.expected_discriminating_outcome.as_str(),
                obligation
                    .required_execution_subject
                    .command_or_instrument_id,
                obligation.required_execution_subject.required_head
            ));
        }
    }
    lines.push(String::new());
    lines.push("## Results".to_string());
    lines.push(String::new());
    if packet.results.is_empty() {
        lines.push("No results recorded.".to_string());
    } else {
        for result in &packet.results {
            let artifact = match &result.artifact {
                None => "no retained artifact".to_string(),
                Some(value) => format!("artifact `{}` `{}`", value.logical_id, value.digest),
            };
            let limitation = result
                .limitation
                .as_deref()
                .map(|text| format!("; limitation: {text}"))
                .unwrap_or_default();
            lines.push(format!(
                "- `{}`: state=`{}`; evidence=`{}`; observed=`{}`; head=`{}`; command=`{}`; {artifact}{limitation}",
                result.obligation_id,
                result.state.as_str(),
                result.offered_evidence_kind.as_str(),
                result.observed_outcome.as_str(),
                result.head,
                result.command_or_instrument_id
            ));
        }
    }
    lines.push(String::new());
    lines.push("## Satisfaction".to_string());
    lines.push(String::new());
    lines.push(
        "`passed` requires an executed discriminating control that exercised the named wrong implementation. Ordinary positive tests, review prose, and structural-discrimination arguments cannot satisfy an obligation. `not_run`, `not_proven`, `substituted`, and `instrument_failure` stay explicit; only a substitute declared on the obligation can satisfy in place of a pass.".to_string(),
    );
    lines.push(String::new());
    for row in satisfactions {
        let state = row.state.map(ResultState::as_str).unwrap_or("absent");
        let verdict = if row.satisfies {
            "satisfies"
        } else {
            "does_not_satisfy"
        };
        lines.push(format!(
            "- `{}` ({}) {verdict}; recorded state=`{state}`",
            row.obligation_id,
            row.requiredness.as_str()
        ));
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests;
