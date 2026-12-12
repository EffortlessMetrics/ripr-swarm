//! Exercise the repository's real offline inventory with its governed data.
use serde_json::Value;
use std::{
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
    // A directory prefix identifies the adapter family. A single-language
    // edit and its goldens must agree with separately owned JS/TS controls.
    for control in artifacts.values().filter(|row| {
        row["artifact_kind"] == "evidence_promotion_control"
            && matches!(row["language"].as_str(), Some("javascript" | "typescript"))
    }) {
        let source = control["source"].as_str().ok_or("missing control source")?;
        let Some(fixture) = artifacts.get(source) else {
            continue;
        };
        if fixture["artifact_kind"] == "executable_fixture"
            && fixture["language"] != "unknown"
            && fixture["language"] != control["language"]
        {
            return Err(format!("script fixture disagrees with control: {source}"));
        }
    }
    for (name, language) in [
        ("javascript_commonjs_entered_branch", "javascript"),
        ("typescript_commonjs_require", "typescript"), // test is JS, edit is TS
        ("typescript_probe_facts", "unknown"),         // edits both JS and TS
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
