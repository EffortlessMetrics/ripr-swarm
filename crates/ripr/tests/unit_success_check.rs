#![cfg(feature = "lang-rust")]
//! A test that a check function succeeds notices when its `Ok(())` becomes an
//! error (#22844). Each row says what `cargo test` does with that edit:
//! `caught` when the test fails on it. Only a caught row may read `exposed`.

use ripr::app::{CheckInput, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

const ERRORS: &str = "#[derive(Debug, PartialEq)]
pub enum E {
    Long,
    Empty,
}
";

/// One success, after two errors.
const CHECK: &str = "pub fn check(name: &str) -> Result<(), E> {
    if name.is_empty() {
        return Err(E::Empty);
    }
    if name.len() > 5 {
        return Err(E::Long);
    }
    Ok(())
}
";

/// The class and next step of the returned success, where `new` replaces
/// `old` as the code after [`ERRORS`] and `test` is the whole test file.
fn returned_success(old: &str, new: &str, test: &str) -> Result<(String, String), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-unit-success-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let fixture = Fixture(root);
    // The hunk holds the lines between the common first and last ones.
    let (before, after): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let shared = before
        .iter()
        .zip(&after)
        .take_while(|(left, right)| left == right)
        .count();
    let trailing = before[shared..]
        .iter()
        .rev()
        .zip(after[shared..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let removed = &before[shared..before.len() - trailing];
    let added = &after[shared..after.len() - trailing];
    let first = ERRORS.lines().count() + shared + 1;
    let start = |lines: &[&str]| if lines.is_empty() { first - 1 } else { first };
    let mut diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{},{} +{},{} @@\n",
        start(removed),
        removed.len(),
        start(added),
        added.len()
    );
    for (sign, lines) in [('-', removed), ('+', added)] {
        for line in lines {
            diff.push_str(&format!("{sign}{line}\n"));
        }
    }
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"k\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n",
        ),
        ("src/lib.rs", &format!("{ERRORS}{new}")),
        ("tests/t.rs", test),
        ("diff.patch", &diff),
    ] {
        let path = fixture.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let raw = render_check(&output, &OutputFormat::Json)?;
    let report: serde_json::Value =
        serde_json::from_str(&raw).map_err(|error| error.to_string())?;
    let finding = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| {
            finding["probe"]["family"] == "return_value"
                && matches!(
                    finding["probe"]["expression"].as_str().map(str::trim),
                    Some("Ok(())" | "Some(())")
                )
        })
        .ok_or_else(|| format!("no finding on the returned success: {raw}"))?;
    let text = |name: &str| finding[name].as_str().unwrap_or_default().to_string();
    Ok((text("classification"), text("recommended_next_step")))
}

fn test_file(attributes: &str, body: &str) -> String {
    format!("use k::*;\n\n#[test]\n{attributes}fn pins() {{\n    {body}\n}}\n")
}

/// `new` with its last success made an error.
fn failing(new: &str) -> Result<String, String> {
    let at = new.rfind("Ok(())").ok_or("the code must return `Ok(())`")?;
    Ok(format!(
        "{}Err(E::Empty){}",
        &new[..at],
        &new[at + "Ok(())".len()..]
    ))
}

fn assert_rows(new: &str, rows: &[(&str, bool)]) -> Result<(), String> {
    for (body, caught) in rows {
        let (class, _) = returned_success(&failing(new)?, new, &test_file("", body))?;
        assert_eq!(class == "exposed", *caught, "{body}: {class}");
    }
    Ok(())
}

#[test]
fn a_test_that_the_call_succeeds_is_credited() -> Result<(), String> {
    assert_rows(
        CHECK,
        &[
            ("assert!(check(\"abc\").is_ok());", true),
            (
                "assert!(check(\"abc\").is_ok(), \"short names pass\");",
                true,
            ),
            ("assert!(!check(\"abc\").is_err());", true),
            ("assert!(matches!(check(\"abc\"), Ok(())));", true),
            ("assert!(matches!(check(\"abc\"), Ok(_)));", true),
            ("check(\"abc\").unwrap();", true),
            ("check(\"abc\").expect(\"short names pass\");", true),
            ("let got = check(\"abc\");\n    assert!(got.is_ok());", true),
            ("let got = check(\"abc\");\n    got.unwrap();", true),
        ],
    )
}

