use crate::analysis::owner_opt_out::OwnerOptOut;
use crate::domain::{Finding, MissingDiscriminatorFact, ValueFact, context_packet::ContextPacket};
use std::path::Path;

use super::{array_field, escape, field, float_field, number_field};
use crate::config::RiprConfig;
use crate::output::json::report::{flow_sink_json, related_test_json, stop_reason_values};
use crate::output::next_step::structured_next_step;
use crate::output::preview_actionability::projected_preview_actionability_missing;

// Keep the registered packet version literal in this renderer path so the
// output-contract check can verify the JSON surface while the DTO owns values.
// 1.1 (#8743): the packet now carries the finding's `classification`,
// `severity`, and `confidence`, mirroring the `ripr check --json` finding
// shape so packet consumers can state the verdict without a second command.
// Additive within 1.1 (#10516): each `missing_discriminators` entry carries
// `flow_sink` (`{kind,text,line}` or null), the field and shape the check
// finding's entries carry.
pub(crate) const CONTEXT_PACKET_VERSION_CONTRACT: &str = "1.1";

pub fn render_context_packet(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    root: &Path,
) -> String {
    render_context_packet_with_explain_command(finding, max_related_tests, config, None, root)
}

/// Render the packet with the witness's `explain_command` replaced by one
/// that replays the caller's input identity (#3952). The domain witness only
/// knows the finding, so its command drops `--base`, `--diff` and `--from`,
/// and `ripr explain` would then re-analyze a different diff than the one
/// that produced the finding.
pub(crate) fn render_context_packet_with_explain_command(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    explain_command: Option<String>,
    root: &Path,
) -> String {
    render_selected_context_packet(
        finding,
        max_related_tests,
        config,
        explain_command,
        root,
        None,
    )
}

/// Render the packet for a selected finding together with the producer's
/// owner opt-out decision for it (#14133), taken from the same run's
/// `CheckOutput::owner_opt_outs` or the artifact's recorded copy. A withheld
/// finding keeps its probe, stages and evidence, adds the decision's reason
/// to `stop_reasons` and offers no `recommended_next_step`, as the agent
/// explanation's `stop=` record does. `None` renders the ordinary packet.
pub(crate) fn render_selected_context_packet(
    finding: &Finding,
    max_related_tests: usize,
    config: &RiprConfig,
    explain_command: Option<String>,
    root: &Path,
    owner_opt_out: Option<&OwnerOptOut>,
) -> String {
    let mut stop_reasons = stop_reason_values(finding);
    if let Some(opt_out) = owner_opt_out {
        let reason = opt_out.reason.as_str();
        if !stop_reasons.iter().any(|existing| existing == reason) {
            stop_reasons.push(reason.to_string());
        }
    }
    // Reconcile provisional preview-actionability messages before the DTO
    // adds packet-specific disclosures, including an absent headline.
    let mut packet = ContextPacket::from_finding_with_missing(
        finding,
        max_related_tests,
        stop_reasons,
        root,
        projected_preview_actionability_missing(finding),
    );
    // #8743: resolve severity through the caller's config so the packet
    // matches `ripr check --json` exactly, including user overrides. The
    // DTO's `from_finding` seed is the class profile default for callers
    // that hold no config.
    packet.severity = config
        .severity_for_file(&finding.probe.location.file)
        .for_exposure(&finding.class)
        .as_str();
    if let (Some(witness), Some(command)) = (packet.witness.as_mut(), explain_command) {
        witness.explain_command = command;
    }
    // Reconcile the next step so the context packet does not diverge from the
    // human/JSON/SARIF surfaces. See #2597: every renderer MUST call
    // structured_next_step.
    // A withheld finding has no repair route on any surface (#14133).
    let reconciled = if owner_opt_out.is_some() {
        String::new()
    } else {
        structured_next_step(finding)
    };
    packet.recommended_next_step = if reconciled.is_empty() {
        None
    } else {
        Some(reconciled)
    };
    render_context_packet_dto(&packet)
}

