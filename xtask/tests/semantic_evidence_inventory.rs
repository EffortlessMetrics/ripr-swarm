//! Exercise the repository's real offline inventory with its governed data.
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

struct Scratch(PathBuf);

impl Scratch {
    fn create(label: &str) -> Result<Self, String> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let out = std::env::temp_dir().join(format!(
            "ripr-inventory-{label}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&out).map_err(|e| e.to_string())?;
        Ok(Self(out))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn inventory_output_cleanup_survives_a_missing_report() -> Result<(), String> {
    fn read_missing(scratch: Scratch) -> std::io::Result<Vec<u8>> {
        fs::read(scratch.0.join("inventory.md"))
    }
    let scratch = Scratch::create("cleanup")?;
    let path = scratch.0.clone();
    if read_missing(scratch).is_ok() || path.try_exists().map_err(|e| e.to_string())? {
        return Err("a failed report read left output behind".into());
    }
    Ok(())
}

// #6562: a fixture, its observations and its runtime record have different roles.
fn check_links(
    doc: &Value,
    source: &str,
    lang: &str,
    links: &[(&str, &str)],
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let ids = doc["source_artifacts"][source]
        .as_array()
        .ok_or_else(|| format!("missing citations for {source}"))?;
    let outputs = format!("{source}/expected/");
    for value in ids {
        let id = value.as_str().ok_or("non-string citation")?;
        if !seen.insert(id) {
            return Err(format!("duplicate citation of {id} for {source}"));
        }
        // A conventional fixture may also retain human and other golden formats.
        let kind = match links.iter().find(|(expected, _)| *expected == id) {
            Some((_, kind)) => *kind,
            None if lang == "javascript" && id.starts_with(&outputs) => "golden_output",
            None => return Err(format!("unexpected citation of {id} for {source}")),
        };
        let disposition = match kind {
            "verdict_label" => "adapt_as_language_pack",
            "verdict_runtime_witness" => "retain_as_linked_runtime_evidence",
            "executable_fixture" => "requires_independent_judgment",
            _ => "retain_as_output_contract_only",
        };
        let row = &doc["artifacts"][id];
        let product = row["product_output_authority"]
            .as_str()
            .ok_or("missing output authority")?;
        if row["artifact_id"] != id
            || row["path"] != id.split_once('#').map_or(id, |(path, _)| path)
            || row["source"] != source
            || row["language"] != lang
            || row["artifact_kind"] != kind
            || row["disposition"] != disposition
            || (kind != "verdict_label" && row["truth_authority"] != "unknown")
            || (kind != "verdict_runtime_witness" && row["runtime_evidence_authority"] != "unknown")
            || (product != "unknown") != (disposition == "retain_as_output_contract_only")
        {
            return Err(format!("{id} lost its role or owner for {source}"));
        }
    }
    if let Some((id, _)) = links.iter().find(|(id, _)| !seen.contains(id)) {
        return Err(format!("missing citation of {id} for {source}"));
    }
    Ok(())
}

fn read_record(path: &Path) -> Result<Value, String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))
}

