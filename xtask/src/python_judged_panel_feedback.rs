//! Regression feedback for the Python judged panel (RIPR-SPEC-0092).
//! A completed current replay and an independent adjudication identify
//! confirmed over-credits, wrong targets, invalid verification commands and
//! promoted limitations. Each family produces a review proposal with the
//! source and judgment provenance and a repair recipe for its authority.
//! The command writes only the tool-owned feedback directory.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::python_judged_panel::INVENTORY_PATHS;
use crate::python_judged_panel_replay::stable_case_slug;
use crate::python_judged_panel_report::{RenderedReport, build_report_at};

const SPEC: &str = "RIPR-SPEC-0092";
const FEEDBACK_SCHEMA_VERSION: &str = "0.2";
const FEEDBACK_INDEX_KIND: &str = "python_judged_panel_feedback_index";
const FEEDBACK_PROPOSAL_KIND: &str = "python_judged_panel_feedback_proposal";
const FEEDBACK_OUT_DIR: &str = "target/ripr/python-judged-panel/feedback";
const ADJUDICATIONS_DIR: &str = "target/ripr/python-judged-panel/adjudications";
const RECORDS_DIR: &str = "target/ripr/python-judged-panel/replay";
const AUTHORITY_BOUNDARY: &str = "review_advisory_only";
const RERUN: &str = "cargo xtask python-judged-panel feedback";

/// Directions where `exposed` is an error claim: a confirmed over-credit on
/// these rows is exactly the false-promotion family the honesty corpus pins.
const OVER_CREDIT_DIRECTIONS: [&str; 2] = ["should_gap", "should_limit"];

pub(crate) fn run_feedback(args: &[String]) -> Result<(), String> {
    let mut records = RECORDS_DIR.to_string();
    let mut adjudications = ADJUDICATIONS_DIR.to_string();
    let mut out_dir = FEEDBACK_OUT_DIR.to_string();
    let mut check = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--records" => records = take_value(args, &mut index, "--records <dir>")?,
            "--adjudications" => {
                adjudications = take_value(args, &mut index, "--adjudications <dir>")?
            }
            "--out" => out_dir = take_value(args, &mut index, "--out <dir>")?,
            "--check" => check = true,
            other => {
                return Err(format!(
                    "unknown python-judged-panel feedback argument `{other}`; expected `feedback [--records <dir>] [--adjudications <dir>] [--out <dir>] [--check]`\nrerun: {RERUN}"
                ));
            }
        }
        index += 1;
    }
    let out_path = Path::new(&out_dir);
    let staged = derive_feedback(
        Path::new("."),
        &INVENTORY_PATHS,
        Path::new(&records),
        Path::new(&adjudications),
        &adjudications,
    )?;
    // (the CLI wrapper is anchored to the checked-out repository inventory)
    if check {
        verify_staged(out_path, &staged)?;
        println!(
            "python-judged-panel feedback --check: {} staged proposal(s) match (confirmed_over_credits={})",
            staged.proposal_files.len(),
            staged.confirmed_over_credits
        );
        return Ok(());
    }
    write_staging(out_path, &staged)?;
    println!(
        "python-judged-panel feedback: staged {} proposal(s) under `{}` ({} confirmed over-credit(s))\nproposals are advisory; each recipe names the authority responsible for its failure family\nrerun: {RERUN}",
        staged.proposal_files.len(),
        out_path.display(),
        staged.confirmed_over_credits
    );
    Ok(())
}

pub(crate) struct StagedFeedback {
    /// (file name, bytes) in stable order; per-proposal documents sorted by
    /// case id, then `index.json`.
    files: Vec<(String, Vec<u8>)>,
    pub(crate) proposal_files: Vec<String>,
    pub(crate) confirmed_over_credits: usize,
}

/// Derives the proposals from the shared report derivation, in memory. The
/// staging directory is tool-owned: a write clears it first so a proposal can
/// never survive the adjudication state it was derived from.
pub(crate) fn derive_feedback(
    root: &Path,
    displays: &[&str],
    records_dir: &Path,
    adjudications_dir: &Path,
    adjudications_display: &str,
) -> Result<StagedFeedback, String> {
    let report = build_report_at(
        root,
        displays,
        records_dir,
        &records_dir.display().to_string(),
        adjudications_dir,
        adjudications_display,
        None,
    )?;
    let value = parse_report(&report)?;
    derive_staging(&value)
}

