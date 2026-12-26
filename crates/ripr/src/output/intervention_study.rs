//! Deterministic JSON and Markdown projections for a preregistered
//! intervention study (RIPR-SPEC-0216 / #4649).
//!
//! Projections are derived from one validated semantic object. This module
//! does not execute the study, grade attempts, or claim intervention value.

use sha2::{Digest, Sha256};

use crate::domain::{
    InterventionStudyError, RiprInterventionStudyV1, intervention_study_codes as codes,
};
use crate::output::json;

/// Compute the protocol digest over the canonical semantic payload.
pub(crate) fn protocol_digest(
    study: &RiprInterventionStudyV1,
) -> Result<String, InterventionStudyError> {
    let payload = study.canonical_protocol_payload();
    let bytes = serde_json::to_vec(&payload).map_err(|error| InterventionStudyError {
        code: codes::MALFORMED_IDENTITY,
        message: format!("failed to canonicalize protocol JSON: {error}"),
    })?;
    Ok(format!("sha256:{:x}", Sha256::digest(&bytes)))
}

/// Fill `protocol_digest` from the canonical payload.
pub(crate) fn seal(
    mut study: RiprInterventionStudyV1,
) -> Result<RiprInterventionStudyV1, InterventionStudyError> {
    study.protocol_digest = protocol_digest(&study)?;
    study.validate()?;
    Ok(study)
}

/// Parse, validate study laws, and require the digest to match the object.
pub(crate) fn parse_study_json(
    text: &str,
) -> Result<RiprInterventionStudyV1, InterventionStudyError> {
    let study: RiprInterventionStudyV1 =
        serde_json::from_str(text).map_err(|error| InterventionStudyError {
            code: codes::UNSUPPORTED_SCHEMA,
            message: format!("intervention study JSON did not parse: {error}"),
        })?;
    study.validate()?;
    let expected = protocol_digest(&study)?;
    if study.protocol_digest != expected {
        return Err(InterventionStudyError {
            code: codes::PROTOCOL_DIGEST_MISMATCH,
            message: format!(
                "protocol_digest {} does not match canonical payload {expected}",
                study.protocol_digest
            ),
        });
    }
    Ok(study)
}

/// Render the sealed protocol as pretty JSON with a trailing newline.
pub(crate) fn render_study_json(
    study: &RiprInterventionStudyV1,
) -> Result<String, InterventionStudyError> {
    require_sealed(study, "JSON")?;
    json::render_pretty_with_newline(study, "intervention study").map_err(|error| {
        InterventionStudyError {
            code: codes::MALFORMED_IDENTITY,
            message: error,
        }
    })
}

/// Validate study laws and require the stored digest to match the payload,
/// so every projection shares one sealed-object boundary.
fn require_sealed(
    study: &RiprInterventionStudyV1,
    projection: &str,
) -> Result<(), InterventionStudyError> {
    study.validate()?;
    let expected = protocol_digest(study)?;
    if study.protocol_digest != expected {
        return Err(InterventionStudyError {
            code: codes::PROTOCOL_DIGEST_MISMATCH,
            message: format!("protocol must be sealed before {projection} projection"),
        });
    }
    Ok(())
}

