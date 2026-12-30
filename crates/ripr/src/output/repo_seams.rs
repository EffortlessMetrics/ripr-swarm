//! Render the repo seam inventory as JSON or Markdown.
//!
//! Schema is documented in `docs/OUTPUT_SCHEMA.md` under
//! `repo-seams.json`. Bumping the JSON shape requires bumping
//! `REPO_SEAMS_SCHEMA_VERSION` and updating that doc and the gold fixtures
//! in lockstep.
//!
//! Producer-generated JSON artifacts carry the same additive top-level
//! `artifact` identity envelope `repo-exposure-json` binds (#6609, ADR 0019
//! shared projection). Additive identity members keep the schema version at
//! `REPO_SEAMS_SCHEMA_VERSION`, per the #2203 repo-exposure and #5474
//! gate-subject precedents.

use crate::agent::artifact::{
    CONTENT_SHA256_PLACEHOLDER, RepoExposureArtifactContext, Sha256Writer,
    repo_seams_artifact_metadata,
};
use crate::analysis::owner_opt_out::RepoOwnerOptOuts;
use crate::analysis::{RepoSeam, RequiredDiscriminator};
use crate::output::json::escape as json_escape;
use crate::output::markdown::table_code_span;
use crate::output::repo_exposure::{repo_owner_opt_outs_json, repo_owner_opt_outs_md};

pub(crate) const REPO_SEAMS_SCHEMA_VERSION: &str = "0.3";

/// The `repo-seams-json` refusal (#14499): the inventory's own envelope with
/// `run_status: "refused"`, the typed limitation and an empty `seams`
/// array. It carries no `artifact` identity: a refused run has no snapshot
/// a consumer could bind to.
pub(crate) fn render_refusal_json(notice: &crate::core_error::RefusalNotice) -> String {
    format!(
        "{{\n  \"schema_version\": \"{}\",\n  \"scope\": \"repo\",\n  \"run_status\": \"refused\",\n  \"limitations\": [\n    {{\n      \"category\": \"{}\",\n      \"repair_route\": \"{}\",\n      \"message\": \"{}\"\n    }}\n  ],\n  \"seams\": []\n}}\n",
        REPO_SEAMS_SCHEMA_VERSION,
        json_escape(notice.identity),
        json_escape(notice.repair_route),
        json_escape(&notice.message),
    )
}

/// Render a producer-owned repo seam inventory bound to its subject (#6609).
///
/// The `content_sha256` commitment covers the exact emitted bytes with the
/// digest field replaced by the fixed placeholder, so a consumer can verify
/// the artifact was not edited in flight: first pass hashes the document with
/// the placeholder envelope, second pass re-renders with the resulting digest.
#[cfg(test)]
pub(crate) fn render_repo_seams_json_with_context(
    seams: &[RepoSeam],
    context: &RepoExposureArtifactContext,
) -> Result<String, String> {
    render_repo_seams_json_with_owner_opt_outs(seams, RepoOwnerOptOuts::default(), context)
}

/// [`render_repo_seams_json_with_context`] for an inventory that already
/// withheld the seams of opted-out owners (#14139); the top-level
/// `owner_opt_outs` member renders only when any were withheld.
pub(crate) fn render_repo_seams_json_with_owner_opt_outs(
    seams: &[RepoSeam],
    owner_opt_outs: RepoOwnerOptOuts,
    context: &RepoExposureArtifactContext,
) -> Result<String, String> {
    use std::io::Write as _;

    let placeholder = repo_seams_artifact_metadata(context, CONTENT_SHA256_PLACEHOLDER)?;
    let hashed = render_repo_seams_json_document(seams, &owner_opt_outs, Some(&placeholder));
    let mut hasher = Sha256Writer::new();
    hasher
        .write_all(hashed.as_bytes())
        .map_err(|err| format!("hash repo seams JSON failed: {err}; this is a ripr bug, report it with the command you ran"))?;
    let content_sha256 = hasher.finish();
    let mut metadata = placeholder;
    metadata["content_sha256"] = serde_json::Value::String(content_sha256);
    Ok(render_repo_seams_json_document(
        seams,
        &owner_opt_outs,
        Some(&metadata),
    ))
}

fn render_repo_seams_json_document(
    seams: &[RepoSeam],
    owner_opt_outs: &RepoOwnerOptOuts,
    artifact: Option<&serde_json::Value>,
) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!(
        "  \"schema_version\": \"{}\",\n",
        REPO_SEAMS_SCHEMA_VERSION
    ));
    if let Some(artifact) = artifact {
        out.push_str(&format!("  \"artifact\": {artifact},\n"));
    }
    out.push_str("  \"scope\": \"repo\",\n");
    if let Some(disclosure) = repo_owner_opt_outs_json(owner_opt_outs) {
        out.push_str(&format!("  \"owner_opt_outs\": {disclosure},\n"));
    }
    out.push_str("  \"seams\": [");

    for (idx, seam) in seams.iter().enumerate() {
        if idx == 0 {
            out.push('\n');
        }
        push_seam_json(&mut out, seam);
        if idx + 1 != seams.len() {
            out.push_str(",\n");
        } else {
            out.push('\n');
        }
    }
    if !seams.is_empty() {
        out.push_str("  ");
    }
    out.push_str("]\n");
    out.push_str("}\n");
    out
}

