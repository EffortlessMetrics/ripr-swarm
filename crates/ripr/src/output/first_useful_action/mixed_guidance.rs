//! Authenticate the narrow moved-TypeScript exception against its producer
//! artifacts. The review renderer can stamp a local range on a foreign ledger.
use super::python_gap::checkout_ledger_path;
use crate::agent::artifact::resolve_commit_rev;
use crate::output::{gap_decision_ledger as gaps, gap_source_subject, review_comments};
use serde_json::Value;
use std::path::Path;

fn read_artifact(root: &Path, locator: &str) -> Option<String> {
    crate::bounded_input::read_artifact_text(checkout_ledger_path(root, locator)?).ok()
}

pub(super) fn proves_independent_range(
    root: &Path,
    guidance: &Value,
    python: &Value,
) -> Option<()> {
    let locator = guidance["inputs"]["gap_ledger"].as_str()?;
    let ledger: Value = serde_json::from_str(&read_artifact(root, locator)?).ok()?;
    let receipt = &guidance["run_receipt"];
    let declared = Path::new(guidance["root"].as_str()?);
    // "." denotes the receipt workspace. Older named relative roots lack
    // a producer directory and must never be interpreted against reader cwd.
    if !crate::output::review_comments_receipt::is_completed_receipt(receipt)
        || (declared != Path::new(".")
            && (!declared.is_absolute() || !gap_source_subject::same_root(root, declared)))
    {
        return None;
    }
    let origin = &ledger["check_output_provenance"];
    let base = origin["base_commit"].as_str()?;
    let head = origin["head"]["commit"].as_str()?;
    let ledger_root = Path::new(ledger["root"].as_str()?);
    let check_root = Path::new(ledger["input_root"].as_str()?);
    if !ledger_root.is_absolute()
        || !gap_source_subject::same_root(root, ledger_root)
        // The check and the ledger may spell one directory differently.
        || origin["root"] != ledger["input_root"]
        || origin["source_root_raw"] != origin["root"]
        || !check_root.is_absolute()
        || !gap_source_subject::same_root(root, check_root)
        || origin["head"]["source"] != "commit"
        || python["check_output_provenance"]["base_commit"] != base
        || python["check_output_provenance"]["head"]["commit"] != head
        || receipt["base_sha"] != base
        || receipt["head_sha"] != head
        || !Path::new(receipt["root_identity"].as_str()?).is_absolute()
        || !gap_source_subject::same_root(root, Path::new(receipt["root_identity"].as_str()?))
        || resolve_commit_rev(root, origin["base"].as_str()?).ok()? != base
        || resolve_commit_rev(root, guidance["base"].as_str()?).ok()? != base
        || resolve_commit_rev(root, guidance["head"].as_str()?).ok()? != head
        || resolve_commit_rev(root, "HEAD").ok()? != head
        || ledger["analysis_outcome"]["analysis_complete"] != true
        || ledger["status"] != "advisory"
        || ledger["inputs"]["source_kind"] != "check_output"
        || ledger.get("run_limitations").is_some()
    {
        return None;
    }
    // Recompose from the retained check using the actual ledger writer. This
    // binds the rows and stamps without expecting a removed package to exist.
    let check = ledger["inputs"]["records"].as_str()?;
    let mut rebuilt = gaps::build_gap_decision_ledger_report(gaps::GapDecisionLedgerInput {
        root: ledger_root.to_str()?.to_owned(),
        generated_at: ledger["generated_at"].as_str()?.to_owned(),
        source_kind: gaps::GapDecisionLedgerSourceKind::CheckOutput,
        records_path: check.to_owned(),
        records_json: Ok(read_artifact(root, check)?),
    });
    gaps::stamp_gap_decision_ledger_source_subject(&mut rebuilt, root).ok()?;
    let reproduced: Value =
        serde_json::from_str(&gaps::render_gap_decision_ledger_json(&rebuilt).ok()?).ok()?;
    if ledger != reproduced
        || ledger["source_subject"]["digest_algorithm"] != "sha256"
        || !ledger["source_subject"]["files"]
            .as_array()?
            .iter()
            .all(|f| {
                f["digest"]
                    .as_str()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .is_some_and(|hex| {
                        hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
                    })
            })
        || rebuilt.records.is_empty()
    {
        return None;
    }

    // Require the complete set of named suppressions the renderer produces
    // now, including gap identity, anchor, reason and the absence of cards.
    let rendered = review_comments::render_gap_record_review_comments_json(
        root,
        base,
        head,
        &crate::app::Mode::Draft,
        locator,
        &rebuilt.records,
    )
    .ok()?;
    let expected: Value = serde_json::from_str(&rendered).ok()?;
    [
        "schema_version",
        "tool",
        "status",
        "analysis_scope",
        "summary",
        "comments",
        "summary_only",
        "suppressed",
        "warnings",
    ]
    .iter()
    .all(|key| guidance[*key] == expected[*key])
    .then_some(())
}