// RIPR-SPEC-0245 / #6562: price.test.ts imports only a/price. Changing 2 * 5
// to 2 * 6 breaks toBe(10). The same edit shape in b/price never reaches it.
fn check_vitest_price_owners(repo: &Path, doc: &Value) -> Result<(), String> {
    let corpus = "fixtures/typescript-verdict-corpus";
    let subject = "authored-ts-vitest-hostile";
    for (case, owner, shape, state, outcome, failing_test) in [
        (
            "hostile-same-name-imported-module",
            "src/a/price.ts",
            "vitest_same_name_imported_module",
            "discriminated",
            "tests_failed",
            json!("test/price.test.ts > prices at five per unit"),
        ),
        (
            "hostile-same-name-unimported-module",
            "src/b/price.ts",
            "vitest_same_name_other_module",
            "not_discriminated",
            "tests_passed",
            Value::Null,
        ),
    ] {
        let source = format!("{corpus}/cases/{case}.json");
        let raw = read_record(&repo.join(&source))?;
        let truth = &raw["truth"];
        if raw["case_id"] != case
            || raw["subject_id"] != subject
            || raw["anchor"] != json!({"file": owner, "line": 2})
            || raw["edit_kind"] != "behavior_change"
            || truth["test_command"] != "npx vitest run"
            || truth["state"] != state
            || truth["mutants"].as_array().map(Vec::len) != Some(1)
            || truth["mutants"][0]["outcome"] != outcome
            || truth["mutants"][0].get("failing_test") != Some(&failing_test)
        {
            return Err(format!("{case} no longer judges {owner}:2 under Vitest"));
        }
        let truth_id = format!("{source}#truth");
        let run_id = format!("{source}#truth/mutants");
        let label = &doc["artifacts"][&truth_id];
        if label["provenance"] != format!("{corpus}/subjects/{subject}.json")
            || label["concept_families"] != json!(["arithmetic_constant", shape])
            || label["truth_authority"] != format!("runtime_mutant_kill: \"{state}\"")
        {
            return Err(format!("wrong Vitest judgment for {case} at {owner}:2"));
        }
        let toolchain = truth["toolchain"]
            .as_str()
            .filter(|s| s.split(", ").any(|part| part == "vitest 4.1.11"))
            .ok_or_else(|| format!("missing toolchain for {case}"))?;
        if doc["artifacts"][&run_id]["runtime_evidence_authority"]
            != format!("npx vitest run ({toolchain})")
        {
            return Err(format!("wrong Vitest runtime evidence for {case}"));
        }
        let observed = format!("{source}#labeling_observation");
        let golden = format!("{corpus}/expected/rows/{case}.json");
        let links: [(&str, &str); 4] = [
            (&truth_id, "verdict_label"),
            (&run_id, "verdict_runtime_witness"),
            (&observed, "labeling_observation"),
            (&golden, "golden_output"),
        ];
        check_links(doc, &source, "typescript", &links)?;
    }
    Ok(())
}

// RIPR-SPEC-0243 / #17977: node:test calls price(200) or price(2). Only 200
// enters q > 100. The two output controls carry no inventory runtime judgment.
fn check_commonjs_price_owners(repo: &Path, doc: &Value) -> Result<(), String> {
    for (branch, vector) in [
        (
            "entered",
            "commonjs_call_that_enters_the_branch_keeps_credit",
        ),
        (
            "untaken",
            "commonjs_require_bindings_do_not_disable_untaken_branch_reader",
        ),
    ] {
        let name = format!("javascript_commonjs_{branch}_branch");
        let source = format!("fixtures/{name}");
        let control = format!(
            "fixtures/evidence-promotion-honesty-corpus/cases/17977-javascript-commonjs-{branch}-branch.json#{name}"
        );
        let package = repo.join(&source).join("input/package.json");
        let manifest = read_record(&package)?;
        if manifest["scripts"]["test"] != "node --test"
            || doc["artifacts"][&control]["concept_families"] != json!([vector])
        {
            return Err(format!("wrong node:test evidence for {name}"));
        }
        let golden = format!("{source}/expected/check.json");
        let links: [(&str, &str); 3] = [
            (&source, "executable_fixture"),
            (&control, "evidence_promotion_control"),
            (&golden, "golden_output"),
        ];
        check_links(doc, &source, "javascript", &links)?;
    }
    Ok(())
}