/// Render the sealed protocol as bounded Markdown.
pub(crate) fn render_study_markdown(
    study: &RiprInterventionStudyV1,
) -> Result<String, InterventionStudyError> {
    require_sealed(study, "Markdown")?;
    let mut markdown = String::new();
    markdown.push_str("# RIPR intervention study preregistration\n\n");
    markdown.push_str(&format!("- schema: `{}`\n", study.schema_version));
    markdown.push_str(&format!("- kind: `{}`\n", study.kind));
    markdown.push_str(&format!(
        "- implementation_state: `{}`\n",
        study.implementation_state
    ));
    markdown.push_str(&format!("- study_id: `{}`\n", study.study_id));
    markdown.push_str(&format!(
        "- protocol_version: `{}`\n",
        study.protocol_version
    ));
    markdown.push_str(&format!("- protocol_digest: `{}`\n", study.protocol_digest));
    markdown.push_str(&format!("- parent_issue: {}\n", study.parent_issue));
    markdown.push_str(&format!("- sequence: `{}`\n", study.sequence));
    markdown.push_str(&format!(
        "- task_series: `{}`\n",
        study.task_series.task_series_id
    ));
    markdown.push_str(&format!(
        "- repository: `{}` @ `{}`\n",
        study.repository.repository_id, study.repository.analyzed_head_sha
    ));
    markdown.push_str("\n## Conditions\n\n");
    for condition in &study.conditions {
        markdown.push_str(&format!(
            "- `{}`: {}\n",
            condition.condition_id.as_str(),
            condition.description
        ));
    }
    markdown.push_str("\n## Assignment\n\n");
    markdown.push_str(
        "- freeze: before first outcome or grader signal; assignment cannot change afterward\n",
    );
    for pair in &study.assignment.pairs {
        markdown.push_str(&format!(
            "- `{}` task `{}` order `{}` then `{}`\n",
            pair.pair_id,
            pair.task_id,
            pair.first_condition.as_str(),
            pair.second_condition.as_str()
        ));
    }
    markdown.push_str("\n## Shared budget\n\n");
    markdown.push_str(&format!("- model: `{}`\n", study.shared_budget.model_id));
    markdown.push_str(&format!(
        "- operator: `{}`\n",
        study.shared_budget.operator_profile
    ));
    markdown.push_str(&format!(
        "- runtime: `{}`\n",
        study.shared_budget.runtime_id
    ));
    markdown.push_str(&format!(
        "- tools: `{}`\n",
        study.shared_budget.tool_ids.join("`, `")
    ));
    markdown.push_str(&format!(
        "- wall_clock_ms: {}\n",
        study.shared_budget.wall_clock_ms
    ));
    markdown.push_str(&format!(
        "- token_budget: {}\n",
        study.shared_budget.token_budget
    ));
    markdown.push_str(&format!(
        "- retry_limit: {}\n",
        study.shared_budget.retry_limit
    ));
    markdown.push_str("\n## RIPR-assisted evidence surface\n\n");
    push_list(
        &mut markdown,
        "receipts",
        &study
            .intervention_surface
            .ripr_assisted
            .allowed_ripr_receipts,
    );
    push_list(
        &mut markdown,
        "views",
        &study.intervention_surface.ripr_assisted.allowed_ripr_views,
    );
    push_list(
        &mut markdown,
        "commands",
        &study
            .intervention_surface
            .ripr_assisted
            .allowed_ripr_commands,
    );
    markdown.push_str("\nControl receives none of those RIPR outputs.\n");
    markdown.push_str("\n## Outcome axes\n\n");
    markdown.push_str("Axes are independently observable and non-compensating.\n\n");
    for axis in &study.outcome_axes {
        markdown.push_str(&format!("- `{}`: {}\n", axis.axis_id, axis.description));
    }
    markdown.push_str("\n## Adjudication\n\n");
    markdown.push_str(&format!(
        "- graders: `{}`\n",
        study.adjudication.grader_identities.join("`, `")
    ));
    markdown.push_str(&format!(
        "- rubric: `{}` version `{}`\n",
        study.adjudication.rubric_id, study.adjudication.rubric_version
    ));
    markdown.push_str("- condition identity is withheld from graders\n");
    markdown.push_str("\n## Stopping and claim ceiling\n\n");
    markdown.push_str(&format!(
        "- fixed sample of {} matched pairs\n",
        study.stopping_rule.planned_pair_count
    ));
    markdown.push_str("- stopping does not depend on a favorable interim estimate\n");
    markdown.push_str(
        "- conclusions are bounded to this task series, model/operator profile, and intervention form\n",
    );
    markdown.push_str("- a valid preregistration does not prove intervention value\n");
    markdown.push_str("\n## Non-claims\n\n");
    for claim in &study.non_claims {
        markdown.push_str(&format!("- `{claim}`\n"));
    }
    Ok(markdown)
}

fn push_list(markdown: &mut String, label: &str, values: &[String]) {
    markdown.push_str(&format!("- {label}:"));
    if values.is_empty() {
        markdown.push_str(" (none)\n");
        return;
    }
    markdown.push('\n');
    for value in values {
        markdown.push_str(&format!("  - `{value}`\n"));
    }
}

#[cfg(test)]
mod tests;
