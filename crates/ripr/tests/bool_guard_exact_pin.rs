//! An exact test of a guarded `return Ok(..)` is credited in a function that
//! takes a `bool` and first refuses input with owned text (#23190). A test at
//! which both versions of such a function return one value is not (#23192).

use std::path::Path;
use std::process::Command;

const OWNER: &str = "pub fn discount(total: i64, member: bool) -> Result<i64, String> {
    if total < 0 {
        return Err(\"negative\".to_string());
    }
    if member && total > 100 {
        return Ok(total - total / 10);
    }
    Ok(total)
}
";

const BRANCHES: &str = "pub fn discount(total: i64, member: bool) -> i64 {
    if member {
        total - total / 5
    } else {
        total + 1
    }
}
";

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

/// The class of the one finding for `edit` made to `owner`, with `assertion`
/// as the only test.
fn class_with(
    label: &str,
    owner: &str,
    edit: (&str, &str),
    assertion: &str,
) -> Result<String, String> {
    let root = std::env::temp_dir().join(format!("ripr-23190-{label}-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).map_err(|error| error.to_string())?;
    }
    let write = |path: &str, text: &str| {
        std::fs::write(root.join(path), text).map_err(|error| error.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", owner)?;
    write(
        "tests/discount.rs",
        &format!("use shop::discount;\n\n#[test]\nfn price() {{\n    {assertion}\n}}\n"),
    )?;
    git(&root, &["init", "-q", "-b", "main", "."])?;
    git(&root, &["add", "-A"])?;
    git(&root, &["commit", "-q", "-m", "base"])?;
    write("src/lib.rs", &owner.replace(edit.0, edit.1))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root", ".", "--json"])
        .current_dir(&root)
        .output()
        .map_err(|error| format!("start ripr: {error}"))?;
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|error| error.to_string())?;
    let classes: Vec<&str> = report["findings"]
        .as_array()
        .ok_or("the report has no findings")?
        .iter()
        .filter_map(|finding| finding["classification"].as_str())
        .collect();
    let [class] = classes.as_slice() else {
        return Err(format!("{label}: expected one finding, got {classes:?}"));
    };
    let class = (*class).to_string();
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    Ok(class)
}

#[test]
fn a_test_that_pins_the_member_price_is_credited() -> Result<(), String> {
    let class = class_with(
        "member",
        OWNER,
        ("total / 10", "total / 5"),
        "assert_eq!(discount(200, true), Ok(180));",
    )?;
    if class != "exposed" {
        return Err(format!("expected exposed, got {class}"));
    }
    Ok(())
}

#[test]
fn a_test_that_passes_on_both_versions_is_not_credited() -> Result<(), String> {
    for (label, assertion) in [
        ("guest", "assert_eq!(discount(200, false), Ok(200));"),
        ("at-limit", "assert_eq!(discount(100, true), Ok(100));"),
        ("is-ok", "assert!(discount(200, true).is_ok());"),
    ] {
        let class = class_with(label, OWNER, ("total / 10", "total / 5"), assertion)?;
        if class == "exposed" {
            return Err(format!("{label}: `{assertion}` must not be credited"));
        }
    }
    Ok(())
}

/// `12 / 5` and `12 / 6` are both 2, so the first test passes on both versions.
#[test]
fn a_branch_value_that_does_not_move_at_the_tested_input_is_not_credited() -> Result<(), String> {
    for (label, assertion, credited) in [
        ("same", "assert_eq!(discount(12, true), 10);", false),
        (
            "bound",
            "let m = true; assert_eq!(discount(12, m), 10);",
            false,
        ),
        ("other", "assert_eq!(discount(12, false), 13);", false),
        ("moved", "assert_eq!(discount(20, true), 16);", true),
    ] {
        let class = class_with(label, BRANCHES, ("total / 5", "total / 6"), assertion)?;
        if (class == "exposed") != credited {
            return Err(format!("{label}: `{assertion}` reads {class}"));
        }
    }
    Ok(())
}
