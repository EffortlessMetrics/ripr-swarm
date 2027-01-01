//! The stderr count of suppression policy warnings points somewhere useful in
//! every format (#20604). A human report already lists each warning, so it
//! must not send the reader to "`ripr check` (human format)", the command
//! they just ran.

use std::path::{Path, PathBuf};
use std::process::Command;

struct ScratchFile(PathBuf);

impl Drop for ScratchFile {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_file(&self.0) {}
    }
}

/// Stdout and stderr of `check` on a fixture with one expired policy entry.
fn check(format: &str) -> Result<(String, String), String> {
    check_with(
        "rust_trait_impl_shadow",
        format,
        "path = \"src/nothing.rs\"\nfunction = \"nope\"\nexpires = \"2020-01-01\"",
    )
}

/// Stdout and stderr of `check` on `fixture` with one policy entry that holds
/// `selector`.
fn check_with(fixture: &str, format: &str, selector: &str) -> Result<(String, String), String> {
    let policy = std::env::temp_dir().join(format!(
        "ripr-suppression-warning-pointer-{}-{fixture}-{format}.toml",
        std::process::id()
    ));
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(fixture);
    let _guard = ScratchFile(policy.clone());
    std::fs::write(
        &policy,
        format!(
            "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\n{selector}\nreason = \"accepted\"\nowner = \"team\"\n"
        ),
    )
    .map_err(|error| format!("write policy: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(fixture.join("input"))
        .arg("--diff")
        .arg(fixture.join("diff.patch"))
        .args(["--mode", "fast", "--format", format, "--suppression-policy"])
        .arg(&policy)
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

const COUNT: &str = "ripr: 1 suppression policy warning(s).";
const RUN_HUMAN: &str = "Run `ripr check` (human format) for details";
const SEE_REPORT: &str = "See the `policy warning:` lines in this report";

#[test]
fn a_human_report_points_at_its_own_policy_warning_lines() -> Result<(), String> {
    for format in ["human", "human-full"] {
        let (stdout, stderr) = check(format)?;
        assert!(
            stdout.contains("  policy warning: expired exposure_gap suppression"),
            "{format} report lists the warning; stdout {stdout}"
        );
        assert!(
            stderr.contains(COUNT) && stderr.contains(SEE_REPORT),
            "{format} stderr points at the report; stderr {stderr}"
        );
        assert!(
            !stderr.contains(RUN_HUMAN),
            "{format} must not send the reader to the format they are in; stderr {stderr}"
        );
    }
    Ok(())
}

#[test]
fn a_machine_format_still_names_the_human_report() -> Result<(), String> {
    let (stdout, stderr) = check("json")?;
    assert!(!stdout.contains("policy warning:"), "stdout {stdout}");
    assert!(
        stderr.contains(COUNT) && stderr.contains(RUN_HUMAN),
        "stderr {stderr}"
    );
    assert!(!stderr.contains(SEE_REPORT), "stderr {stderr}");
    Ok(())
}

/// #21855: a file and a function select a Python or TypeScript finding too, and
/// only that function's.
#[cfg(any(feature = "lang-python", feature = "lang-typescript"))]
#[test]
fn a_file_and_function_select_a_preview_language_finding() -> Result<(), String> {
    let suppressed = |fixture: &str, file: &str, function: &str| -> Result<Vec<String>, String> {
        let selector = format!("path = \"{file}\"\nfunction = \"{function}\"");
        let (stdout, stderr) = check_with(fixture, "json", &selector)?;
        let report: serde_json::Value = serde_json::from_str(&stdout)
            .map_err(|error| format!("{fixture}: {error}; stderr {stderr}"))?;
        Ok(report["findings"]
            .as_array()
            .ok_or("findings")?
            .iter()
            .filter(|finding| finding["suppressed"] == true)
            .filter_map(|finding| finding["probe"]["owner"].as_str().map(str::to_string))
            .collect())
    };
    #[cfg(feature = "lang-python")]
    {
        let fixture = "python_boundary_asserted_call_control";
        assert_eq!(
            suppressed(fixture, "src/shop.py", "Cache.expire")?,
            ["python:src/shop.py::Cache.expire"]
        );
        assert!(suppressed(fixture, "src/shop.py", "expire")?.is_empty());
    }
    #[cfg(feature = "lang-typescript")]
    {
        let fixture = "currentness_matrix_typescript_deleted_statement";
        assert_eq!(
            suppressed(fixture, "src/cart.ts", "flooredTotal")?,
            ["typescript:src/cart.ts::flooredTotal"]
        );
    }
    Ok(())
}
