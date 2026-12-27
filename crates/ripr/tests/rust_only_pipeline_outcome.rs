//! #15724: exercise the public check outcome with the Python adapter absent.

#![cfg(all(feature = "lang-rust", not(feature = "lang-python")))]

use ripr::config::RiprConfig;
use ripr::domain::LanguageId;
use ripr::{CheckInput, OutputFormat, render_check, try_check_workspace_with_config};
use serde_json::Value;
use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct FixtureRoot(PathBuf);

impl FixtureRoot {
    fn create() -> std::io::Result<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir();
        fs::create_dir_all(&temp)?;
        let root = temp.join(format!(
            "ripr-feature-outcome-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root)?;
        Ok(Self(root))
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _cleanup = fs::remove_dir_all(&self.0);
    }
}

fn check_single_line_added_file(
    path: &str,
    line: &str,
    config: &RiprConfig,
) -> Result<Value, Box<dyn Error>> {
    // The helper supplies the same final LF to the file and its one-line hunk.
    if line.is_empty() || line.contains(['\r', '\n']) {
        return Err("fixture requires one nonempty line without CR or LF".into());
    }
    let workspace = FixtureRoot::create()?;
    let root = &workspace.0;
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"scope-fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fs::write(root.join("src/lib.rs"), "")?;
    fs::write(root.join(path), format!("{line}\n"))?;
    let diff_file = root.join("change.diff");
    fs::write(
        &diff_file,
        format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+{line}\n"
        ),
    )?;

    let output = try_check_workspace_with_config(
        CheckInput {
            root: root.to_path_buf(),
            diff_file: Some(diff_file),
            ..CheckInput::default()
        },
        config,
    )?;
    Ok(serde_json::from_str(&render_check(
        &output,
        &OutputFormat::Json,
    )?)?)
}

fn limitations(report: &Value) -> Result<&[Value], String> {
    report
        .pointer("/analysis_outcome/outcome/limitations")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| format!("missing outcome limitations: {report}"))
}

fn require_unavailable_python(report: &Value) -> Result<(), String> {
    let limitations = limitations(report)?;
    if limitations.iter().any(|row| {
        matches!(
            row["kind"].as_str(),
            Some("requested_scope_excluded" | "language_scope_unsupported")
        )
    }) {
        return Err("changed file was treated as an exclusion or preview skip".into());
    }
    let changed_python = report
        .pointer("/summary/changed_files_by_language")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row["language"] == "python" && row["files"].as_u64() == Some(1))
        });
    if !changed_python
        || report.pointer("/analysis_outcome/analysis_complete") != Some(&Value::Bool(false))
        || report
            .pointer("/analysis_outcome/outcome/kind")
            .and_then(Value::as_str)
            != Some("partial_with_limitations")
        || !limitations.iter().any(|row| {
            row["kind"] == "language_adapter_unavailable"
                && row["bounded_detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("python"))
        })
    {
        return Err(format!(
            "expected one changed Python file to stay partial: {report}"
        ));
    }
    Ok(())
}

#[test]
fn changed_python_stays_partial_when_the_adapter_is_unavailable() -> Result<(), Box<dyn Error>> {
    const PYTHON_PATH: &str = "src/value.py";
    const OTHER_PYTHON_PATH: &str = "src/other.py";
    let mut config = RiprConfig::default();
    config.languages.enabled.push(LanguageId::Python);

    for invalid in ["", "first\nsecond", "first\r\nsecond", "first\n", "first\r"] {
        assert_eq!(
            check_single_line_added_file(PYTHON_PATH, invalid, &config)
                .err()
                .map(|error| error.to_string())
                .as_deref(),
            Some("fixture requires one nonempty line without CR or LF"),
            "fixture unexpectedly accepted {invalid:?}"
        );
    }

    // The Python matcher is bypassed without the adapter. Either configured
    // pattern must leave the changed Python file partial and unavailable.
    for pattern in [PYTHON_PATH, OTHER_PYTHON_PATH] {
        config.languages.python.excluded_file_patterns = vec![pattern.into()];
        let python = check_single_line_added_file(PYTHON_PATH, "VALUE = 1", &config)?;
        require_unavailable_python(&python)
            .map_err(|error| format!("pattern {pattern:?}: {error}"))?;
    }

    // Exercise the competing outcome through the same public API. An available
    // adapter can apply its configured exclusion and report complete scope.
    let mut rust_config = RiprConfig::default();
    rust_config.languages.rust.generated_file_patterns = vec!["src/value.rs".into()];
    let rust =
        check_single_line_added_file("src/value.rs", "pub const VALUE: u32 = 1;", &rust_config)?;
    assert_eq!(
        rust.pointer("/analysis_outcome/analysis_complete"),
        Some(&Value::Bool(true)),
        "{rust}"
    );
    assert!(
        limitations(&rust)?.iter().any(|row| {
            row["kind"] == "requested_scope_excluded"
                && row["bounded_detail"]
                    .as_str()
                    .is_some_and(|detail| detail.contains("src/value.rs"))
        }),
        "{rust}"
    );
    assert_eq!(
        require_unavailable_python(&rust).err().as_deref(),
        Some("changed file was treated as an exclusion or preview skip")
    );
    Ok(())
}

/// #21569: Python gets no advisory and no limitation of its own beyond the
/// aggregate when its adapter is absent, so a diff that also skips Perl must
/// not read as if Perl were the only unread file.
#[cfg(not(feature = "lang-perl"))]
#[test]
fn badge_does_not_name_one_skipped_preview_language_beside_an_uncompiled_one()
-> Result<(), Box<dyn Error>> {
    let badge = |files: &[&str]| -> Result<Value, Box<dyn Error>> {
        let workspace = FixtureRoot::create()?;
        let root = &workspace.0;
        let mut diff = String::new();
        for path in files {
            fs::write(root.join(path), "1;\n")?;
            diff.push_str(&format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+1;\n"
            ));
        }
        let diff_file = root.join("change.diff");
        fs::write(&diff_file, diff)?;
        let output = try_check_workspace_with_config(
            CheckInput {
                root: root.to_path_buf(),
                diff_file: Some(diff_file),
                ..CheckInput::default()
            },
            &RiprConfig::default(),
        )?;
        Ok(serde_json::from_str(&render_check(
            &output,
            &OutputFormat::BadgeJson,
        )?)?)
    };

    let perl_only = badge(&["value.pl"])?;
    assert_eq!(perl_only["message"], "preview-skipped: perl", "{perl_only}");
    let with_python = badge(&["value.pl", "value.py"])?;
    assert_eq!(
        with_python["message"], "analysis-incomplete: partial_with_limitations",
        "{with_python}"
    );
    Ok(())
}