fn parse_report(report: &RenderedReport) -> Result<Value, String> {
    serde_json::from_str(&report.json)
        .map_err(|error| format!("parse derived panel report: {error}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FailureFamily {
    OverCredit,
    WrongTarget,
    InvalidCommand,
    LimitationPromotion,
}

impl FailureFamily {
    const ALL: [Self; 4] = [
        Self::OverCredit,
        Self::WrongTarget,
        Self::InvalidCommand,
        Self::LimitationPromotion,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::OverCredit => "over_credit",
            Self::WrongTarget => "wrong_target",
            Self::InvalidCommand => "invalid_command",
            Self::LimitationPromotion => "limitation_promotion",
        }
    }

    fn confirmed(self, case: &Value) -> bool {
        let decision = &case["adjudication"];
        let direction = case["expected_direction"].as_str().unwrap_or_default();
        let over_credit = decision["verdict"] == "exposed" && decision["false_exposed"] == "true";
        match self {
            Self::OverCredit => OVER_CREDIT_DIRECTIONS.contains(&direction) && over_credit,
            Self::WrongTarget => decision["wrong_target"] == "true",
            Self::InvalidCommand => decision["invalid_command"] == "true",
            Self::LimitationPromotion => {
                direction == "should_limit"
                    && (over_credit || decision["false_actionable"] == "true")
            }
        }
    }

    fn recipe(self) -> Value {
        match self {
            Self::OverCredit => json!({
                "step_1": "extract a minimal self-contained REGULAR fixture (with golden expected/check.json) reproducing this row's false-promotion shape; retain origin, available revision, and semantic assumptions, and use the retained diff at provenance diff_path as the extraction source — manifest-only fixture dirs are rejected by the SPEC-0108 meta-gate",
                "step_2": "add a corpus case as fixtures/evidence-promotion-honesty-corpus/cases/<id>.json with assertions [\"must_not_promote\"] (plus expected_finding_count where the shape pins one)",
                "step_3": "run cargo xtask check-evidence-promotion-honesty — it must pass; a failing promotion case means the analyzer genuinely over-promotes and the analyzer fix lands in this same PR",
                "step_4": "re-bless affected goldens in the same PR with zero unexplained drift",
                "controls": "demonstrate the regression fails before and passes after the repair, with positive and negative controls; add property or metamorphic variants where useful",
            }),
            Self::WrongTarget => json!({
                "step_1": "file or link an owner-identity repair issue with the independently confirmed wrong target and its source anchor",
                "step_2": "retain a fixture where the wrong owner receives no credit and a matched control that names the correct owner",
                "controls": "compare the selected target against the adjudicated identity before and after the repair",
            }),
            Self::InvalidCommand => json!({
                "step_1": "route the invalid command to the command-generation or verification owner and preserve the command and confirmed failure",
                "step_2": "run the repaired printed command in the intended project and demonstrate that it selects the named test",
                "controls": "retain a valid command and a refusal when no supported command or target can be established",
            }),
            Self::LimitationPromotion => json!({
                "step_1": "record the required limitation and the independently confirmed exposure or actionable claim on this should_limit row",
                "step_2": "pin the limitation in a regular fixture and add its must_not_promote control under RIPR-SPEC-0108",
                "controls": "keep a matched supported example and run cargo xtask check-evidence-promotion-honesty",
            }),
        }
    }
}

fn proposal(report: &Value, case: &Value, family: FailureFamily) -> Value {
    let adjudication = &case["adjudication"];
    let replay = &case["replay"];
    let mut proposal = json!({
        "schema_version": FEEDBACK_SCHEMA_VERSION,
        "kind": FEEDBACK_PROPOSAL_KIND,
        "spec": SPEC,
        "case_id": case["case_id"],
        "failure_family": family.name(),
        "authority_boundary": AUTHORITY_BOUNDARY,
        "confirmed_judgment": {
            "verdict": adjudication["verdict"],
            "roles": adjudication["roles"],
            "wrong_target": adjudication["wrong_target"],
            "invalid_command": adjudication["invalid_command"],
            "false_actionable": adjudication["false_actionable"],
            "false_exposed": adjudication["false_exposed"],
            "expected_direction": case["expected_direction"],
            "limitation_quality": adjudication["limitation_quality"],
        },
            "provenance": {
                "panel_digest": report["as_of"]["panel_digest"].clone(),
                "replay_binary": report["as_of"]["replay_binary"].clone(),
                "source_envelope": case["source_envelope"].clone(),
                "repo": case["repo"].clone(),
                "base": case["base"].clone(),
                "head": case["head"].clone(),
                "anchor": case["anchor"].clone(),
                "diff_path": case["diff_path"].clone(),
                "diff_sha256": replay["diff_sha256"].clone(),
                "row_revision": adjudication["row_revision"]["current"].clone(),
                "adjudication_record": adjudication["record"].clone(),
                "replay_record": replay["record"].clone(),
                "replay_candidate_classification": replay["candidate_classification"].clone(),
                "source_limit": "repository and revisions are inventory declarations; replay reconstructs retained diff-derived files and does not verify an upstream checkout or rerun its original tests",
                "judgment_limit": "replay_binary identifies the current reconstruction; it does not establish which binary either adjudicator assessed",
            },
        "fixture_source_disposition": "redistribution rights are outside this report; retain private or license-blocked source as non-public and use a separately authored reproducer for a public fixture",
        "promotion_recipe": family.recipe(),
    });
    if family == FailureFamily::OverCredit {
        // Existing consumers retain the original over-credit file and fields.
        proposal["confirmed_over_credit"] = json!({
            "verdict": adjudication["verdict"],
            "false_exposed": adjudication["false_exposed"],
            "roles": adjudication["roles"],
            "expected_direction": case["expected_direction"],
            "row_kind": case["row_kind"],
            "behavior_family": case["behavior_family"],
        });
    }
    proposal
}

fn derive_staging(report: &Value) -> Result<StagedFeedback, String> {
    let cases = report["cases"]
        .as_array()
        .ok_or("derived report carries no cases")?;
    let mut counts = BTreeMap::from(FailureFamily::ALL.map(|family| (family.name(), 0usize)));
    let mut files = Vec::new();
    let mut proposal_files = Vec::new();
    for case in cases {
        // The report anchors currentness and requires two independently agreed
        // roles. A partial reconstruction cannot confirm an operational failure.
        if case["adjudication"]["state"] != "adjudicated"
            || case["anchor"]["file"]
                .as_str()
                .is_none_or(|file| file.trim().is_empty())
            || case["anchor"]["line"].as_u64().unwrap_or(0) == 0
            || case["replay"]["identity_current"] != true
            || case["replay"]["outcome"] != "complete"
        {
            continue;
        }
        let case_id = case["case_id"]
            .as_str()
            .ok_or("derived report case carries no case id")?;
        for family in FailureFamily::ALL
            .into_iter()
            .filter(|family| family.confirmed(case))
        {
            let name = family.name();
            *counts.entry(name).or_default() += 1;
            let slug = stable_case_slug(case_id);
            let file_name = if family == FailureFamily::OverCredit {
                format!("{slug}.proposal.json")
            } else {
                // A case slug may contain dots. The slugger never emits '~',
                // so a family proposal cannot overwrite another case's legacy file.
                format!("{slug}~{name}.proposal.json")
            };
            files.push((
                file_name.clone(),
                pretty_bytes(&proposal(report, case, family))?,
            ));
            proposal_files.push(file_name);
        }
    }
    let confirmed_over_credits = counts[FailureFamily::OverCredit.name()];
    let index = json!({
        "schema_version": FEEDBACK_SCHEMA_VERSION,
        "kind": FEEDBACK_INDEX_KIND,
        "spec": SPEC,
        "generated_at": generated_at()?,
        "selected_cases": cases.len(),
        "confirmed_by_family": counts,
        "confirmed_over_credits": confirmed_over_credits,
        "proposal_files": proposal_files,
        "authority_boundary": AUTHORITY_BOUNDARY,
        "note": "family counts can overlap on the same selected case; staged proposals never write the corpus",
    });
    files.push(("index.json".to_string(), pretty_bytes(&index)?));
    Ok(StagedFeedback {
        proposal_files,
        confirmed_over_credits,
        files,
    })
}

/// Writes the tool-owned staging: cleared first, then every derived file.
pub(crate) fn write_staging(out_dir: &Path, staged: &StagedFeedback) -> Result<(), String> {
    if out_dir.exists() {
        fs::remove_dir_all(out_dir)
            .map_err(|error| format!("clear feedback staging `{}`: {error}", out_dir.display()))?;
    }
    fs::create_dir_all(out_dir)
        .map_err(|error| format!("create feedback staging `{}`: {error}", out_dir.display()))?;
    for (file_name, bytes) in &staged.files {
        let path = out_dir.join(file_name);
        fs::write(&path, bytes)
            .map_err(|error| format!("write feedback staging `{}`: {error}", path.display()))?;
    }
    Ok(())
}

/// `--check`: the staged files must match a fresh derivation byte-for-byte
/// except the disclosed `generated_at` field, which is stripped from both
/// sides before comparison.
/// Enumerates the staging file names on disk (relative, sorted).
fn list_staging_files(out_dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(out_dir)
        .map_err(|error| format!("read staging `{}`: {error}", out_dir.display()))?
    {
        let path = entry
            .map_err(|error| format!("read staging entry in `{}`: {error}", out_dir.display()))?
            .path();
        if path.is_file() {
            names.push(
                path.file_name()
                    .ok_or_else(|| format!("staging entry without a name: `{}`", path.display()))?
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    names.sort();
    Ok(names)
}

pub(crate) fn verify_staged(out_dir: &Path, staged: &StagedFeedback) -> Result<(), String> {
    // FIX (round-1 review): the entry set itself must match - a proposal
    // whose confirmation disappeared must not survive `--check` as a stale
    // leftover just because the fresh staging no longer names it.
    let mut staged_names: Vec<&str> = staged.files.iter().map(|(name, _)| name.as_str()).collect();
    staged_names.sort_unstable();
    if !out_dir.is_dir() {
        return Err(format!(
            "feedback staging directory `{}` does not exist; run `cargo xtask python-judged-panel feedback` first\nrerun: {RERUN}",
            out_dir.display(),
        ));
    }
    let on_disk = list_staging_files(out_dir)?;
    if on_disk != staged_names {
        return Err(format!(
            "feedback staging `{}` carries an unexpected file set (on disk: {on_disk:?}, fresh derivation: {staged_names:?}); re-run `cargo xtask python-judged-panel feedback` to restage\nrerun: {RERUN}",
            out_dir.display(),
        ));
    }
    for (file_name, fresh_bytes) in &staged.files {
        let path = out_dir.join(file_name);
        let staged_bytes = fs::read(&path).map_err(|error| {
            format!(
                "read staged feedback `{}`: {error}; run `cargo xtask python-judged-panel feedback` first\nrerun: {RERUN}",
                path.display()
            )
        })?;
        if strip_generated_at(&PathBuf::from(file_name), &staged_bytes)?
            != strip_generated_at(&PathBuf::from(file_name), fresh_bytes)?
        {
            return Err(format!(
                "staged feedback `{}` does not match a fresh derivation; re-run `cargo xtask python-judged-panel feedback` to restage\nrerun: {RERUN}",
                path.display()
            ));
        }
    }
    Ok(())
}

fn strip_generated_at(file_name: &Path, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut value = serde_json::from_slice::<Value>(bytes)
        .map_err(|error| format!("parse feedback staging `{}`: {error}", file_name.display()))?;
    if let Some(object) = value.as_object_mut() {
        object.remove("generated_at");
    }
    serde_json::to_vec_pretty(&value).map_err(|error| format!("re-serialize staging: {error}"))
}

fn pretty_bytes(value: &Value) -> Result<Vec<u8>, String> {
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| format!("serialize feedback staging: {error}"))?;
    text.push('\n');
    Ok(text.into_bytes())
}

fn generated_at() -> Result<String, String> {
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| {
            format!(
                "system clock is before the Unix epoch ({error}); refusing to stamp feedback provenance with a fabricated timestamp"
            )
        })?
        .as_secs() as i64;
    Ok(crate::branch_inventory::rfc3339_from_epoch_seconds(epoch))
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    let value = args
        .get(*index + 1)
        .ok_or_else(|| format!("{flag} requires a value\nrerun: {RERUN}"))?;
    // FIX (round-1 review): a following flag is a missing value, never a
    // path - `--records --out x` must fail instead of reading from `--out`.
    if value.starts_with('-') {
        return Err(format!(
            "{flag} requires a value (found flag `{value}`)\nrerun: {RERUN}"
        ));
    }
    *index += 1;
    Ok(value.clone())
}

#[cfg(test)]
mod tests;
