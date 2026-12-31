//! A moved limit asks for the same input whichever side the limit is written
//! on (#21954): for `10 <= v` moved to `11 <= v` only 10 tells the versions
//! apart, and a test at 11 passes on both.

use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|error| format!("start git: {error}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

/// The class and the missing value of the condition's finding, when `before`
/// becomes `after` in `if <condition> { return 7; }` and `limit(input)` is
/// the one call that a test compares.
fn condition_finding(
    before: &str,
    after: &str,
    input: i64,
    returned: i64,
) -> Result<(String, Option<String>), String> {
    let label = format!("{before}-{input}").replace(|ch: char| !ch.is_ascii_alphanumeric(), "_");
    let root = std::env::temp_dir().join(format!("ripr-21954-{label}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).map_err(|error| error.to_string())?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    let owner = |condition: &str| {
        format!(
            "pub fn limit(v: i64) -> i64 {{\n    if {condition} {{\n        return 7;\n    }}\n    v\n}}\n"
        )
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", &owner(before))?;
    write(
        "tests/limit.rs",
        &format!(
            "use shop::limit;\n\n#[test]\nfn at() {{\n    assert_eq!(limit({input}), {returned});\n}}\n"
        ),
    )?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", &owner(after))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", ".", "--json"])
        .current_dir(&root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    let findings = report["findings"]
        .as_array()
        .ok_or("the report has no findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding, got {}", findings.len()));
    };
    let class = finding["classification"]
        .as_str()
        .ok_or("the finding has no class")?;
    let missing = finding["activation"]["missing_discriminators"][0]["value"].as_str();
    Ok((class.to_string(), missing.map(str::to_string)))
}

/// Both spellings of one condition.
const SPELLINGS: [(&str, &str); 2] = [("10 <= v", "11 <= v"), ("v >= 10", "v >= 11")];

#[test]
fn the_missing_value_tells_the_versions_apart() -> Result<(), String> {
    // 50 and the new limit both return 7 before and after the edit.
    for input in [50, 11] {
        for (before, after) in SPELLINGS {
            assert_eq!(
                condition_finding(before, after, input, 7)?,
                ("weakly_exposed".to_string(), Some("v == 10".to_string())),
                "{before} -> {after} tested at {input}"
            );
        }
    }
    Ok(())
}

#[test]
fn a_test_at_the_asked_value_is_credited() -> Result<(), String> {
    for (before, after) in SPELLINGS {
        assert_eq!(
            condition_finding(before, after, 10, 10)?,
            ("exposed".to_string(), None),
            "{before} -> {after}"
        );
    }
    Ok(())
}