pub(crate) fn render_context_packet_dto(packet: &ContextPacket) -> String {
    let _context_packet_version_contract = CONTEXT_PACKET_VERSION_CONTRACT;
    let mut out = String::new();
    out.push_str("{\n");
    field(&mut out, 1, "version", packet.version, true);
    field(&mut out, 1, "tool", packet.tool, true);
    if let Some(canonical_gap_id) = &packet.canonical_gap_id {
        field(&mut out, 1, "canonical_gap_id", canonical_gap_id, true);
    }
    // Which revision owns the packet's source (#3281): agent consumers
    // must not treat non-candidate-current packets as edit targets.
    field(
        &mut out,
        1,
        "source_currentness",
        packet.source_currentness,
        true,
    );
    // #18014: the old-file line of a finding on removed code, as in check
    // JSON; `probe.line` stays the current-file position.
    if let Some(base_line) = packet.base_line {
        number_field(&mut out, 1, "base_line", base_line, true);
    }
    if let Some(base_file) = &packet.base_file {
        field(&mut out, 1, "base_file", base_file, true);
    }
    // #8743: the headline verdict facts, wire-identical to the `ripr check
    // --json` finding fields of the same names. Consumers must not have to
    // reverse-engineer the class from the underdetermined stage states.
    field(&mut out, 1, "classification", packet.classification, true);
    field(&mut out, 1, "severity", packet.severity, true);
    float_field(&mut out, 1, "confidence", packet.confidence, true);
    super::formatter::confidence_basis_fields(
        &mut out,
        1,
        &packet.confidence_basis,
        packet.confidence_why_capped.as_deref(),
    );
    out.push_str("  \"probe\": {\n");
    field(&mut out, 2, "id", &packet.probe.id, true);
    field(&mut out, 2, "family", &packet.probe.family, true);
    field(&mut out, 2, "delta", &packet.probe.delta, true);
    field(
        &mut out,
        2,
        "file",
        &crate::output::path::display_path_text(&packet.probe.file),
        true,
    );
    number_field(&mut out, 2, "line", packet.probe.line, true);
    if let Some(signature) = &packet.probe.owner_signature {
        field(&mut out, 2, "owner_signature", signature, true);
    }
    field(
        &mut out,
        2,
        "changed_expression",
        &packet.probe.changed_expression,
        false,
    );
    out.push_str("  },\n");
    out.push_str("  \"ripr\": {\n");
    field(&mut out, 2, "reach", &packet.ripr.reach, true);
    field(&mut out, 2, "infect", &packet.ripr.infect, true);
    field(&mut out, 2, "propagate", &packet.ripr.propagate, true);
    field(&mut out, 2, "observe", &packet.ripr.observe, true);
    field(
        &mut out,
        2,
        "discriminate",
        &packet.ripr.discriminate,
        false,
    );
    out.push_str("  },\n");
    let related_test_count = packet.related_tests.len();
    number_field(
        &mut out,
        1,
        "related_tests_total",
        packet.related_tests_total,
        true,
    );
    // An unrecognized token falls back to `static_unknown`, whose rows keep
    // generic miss wording.
    let packet_family = &crate::domain::ProbeFamily::from_wire(&packet.probe.family)
        .unwrap_or(crate::domain::ProbeFamily::StaticUnknown);
    out.push_str("  \"related_tests\": [\n");
    for (idx, test) in packet.related_tests.iter().enumerate() {
        related_test_json(&mut out, test, packet_family, 2);
        if idx + 1 != related_test_count {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("  ],\n");
    // The packet's values come from every matched related test, not just the
    // displayed window, so one finding can carry hundreds of unrelated
    // literals. Project the same bounded subset `ripr check --json` and SARIF
    // render, and disclose the pre-cap count when values were dropped.
    let rendered_values =
        crate::output::observed_values::bounded_observed_values(&packet.observed_values);
    value_array(&mut out, 1, "observed_values", &rendered_values);
    out.push_str(",\n");
    if let Some(total) =
        crate::output::observed_values::elided_observed_values_total(&packet.observed_values)
    {
        number_field(&mut out, 1, "observed_values_total", total, true);
    }
    discriminator_array(
        &mut out,
        1,
        "missing_discriminators",
        &packet.missing_discriminators,
    );
    out.push_str(",\n");
    match &packet.witness {
        Some(witness) => {
            out.push_str("  \"witness\": ");
            // Pretty-print the serde-owned DTO and re-indent it to the
            // packet's two-space base so the field nests like the
            // hand-rendered fields around it; the compact form used to
            // land as one long line in an otherwise expanded packet.
            match serde_json::to_string_pretty(witness) {
                Ok(pretty) => {
                    let mut lines = pretty.lines();
                    if let Some(first) = lines.next() {
                        out.push_str(first);
                        for line in lines {
                            out.push_str("\n  ");
                            out.push_str(line);
                        }
                    }
                }
                Err(_) => out.push_str("null"),
            }
            out.push_str(",\n");
        }
        None => out.push_str("  \"witness\": null,\n"),
    }
    array_field(&mut out, 1, "missing", &packet.missing, true);
    array_field(&mut out, 1, "stop_reasons", &packet.stop_reasons, true);
    field(
        &mut out,
        1,
        "recommended_next_step",
        packet.recommended_next_step.as_deref().unwrap_or(""),
        false,
    );
    out.push_str("}\n");
    out
}

fn value_array(out: &mut String, indent: usize, name: &str, values: &[&ValueFact]) {
    out.push_str(&format!("{}\"{name}\": [", "  ".repeat(indent)));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"value\":\"{}\",\"context\":\"{}\",\"line\":{}}}",
            escape(&value.value),
            value.context.as_str(),
            value.line
        ));
    }
    out.push(']');
}

fn discriminator_array(
    out: &mut String,
    indent: usize,
    name: &str,
    values: &[MissingDiscriminatorFact],
) {
    out.push_str(&format!("{}\"{name}\": [", "  ".repeat(indent)));
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!(
            "{{\"value\":\"{}\",\"reason\":\"{}\",\"flow_sink\":",
            escape(&value.value),
            escape(&value.reason)
        ));
        match &value.flow_sink {
            Some(sink) => flow_sink_json(out, sink),
            None => out.push_str("null"),
        }
        out.push('}');
    }
    out.push(']');
}

#[cfg(test)]
mod tests;