fn push_seam_json(out: &mut String, seam: &RepoSeam) {
    out.push_str("    {\n");
    out.push_str(&format!(
        "      \"seam_id\": \"{}\",\n",
        json_escape(seam.id().as_str())
    ));
    out.push_str(&format!("      \"kind\": \"{}\",\n", seam.kind().as_str()));
    out.push_str(&format!(
        "      \"file\": \"{}\",\n",
        json_escape(&crate::output::path::display_source_path(seam.file()))
    ));
    out.push_str(&format!(
        "      \"line\": {},\n",
        seam.span()
            .map_or(seam.display_line(), |span| span.start_line)
    ));
    if let Some(span) = seam.span() {
        out.push_str(&format!("      \"column\": {},\n", span.start_column));
        out.push_str(&format!("      \"end_line\": {},\n", span.end_line));
        out.push_str(&format!("      \"end_column\": {},\n", span.end_column));
    }
    out.push_str(&format!(
        "      \"owner\": \"{}\",\n",
        json_escape(seam.owner())
    ));
    out.push_str(&format!(
        "      \"expression\": \"{}\",\n",
        json_escape(seam.expression())
    ));
    out.push_str("      \"required_discriminator\": {\n");
    out.push_str(&format!(
        "        \"kind\": \"{}\",\n",
        seam.required_discriminator().as_str()
    ));
    out.push_str(&format!(
        "        \"description\": \"{}\"\n",
        json_escape(discriminator_payload(seam.required_discriminator()))
    ));
    out.push_str("      },\n");
    out.push_str("      \"expected_sink\": {\n");
    out.push_str(&format!(
        "        \"kind\": \"{}\"\n",
        seam.expected_sink().as_str()
    ));
    out.push_str("      }\n");
    out.push_str("    }");
}

fn discriminator_payload(d: &RequiredDiscriminator) -> &str {
    match d {
        RequiredDiscriminator::BoundaryValue { description } => description,
        RequiredDiscriminator::ErrorVariant { variant } => variant,
        RequiredDiscriminator::ReturnValue { description } => description,
        RequiredDiscriminator::FieldValue { field } => field,
        RequiredDiscriminator::Effect { sink } => sink,
        RequiredDiscriminator::MatchArmTaken { arm } => arm,
        RequiredDiscriminator::CallSite { target } => target,
    }
}

#[cfg(test)]
pub(crate) fn render_repo_seams_md(seams: &[RepoSeam]) -> String {
    render_repo_seams_md_with_owner_opt_outs(seams, RepoOwnerOptOuts::default())
}

/// [`render_repo_seams_md`] for an inventory that already withheld the seams
/// of opted-out owners (#14139); one line under the total names how many.
pub(crate) fn render_repo_seams_md_with_owner_opt_outs(
    seams: &[RepoSeam],
    owner_opt_outs: RepoOwnerOptOuts,
) -> String {
    let mut out = String::new();
    out.push_str("# Repo Seam Inventory\n\n");
    out.push_str(&format!("Schema version: {}\n", REPO_SEAMS_SCHEMA_VERSION));
    out.push_str("Scope: repo\n");
    out.push_str(&format!("Total seams: {}\n", seams.len()));
    if let Some(line) = repo_owner_opt_outs_md(&owner_opt_outs) {
        out.push_str(&line);
    }
    out.push('\n');

    if seams.is_empty() {
        out.push_str(
            "No production seams currently inventoried. \
             Diff-scoped findings remain available via `ripr check`.\n",
        );
        return out;
    }

    out.push_str("| Seam ID | File | Line | Owner | Kind | Expected sink | Expression |\n");
    out.push_str("| --- | --- | --- | --- | --- | --- | --- |\n");
    for seam in seams {
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            table_code_span(seam.id().as_str()),
            table_code_span(&crate::output::path::display_source_path(seam.file())),
            seam.display_line(),
            table_code_span(seam.owner()),
            seam.kind().as_str(),
            seam.expected_sink().as_str(),
            table_code_span(seam.expression()),
        ));
    }

    out.push_str(
        "\nThis repo seam inventory does not classify test grip yet — \
        `analysis/repo-ripr-classification-v1` adds `SeamGripClass`. \
        Static-language constraints from RIPR-SPEC-0005 still apply.\n",
    );
    out
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod refusal_tests;