#[test]
fn a_check_that_the_edit_cannot_fail_is_not_credited() -> Result<(), String> {
    assert_rows(
        CHECK,
        &[
            // Another outcome, or none.
            ("assert!(check(\"abcdef\").is_err());", false),
            ("let _ = check(\"abc\");", false),
            ("check(\"abc\").ok();", false),
            ("check(\"abc\").unwrap_or(());", false),
            ("assert!(check(\"abc\").is_ok() || true);", false),
            ("assert!(matches!(check(\"abc\"), Ok(()) | Err(_)));", false),
            // The success of something else.
            (
                "assert!(check(\"abc\").or(Ok::<(), E>(())).is_ok());",
                false,
            ),
            ("check(\"abc\").or(Ok::<(), E>(())).unwrap();", false),
            (
                "let got = check(\"abc\");\n    let got = got.or(Ok::<(), E>(()));\n    assert!(got.is_ok());",
                false,
            ),
            (
                "fn check(_: &str) -> Result<(), E> {\n        Ok(())\n    }\n    check(\"abc\").unwrap();\n    assert!(k::check(\"\").is_err());",
                false,
            ),
            // Not run, or its panic is swallowed.
            (
                "if true {\n        return;\n    }\n    check(\"abc\").unwrap();",
                false,
            ),
            (
                "if check(\"abc\").is_ok() {\n        check(\"abc\").unwrap();\n    }",
                false,
            ),
            (
                "let _never = || {\n        check(\"abc\").unwrap();\n    };\n    let _ = check(\"abc\");",
                false,
            ),
            (
                "let _ = std::panic::catch_unwind(|| {\n        check(\"abc\").unwrap();\n    });",
                false,
            ),
            (
                "for name in Vec::<&str>::new() {\n        check(name).unwrap();\n    }\n    let _ = check(\"abc\");",
                false,
            ),
            (
                "#[cfg(any())]\n    check(\"abc\").unwrap();\n    let _ = check(\"abc\");",
                false,
            ),
        ],
    )?;
    for (attribute, body) in [
        (
            "#[should_panic]\n",
            "check(\"abc\").unwrap();\n    panic!();",
        ),
        ("#[ignore]\n", "check(\"abc\").unwrap();"),
    ] {
        let (class, _) = returned_success(&failing(CHECK)?, CHECK, &test_file(attribute, body))?;
        assert_ne!(class, "exposed", "{attribute}{body}");
    }
    Ok(())
}

#[test]
fn only_the_one_success_of_the_changed_method_is_credited() -> Result<(), String> {
    let method = "pub struct Other;
impl Other {
    pub fn check(&self) -> Result<(), E> {
        Err(E::Long).or(Ok(()))
    }
}
pub struct Name(pub usize);
impl Name {
    pub fn check(&self) -> Result<(), E> {
        if self.0 > 5 {
            return Err(E::Long);
        }
        Ok(())
    }
}
";
    assert_rows(
        method,
        &[
            (
                "let name = Name(1);\n    assert!(name.check().is_ok());",
                true,
            ),
            ("let name = Name(1);\n    name.check().unwrap();", true),
            (
                "let other = Other;\n    other.check().unwrap();\n    assert!(Name(9).check().is_err());",
                false,
            ),
        ],
    )?;
    let second_success = CHECK.replacen("return Err(E::Empty);", "return Ok(());", 1);
    assert_rows(
        &second_success,
        &[
            ("assert!(check(\"\").is_ok());", false),
            ("check(\"\").unwrap();", false),
        ],
    )
}

#[test]
fn a_new_function_and_an_option_are_read_alike() -> Result<(), String> {
    let body = test_file("", "check(\"abc\").unwrap();");
    let (class, _) = returned_success("", CHECK, &body)?;
    assert_eq!(class, "exposed", "an added function");
    let option = "pub fn check(name: &str) -> Option<()> {
    if name.len() > 5 {
        return None;
    }
    Some(())
}
";
    let old = option.replace("    Some(())\n", "    None\n");
    for (body, caught) in [
        ("assert!(check(\"abc\").is_some());", true),
        ("check(\"abc\").unwrap();", true),
        ("assert!(check(\"abcdef\").is_none());", false),
    ] {
        let (class, _) = returned_success(&old, option, &test_file("", body))?;
        assert_eq!(class == "exposed", caught, "{body}: {class}");
    }
    Ok(())
}

/// Both versions succeed at `abc`, so the test passes before and after.
#[test]
fn an_old_version_that_succeeded_too_is_not_credited() -> Result<(), String> {
    let inner = "pub fn inner(name: &str) -> Result<(), E> {
    if name.is_empty() { Err(E::Empty) } else { Ok(()) }
}
";
    let forwarded =
        format!("{inner}pub fn check(name: &str) -> Result<(), E> {{\n    inner(name)\n}}\n");
    let unfolded = format!(
        "{inner}pub fn check(name: &str) -> Result<(), E> {{\n    inner(name)?;\n    Ok(())\n}}\n"
    );
    let turned_around = "pub fn check(name: &str) -> Result<(), E> {
    if !name.is_empty() {
        return Ok(());
    }
    Err(E::Empty)
}
";
    let straight = "pub fn check(name: &str) -> Result<(), E> {
    if name.is_empty() {
        return Err(E::Empty);
    }
    Ok(())
}
";
    for (old, new) in [
        (forwarded.as_str(), unfolded.as_str()),
        (turned_around, straight),
    ] {
        for body in [
            "check(\"abc\").unwrap();",
            "assert!(check(\"abc\").is_ok());",
            "assert_eq!(check(\"abc\"), Ok(()));",
            "assert_eq!(check(\"abc\").unwrap(), ());",
        ] {
            let (class, _) = returned_success(old, new, &test_file("", body))?;
            assert_ne!(class, "exposed", "{body}\n{old}");
        }
    }
    Ok(())
}

#[test]
fn the_next_step_does_not_ask_for_an_exact_value() -> Result<(), String> {
    let second_success = CHECK.replacen("return Err(E::Empty);", "return Ok(());", 1);
    let (class, step) = returned_success(
        &failing(&second_success)?,
        &second_success,
        &test_file("", "check(\"abc\").unwrap();"),
    )?;
    assert_eq!(class, "weakly_exposed");
    assert!(
        step.starts_with("`Ok(())` holds no value to compare."),
        "{step}"
    );
    assert!(!step.contains("exact"), "{step}");
    Ok(())
}
