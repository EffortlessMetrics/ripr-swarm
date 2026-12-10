//! Structured staged-evidence rows (RIPR-SPEC-0429).
//!
//! The staged evidence chain — reach, infection, propagation, observation,
//! discrimination — has always had one producer: the finding's `ripr`
//! stages. The human Evidence block renders it as prose, `--format json`
//! carried the states under `ripr` and the same chain again as English
//! sentences in `evidence_path`, and the agent format carried no stages at
//! all. A script that wanted "which stage is capped" had to parse sentences.
//! This module is the one shared row-form projection both machine surfaces
//! consume:
//!
//! - `check --format json` (and its `json-compact` minification) emits
//!   `evidence_stages`: one row per stage carrying `stage`, `state`,
//!   `confidence`, and the capping basis entries the finding's
//!   `confidence_basis` names for that stage (where applicable).
//!   `json-terse` omits the array when it is exactly the five basis-free rows
//!   the `ripr` stages yield and lists it in `dropped_aliases` (#14005).
//! - `--format agent` / `ripr explain --format agent` emit one compact
//!   `stages=` row after each finding record.
//!
//! It is a pure projection: no classification, ranking or decision lives
//! here. Absence is honest — rows the finding's basis does not name carry no
//! `basis` field. No row carries test or assertion references: no producer
//! records which assertion established a stage, and the general
//! `related_tests` decision-set role is not stage provenance (#13453 owns the
//! producer-backed attribution that would let a row claim one).

use crate::domain::Finding;

/// One machine-readable staged-evidence row (RIPR-SPEC-0429). `stage` uses
/// the `ripr` object's own keys, so a consumer joins rows to the typed stage
/// objects by the same token. `basis` is present only when the finding's
/// `confidence_basis` names this stage.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StageRow {
    pub stage: &'static str,
    pub state: &'static str,
    pub confidence: &'static str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub basis: Vec<StageBasisEntry>,
}

/// One capping reason a stage row claims, in the shared `{code, summary}`
/// shape the finding-level `confidence_basis` list already uses (#10700).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StageBasisEntry {
    pub code: &'static str,
    pub summary: String,
}

/// The five staged-evidence rows for a finding, in the fixed Evidence-block
/// order. A pure projection of the finding's own evidence.
pub fn evidence_stage_rows(finding: &Finding) -> Vec<StageRow> {
    let basis_for = |stage: &str| {
        finding
            .confidence_basis
            .iter()
            .filter(|cap| cap.capped_stage() == Some(stage))
            .map(|cap| StageBasisEntry {
                code: cap.as_str(),
                summary: cap.summary(finding.language),
            })
            .collect::<Vec<_>>()
    };
    let stage = |name: &'static str, evidence: &crate::domain::StageEvidence| StageRow {
        stage: name,
        state: evidence.state.as_str(),
        confidence: evidence.confidence.as_str(),
        basis: basis_for(name),
    };
    vec![
        stage("reach", &finding.ripr.reach),
        stage("infect", &finding.ripr.infect),
        stage("propagate", &finding.ripr.propagate),
        stage("observe", &finding.ripr.reveal.observe),
        stage("discriminate", &finding.ripr.reveal.discriminate),
    ]
}

/// The compact `stages=` row the agent surfaces print after a finding
/// record: one `stage:state` token per stage, comma-separated, in the same
/// fixed order. States use the same closed vocabulary as the JSON rows.
pub fn stage_rows_agent_line(rows: &[StageRow]) -> String {
    let parts = rows
        .iter()
        .map(|row| format!("{}:{}", row.stage, row.state))
        .collect::<Vec<_>>()
        .join(",");
    format!("stages={parts}")
}

/// Emits the finding's `evidence_stages` array into the hand-rolled
/// diff-check JSON document, in the same compact one-line-object style the
/// `ripr` stage objects use. `trailing` governs the array's own trailing
/// comma, matching the sibling emitters.
pub(crate) fn stage_rows_json(out: &mut String, indent: usize, finding: &Finding, trailing: bool) {
    let sp = "  ".repeat(indent);
    let inner = "  ".repeat(indent + 1);
    let rows = evidence_stage_rows(finding);
    out.push_str(&format!("{sp}\"evidence_stages\": [\n"));
    for (index, row) in rows.iter().enumerate() {
        let row_trailing = if index + 1 != rows.len() { "," } else { "" };
        out.push_str(&format!(
            "{inner}{{\"stage\":\"{}\",\"state\":\"{}\",\"confidence\":\"{}\"",
            row.stage, row.state, row.confidence
        ));
        if !row.basis.is_empty() {
            let entries = row
                .basis
                .iter()
                .map(|entry| {
                    format!(
                        "{{\"code\":\"{}\",\"summary\":\"{}\"}}",
                        entry.code,
                        crate::output::json::escape(&entry.summary)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(",\"basis\":[{entries}]"));
        }
        out.push_str(&format!("}}{row_trailing}\n"));
    }
    let trailing_comma = if trailing { "," } else { "" };
    out.push_str(&format!("{sp}]{trailing_comma}\n"));
}

#[cfg(test)]
mod tests;
