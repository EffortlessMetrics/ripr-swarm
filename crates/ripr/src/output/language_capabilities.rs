//! Renderers for `ripr capabilities`.
//!
//! Projects the closed table in `domain::language_capability` and the
//! compile-time adapter availability. Availability and semantic support are
//! separate fields on purpose: a compiled adapter does not raise a cell, and a
//! cell does not imply the adapter is compiled or enabled.

use crate::domain::LanguageId;
use ripr_contract::domain::language_capability::{
    CAPABILITY_CELLS, COMMON_NON_CLAIMS, CapabilityCell, LANGUAGE_CAPABILITIES_SCHEMA_VERSION,
    SupportState, cell_id, in_published_registry, render_registry_block, semantic_digest,
};
use serde_json::{Value, json};

const CLAIM_BOUNDARY: &str = "Static capability registry for this ripr build. It states what each language, framework and mode can establish and where it must widen or stop; it does not prove an adapter's output is correct, does not report whether a language is enabled for a repository (see `ripr doctor`), and does not promote any support tier.";

fn selected(language: Option<LanguageId>) -> Vec<&'static CapabilityCell> {
    CAPABILITY_CELLS
        .iter()
        .filter(|cell| language.is_none_or(|wanted| cell.language == wanted))
        .collect()
}

fn language_status(language: LanguageId) -> &'static str {
    match language {
        LanguageId::Rust => "stable",
        LanguageId::TypeScript
        | LanguageId::JavaScript
        | LanguageId::Python
        | LanguageId::Perl
        | LanguageId::Julia => "preview",
    }
}

pub(crate) fn render_json(language: Option<LanguageId>) -> String {
    let cells = selected(language);
    let languages: Vec<Value> = LanguageId::ALL
        .into_iter()
        .filter(|candidate| in_published_registry(*candidate))
        .filter(|candidate| language.is_none_or(|wanted| wanted == *candidate))
        .map(|candidate| {
            json!({
                "language": candidate.as_str(),
                "language_status": language_status(candidate),
                "adapter_compiled": candidate.is_available(),
                "required_feature": candidate.required_feature(),
            })
        })
        .collect();
    let rows: Vec<Value> = cells
        .iter()
        .map(|cell| {
            json!({
                "id": cell_id(cell),
                "language": cell.language.as_str(),
                "framework": cell.framework,
                "mode": cell.mode.as_str(),
                "family": cell.family.as_str(),
                "state": cell.state.as_str(),
                "tier_ceiling": cell.tier_ceiling.as_str(),
                "limit": cell.limit,
                "proof_refs": cell.proof_refs,
            })
        })
        .collect();
    let vocabulary: Vec<&str> = SupportState::ALL.iter().map(|s| s.as_str()).collect();
    let document = json!({
        "schema_version": LANGUAGE_CAPABILITIES_SCHEMA_VERSION,
        "kind": "ripr_language_capabilities",
        "semantic_digest": semantic_digest(CAPABILITY_CELLS),
        "availability_note": "adapter_compiled is build availability only; it neither implies nor limits a cell's state",
        "filtered_by": language.map(|wanted| json!({"language": wanted.as_str()})),
        "digest_scope": "whole_table",
        "languages": languages,
        "support_state_vocabulary": vocabulary,
        "absent_cell_meaning": "not_proven",
        "cells": rows,
        "non_claims": COMMON_NON_CLAIMS,
        "claim_boundary": CLAIM_BOUNDARY,
    });
    let mut text = serde_json::to_string_pretty(&document).unwrap_or_else(|_| "{}".to_string());
    text.push('\n');
    text
}

/// The generated `docs/status/SUPPORT_TIERS.md` registry block (markers
/// included, trailing newline added), from the one renderer in the domain.
/// Whole table only; `cargo xtask capability-docs` consumes this.
pub(crate) fn render_markdown() -> String {
    let mut text = render_registry_block(CAPABILITY_CELLS);
    text.push('\n');
    text
}

/// One plain sentence per language for the default screen (#10696). The cell
/// rows, state names and spec references stay in `--json` and `--markdown`,
/// which are the machine and registry forms of the same table.
fn plain_summary(language: LanguageId) -> &'static str {
    match language {
        LanguageId::Rust => {
            "finds changed code your tests may not catch, from a diff or the whole repo, and can point at one focused test to add for each gap."
        }
        LanguageId::Python => {
            "finds test gaps in changed code for pytest and unittest and points at where to add a test. It does not write tests."
        }
        LanguageId::TypeScript | LanguageId::JavaScript => {
            "finds test gaps in changed code from the diff. Results are advisory, and it does not write tests."
        }
        LanguageId::Perl => {
            "not supported yet: it needs a special ripr build and a Perl facts exporter, and default builds only report that Perl files changed."
        }
        // Not rendered while the 0.1 registry excludes Julia.
        LanguageId::Julia => {
            "opt-in preview, diff mode only: it needs a ripr build with Cargo feature lang-julia and `julia` in ripr.toml."
        }
    }
}

pub(crate) fn render_human(language: Option<LanguageId>) -> String {
    let mut out = String::from("ripr language support\n\n");
    for candidate in LanguageId::ALL
        .into_iter()
        .filter(|candidate| in_published_registry(*candidate))
    {
        if language.is_some_and(|wanted| wanted != candidate) {
            continue;
        }
        let build_note = if candidate.is_available() {
            ""
        } else {
            "; not in this build"
        };
        out.push_str(&format!(
            "{} ({}{build_note}): {}\n",
            candidate.display_name(),
            language_status(candidate),
            plain_summary(candidate)
        ));
    }
    out.push_str(
        "\nripr reads code; it does not run your tests, and a finding is not a measured result.\nFor every language, mode and limit, use --json (or --markdown for the support table).\n",
    );
    out
}

#[cfg(test)]
mod tests;
