//! Governed #6365 fixtures. Selection is explicit in this internal harness.
//! Public configuration/refusal and the mixed Rust goldens use xtask fixtures.
use serde_json::{Value, json};
use std::{error::Error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn copy_inputs(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_inputs(&entry.path(), &dest)?;
        } else if entry.file_type()?.is_file() {
            fs::copy(entry.path(), dest)?;
        } else {
            return Err(format!("unexpected fixture input: {}", entry.path().display()).into());
        }
    }
    Ok(())
}

fn observe(policy: &str, root: &Path, patch: &str) -> Result<Value> {
    let toml: toml::Value = toml::from_str(policy)?;
    let selected = toml["languages"]["enabled"]
        .as_array()
        .ok_or("expected language list")?;
    if !selected.iter().any(|v| v.as_str() == Some("go")) {
        return Ok(json!({"dispatch": "disabled"}));
    }
    let Some(adapter) =
        crate::analysis::language::preview_adapter(crate::domain::PreviewLanguageId::Go)
    else {
        return Ok(json!({"dispatch": "feature_unavailable"}));
    };
    use super::{CheckInput, RiprConfig, options_builder};
    use crate::analysis::parse_unified_diff;
    use crate::analysis_outcome::AnalysisLimitation;
    let config = RiprConfig::default();
    let input = CheckInput {
        root: root.into(),
        ..Default::default()
    };
    let options = options_builder::analysis_options_from_input_and_config(&input, &config);
    let changed = parse_unified_diff(patch);
    let diff = adapter.analyze_diff(&options, config.oracles(), &changed)?;
    let repo = adapter.analyze_repo(&options, config.oracles())?;
    let projection = ripr_contract::analysis::language_outcome::RepoOutcomeInput::from(&repo);
    let limits = |rows: &[AnalysisLimitation]| -> Vec<Value> {
        rows.iter()
            .map(|row| {
                json!({
                    "kind": row.kind, "stage": row.producer_stage, "path": row.path,
                    "files": row.affected_items, "detail": row.bounded_detail,
                })
            })
            .collect()
    };
    Ok(json!({
        "dispatch": "invoked",
        "diff": {
            "changed": diff.changed_files, "skipped": diff.skipped_files,
            "findings": diff.findings.len(), "limits": limits(&diff.limitations),
        },
        "repo": {
            "discovered": repo.file_accounting.discovered, "selected": repo.file_accounting.selected,
            "production": repo.production_files, "skipped": repo.skipped_files,
            "omitted": repo.file_accounting.omitted, "findings": repo.findings.len(),
            "limits": limits(&repo.limitations), "partial": projection.partial_reason.is_some(),
        }
    }))
}

fn replay(name: &str, policy_name: &str, expected: &str) -> Result<()> {
    let fixture = fixtures().join(name);
    let key: Value = serde_json::from_slice(&fs::read(fixture.join("dispatch.json"))?)?;
    let answer = key.get(expected).ok_or("missing direct-dispatch answer")?;
    let policy = fs::read_to_string(fixtures().join("go_core_module/policies").join(policy_name))?;
    let patch = fs::read_to_string(fixture.join("diff.patch"))?;
    let tmp = tempfile::tempdir()?;
    for relative in ["root", "nested/relocated α"] {
        let root = tmp.path().join(relative);
        copy_inputs(&fixture.join("input"), &root)?;
        let observed = observe(&policy, &root, &patch)?;
        if &observed != answer {
            return Err(
                format!("{name} at {relative}: expected {answer}, observed {observed}").into(),
            );
        }
    }
    Ok(())
}

#[test]
fn explicit_selection_uses_the_compiled_adapter() -> Result<()> {
    let answer = if cfg!(feature = "lang-go") {
        "enabled"
    } else {
        "unavailable"
    };
    replay("go_core_module", "enabled.toml", answer)
}

#[test]
fn explicit_exclusion_skips_the_adapter() -> Result<()> {
    replay("go_core_module", "disabled.toml", "disabled")
}

#[cfg(feature = "lang-go")]
#[test]
fn package_only_source_has_measured_syntax_inspection() -> Result<()> {
    replay("go_core_valid_zero", "enabled.toml", "enabled")
}

#[cfg(feature = "lang-go")]
#[test]
fn malformed_source_has_a_file_local_partial_result() -> Result<()> {
    replay("go_core_malformed_mixed", "enabled.toml", "enabled")
}

#[cfg(feature = "lang-go")]
#[test]
fn missing_go_source_is_a_read_failure_in_diff_and_absent_from_discovery() -> Result<()> {
    let fixture = fixtures().join("go_core_module");
    let tmp = tempfile::tempdir()?;
    copy_inputs(&fixture.join("input"), tmp.path())?;
    fs::remove_file(tmp.path().join("value_test.go"))?;
    let patch = fs::read_to_string(fixture.join("diff.patch"))?;
    let key: Value = serde_json::from_slice(&fs::read(fixture.join("dispatch.json"))?)?;
    let policy = fs::read_to_string(fixture.join("policies/enabled.toml"))?;
    assert_eq!(observe(&policy, tmp.path(), &patch)?, key["missing_source"]);
    Ok(())
}

// The enabled oracle itself must reject both routes that skip real dispatch.
// Only the policy changes in an opt-in build. In an identity-only build the
// policy stays enabled and the production factory returns no adapter.
#[test]
fn absent_dispatch_falsifies_the_enabled_fixture() -> Result<()> {
    let (policy, reason) = if cfg!(feature = "lang-go") {
        ("disabled.toml", "disabled")
    } else {
        ("enabled.toml", "feature_unavailable")
    };
    let failure = replay("go_core_module", policy, "enabled")
        .expect_err("the enabled answer requires both adapter methods to run");
    assert!(
        failure
            .to_string()
            .ends_with(&format!("observed {}", json!({"dispatch": reason}))),
        "{failure}"
    );
    Ok(())
}