#[test]
fn retained_owners_keep_truth_output_runtime_and_approximations_separate() -> Result<(), String> {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("missing workspace root")?;
    let scratch = Scratch::create("owners")?;
    let out = &scratch.0;
    let generated = xtask_bin::output(|cmd| {
        cmd.current_dir(repo)
            .args(["verdict-corpus", "inventory", "--out"])
            .arg(out);
    })?;
    if !generated.status.success() {
        return Err(String::from_utf8_lossy(&generated.stderr).into());
    }
    let bytes = fs::read(out.join("inventory.json")).map_err(|e| e.to_string())?;
    let md = fs::read_to_string(out.join("inventory.md")).map_err(|e| e.to_string())?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if doc["schema_version"] != 1 {
        return Err("missing inventory schema version".into());
    }
    let artifacts = doc["artifacts"]
        .as_object()
        .ok_or("missing artifact owners")?;
    check_vitest_price_owners(repo, &doc)?;
    check_commonjs_price_owners(repo, &doc)?;
    // A source and its golden keep the language of the changed paths.
    for (name, language) in [
        ("hidden_row_span_fallback", "typescript"),
        ("typescript_commonjs_require", "typescript"), // test is JS, edit is TS
        ("typescript_inline_require_member", "javascript"), // edit is JS only
        ("typescript_probe_facts", "unknown"),         // edits both JS and TS
        ("typescript_static_limit_taxonomy", "unknown"),
    ] {
        let source = format!("fixtures/{name}");
        if doc["artifacts"][&source]["language"] != language
            || doc["artifacts"][format!("{source}/expected/check.json")]["language"] != language
        {
            return Err(format!("wrong changed language for {source} or its golden"));
        }
    }
    let golden = &doc["artifacts"]["fixtures/boundary_gap/expected/human.txt"];
    if golden["product_output_authority"]
        .as_str()
        .is_none_or(|v| v == "unknown")
        || golden["truth_authority"] != "unknown"
        || golden["runtime_evidence_authority"] != "unknown"
    {
        return Err("golden expected output was promoted to another authority".into());
    }
    if !doc["artifacts"]["fixtures/ts_domock_relation_gate"]["approximation_or_defect"]
        .as_str()
        .is_some_and(|s| s.contains("#4154"))
    {
        return Err("conservative doMock limitation disappeared".into());
    }
    let source = "rust-panel:rust-boundary-exact-equality-should-stay-quiet";
    let citations = doc["source_artifacts"][source]
        .as_array()
        .ok_or("missing replay source")?;
    let records: Vec<_> = citations
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|id| artifacts.get(id))
        .collect();
    if !records
        .iter()
        .any(|r| r["artifact_kind"] == "rust_panel_selection" && r["truth_authority"] == "unknown")
        || !records.iter().any(|r| {
            r["artifact_kind"] == "panel_replay_packet"
                && r["truth_authority"] == "unknown"
                && r["product_output_authority"] != "unknown"
        })
    {
        return Err(
            "selection and replay need distinct owner records for their shared source".into(),
        );
    }
    let python_panel =
        "fixtures/python-judged-pr-panel/starter-judged.json#tenacity-stop-after-attempt-boundary";
    let python_judgment = artifacts
        .get(python_panel)
        .ok_or("missing judged Python case")?;
    let python_replay = artifacts
        .get(&format!("{python_panel}/actual_classification"))
        .ok_or("missing recorded Python output")?;
    if python_judgment["truth_authority"] == "unknown"
        || python_replay["truth_authority"] != "unknown"
        || python_judgment["source"] != python_replay["source"]
        || python_replay["product_output_authority"] != "weakly_exposed"
    {
        return Err(
            "historical Python judgment and observed product classification were merged".into(),
        );
    }
    let judged = "rust-panel:p1744-quiet-test-only";
    let owners = doc["overlapping_truth_owners"][judged]
        .as_object()
        .ok_or("missing first-pass and terminal judgments")?;
    if owners.len() < 2 {
        return Err("independent judgment owners collapsed".into());
    }
    let python = "fixtures/python-real-repo-evals/itsdangerous-future-age";
    let oracle = &doc["artifacts"][format!("{python}/oracle.json")];
    let native = &doc["artifacts"][format!("{python}/evidence/native.json")];
    if oracle["truth_authority"] == "unknown"
        || native["runtime_evidence_authority"] == "unknown"
        || native["product_output_authority"] != "unknown"
        || oracle["source"] != native["source"]
    {
        return Err(
            "native oracle and historical runtime have distinct authority for one source".into(),
        );
    }
    if !md.contains("golden_output") || md.lines().count() > 120 {
        return Err("Markdown projection lost its bound".into());
    }
    Ok(())
}
