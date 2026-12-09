//! Pin the actual input and both sides of the Go adapter fixture diff. The
//! private index lives in the fixture workspace and never changes CLI inputs.
use super::super::fixture_workspace::GIT_REPOSITORY_SELECTORS;
use serde::Deserialize;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Subject {
    base_tree: String,
    head_tree: String,
    diff_sha256: String,
}

pub(super) fn validate(workspace: &Path, fixture: &Path) -> Result<(), String> {
    let subject = workspace.join(fixture);
    let pins: Subject =
        serde_json::from_str(&crate::read_text_lossy(&subject.join("subject.json"))?)
            .map_err(|e| format!("{}: invalid subject.json: {e}", fixture.display()))?;
    let patch = subject.join("diff.patch");
    if crate::sha256_file(&patch)? != pins.diff_sha256 {
        return Err(format!("{}: diff.patch digest changed", fixture.display()));
    }
    let input = subject.join("input");
    // Keep the auxiliary object store out of the CLI worktree and Git status.
    let store = workspace.join(".git/go-core-fixture");
    let git = |args: &[&str]| -> Result<String, String> {
        let mut full = vec![
            format!("--git-dir={}", store.display()),
            format!("--work-tree={}", input.display()),
            "-c".into(),
            "core.autocrlf=false".into(),
        ];
        full.extend(args.iter().map(|arg| arg.to_string()));
        let bytes = crate::run::capture_process_output_in(
            "git",
            &full,
            Some(&input),
            &[],
            &GIT_REPOSITORY_SELECTORS,
            &[],
        )
        .map_err(|e| e.message)?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    };
    git(&["init", "--quiet", "--object-format=sha1", "--template="])?;
    git(&["add", "--force", "--all", "--", "."])?;
    if git(&["write-tree"])?.trim() != pins.head_tree {
        return Err(format!(
            "{}: input/ differs from the pinned head tree",
            fixture.display()
        ));
    }
    git(&[
        "apply",
        "--reverse",
        "--cached",
        patch.to_str().ok_or("fixture patch path is not UTF-8")?,
    ])?;
    if git(&["write-tree"])?.trim() != pins.base_tree {
        return Err(format!(
            "{}: reversed patch differs from the pinned base tree",
            fixture.display()
        ));
    }
    Ok(())
}

/// Replay the same Go-only bytes through the fixture runner’s default-feature
/// binary. Inherited and direct requests for the uncompiled adapter differ.
pub(super) fn validate_public_policies(workspace: &Path, fixture: &Path) -> Result<(), String> {
    let subject = workspace.join(fixture);
    let input = subject.join("input");
    let local = input.join("ripr.toml");
    let inherited = subject.join("ripr.toml");
    let policies = subject.join("policies");
    let binary = super::ripr_fixture_binary()?;
    let args = [
        "check",
        "--root",
        ".",
        "--diff",
        "../diff.patch",
        "--mode",
        "fast",
        "--json",
    ]
    .map(String::from);
    let check = || {
        crate::run::capture_output_in_dir_with_envs(
            &binary,
            &args,
            &input,
            "Go core fixture configuration",
            &[],
            &GIT_REPOSITORY_SELECTORS,
        )
    };
    let install = |name: &str, to: &Path| {
        std::fs::copy(policies.join(name), to).map_err(|e| format!("install {name}: {e}"))
    };
    // A local exclusion must win over the inherited request to include Go.
    install("enabled.toml", &inherited)?;
    install("disabled.toml", &local)?;
    let output = check()?;
    if !output.status.success() {
        return Err(format!("explicit Rust-only selection: {}", output.stderr));
    }
    let json: serde_json::Value =
        serde_json::from_str(&output.stdout).map_err(|e| e.to_string())?;
    let outcome = &json["analysis_outcome"];
    let limits = outcome["outcome"]["limitations"]
        .as_array()
        .ok_or("missing limitations")?;
    if outcome["analysis_complete"] != false
        || limits.len() != 1
        || limits[0]["kind"] != "language_scope_unsupported"
        || limits[0]["affected_items"] != 2
        || !limits[0]["bounded_detail"]
            .as_str()
            .is_some_and(|s| s.contains("value.go, value_test.go"))
        || json["findings"]
            .as_array()
            .is_none_or(|rows| !rows.is_empty())
    {
        return Err(format!(
            "explicit Rust-only selection lost the two unsupported Go files: {json}"
        ));
    }
    std::fs::remove_file(&local).map_err(|e| e.to_string())?;
    let output = check()?;
    if !output.status.success() {
        return Err(format!("inherited Go selection: {}", output.stderr));
    }
    let json: serde_json::Value =
        serde_json::from_str(&output.stdout).map_err(|error| error.to_string())?;
    let limits = json["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("missing inherited selection limitations")?;
    if json["analysis_outcome"]["analysis_complete"] != false
        || json["findings"] != serde_json::json!([])
        || !limits.iter().any(|limit| {
            limit["kind"] == "language_adapter_unavailable"
                && limit["affected_items"] == 2
                && limit["bounded_detail"]
                    .as_str()
                    .is_some_and(|s| s.contains("value.go, value_test.go"))
                && limit["recovery"]["detail"]
                    .as_str()
                    .is_some_and(|s| s.contains("lang-go"))
        })
    {
        return Err(format!(
            "inherited Go selection lost unavailable files or feature recovery: {json}"
        ));
    }

    install("disabled.toml", &inherited)?;
    install("enabled.toml", &local)?;
    let output = check()?;
    if output.status.code() != Some(2)
        || !output
            .stderr
            .contains("built without Cargo feature `lang-go`")
        || !output.stderr.contains("ripr.toml")
    {
        return Err(format!(
            "local Go selection: {:?}: {}",
            output.status.code(),
            output.stderr
        ));
    }
    Ok(())
}
