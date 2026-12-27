//! Public-API acceptance for #20189 items 2 and 3: an assertion reads the local
//! that is in scope at it, and `stringify!` runs nothing.
//!
//! Each case names tests that pass on both versions of the changed line, or a
//! control whose test fails on the change.

use ripr::ExposureClass;
use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-assertion-scope-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        for (path, text) in files {
            let full = root.join(path);
            if let Some(parent) = full.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {path} directory failed: {error}"))?;
            }
            std::fs::write(&full, text).map_err(|error| format!("write {path} failed: {error}"))?;
        }
        Ok(Self { root })
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

const CLAMP: (&str, &str, &str) = (
    "pub fn owner(a: i32, t: i32) -> i32 {\n    if a >= t {\n        a - 10\n    } else {\n        a\n    }\n}\npub fn first(a: i32, _b: i32) -> i32 { a }\n",
    "a > t",
    "a >= t",
);
const SUM: (&str, &str, &str) = (
    "pub fn owner(a: i32, t: i32) -> i32 {\n    a + t\n}\n",
    "a - t",
    "a + t",
);

/// The class of the change from `old` to `new` in `source` under a test with
/// the statements `body`.
fn class_of((source, old, new): (&str, &str, &str), body: &str) -> Result<ExposureClass, String> {
    let line = source
        .lines()
        .position(|line| line.contains(new))
        .ok_or("premise: the source holds the changed line")?;
    let after = source.lines().nth(line).unwrap_or_default();
    let before = after.replace(new, old);
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{at},1 +{at},1 @@\n-{before}\n+{after}\n",
        at = line + 1
    );
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source.to_string()),
        (
            "tests/t.rs",
            format!(
                "use app::*;\nstruct P {{ v: i32, w: i32 }}\n#[test]\nfn t() {{\n    {}\n}}\n",
                body.replace('\n', "\n    ")
            ),
        ),
        ("diff.patch", patch),
    ])?
    .findings()?;
    findings
        .iter()
        .find(|finding| finding.probe.location.line == line + 1)
        .map(|finding| finding.class.clone())
        .ok_or_else(|| "premise: the changed line has a finding".to_string())
}

const UNREAD_FIELD: &str = "let p = P { v: owner(100, 100), w: 7 };\nassert_eq!(p.w, 7);";

#[test]
fn a_second_let_of_the_name_does_not_hide_which_value_is_read() -> Result<(), String> {
    let macro_block = "assert!({ let p = 1; p == 1 });\n";
    for body in [
        UNREAD_FIELD.to_string(),
        format!("{macro_block}{UNREAD_FIELD}"),
        format!("{UNREAD_FIELD}\n{macro_block}"),
        format!("{{ let p = 1; assert!(p == 1); }}\n{UNREAD_FIELD}"),
        format!("let f = || {{ let p = 1; p }};\nlet _ = f();\n{UNREAD_FIELD}"),
        format!("let p = 1;\nlet _ = p;\n{UNREAD_FIELD}"),
        format!("{macro_block}let p = [owner(100, 100), 7];\nassert_eq!(p[1], 7);"),
        format!("{macro_block}let p = (owner(100, 100), 7);\nassert_eq!(p.1, 7);"),
        "assert!({ let v = 1; v == 1 });\nlet v = first(7, owner(100, 100));\nassert_eq!(v, 7);"
            .to_string(),
    ] {
        assert_eq!(
            class_of(CLAMP, &body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_second_let_of_the_name_keeps_the_credit_of_a_read_value() -> Result<(), String> {
    for body in [
        "assert!({ let p = 1; p == 1 });\nlet p = P { v: owner(100, 100), w: 7 };\nassert_eq!(p.v, 90);",
        "assert!({ let v = 1; v == 1 });\nlet v = owner(100, 100);\nassert_eq!(v, 90);",
        "assert!({ let p = 1; p == 1 });\nlet p = (owner(100, 100), 7);\nassert_eq!(p.0, 90);",
        "let v = 1;\nassert_eq!(v, 1);\nlet v = owner(100, 100);\nassert_eq!(v, 90);",
    ] {
        assert_eq!(class_of(CLAMP, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn the_part_that_holds_the_owner_call_keeps_its_credit() -> Result<(), String> {
    for body in [
        "let p = P { v: owner(100, 100), w: 7 };\nassert_eq!(p.v, 90);",
        "assert_eq!(P { v: owner(100, 100), w: 7 }.v, 90);",
        "let p = (owner(100, 100), 7);\nassert_eq!(p.0, 90);",
    ] {
        assert_eq!(class_of(CLAMP, body)?, ExposureClass::Exposed, "{body}");
    }
    for body in [
        "assert_eq!(P { v: owner(100, 100), w: 7 }.w, 7);",
        "let p = (owner(100, 100), 7);\nassert_eq!(p.1, 7);",
        "let mut p = P { v: owner(100, 100), w: 7 };\np.v = 90;\nassert_eq!(p.v, 90);",
    ] {
        assert_eq!(
            class_of(CLAMP, body)?,
            ExposureClass::WeaklyExposed,
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn a_call_quoted_by_stringify_supplies_no_input() -> Result<(), String> {
    for quoted in [
        "let _z = vec![{ stringify!(owner()) }];",
        "let _z = stringify!(owner(5, 3));",
        "println!(\"{}\", stringify!(owner(5, 3)));",
    ] {
        assert_eq!(
            class_of(SUM, &format!("{quoted}\nassert_eq!(owner(5, 0), 5);"))?,
            ExposureClass::WeaklyExposed,
            "{quoted}"
        );
        assert_eq!(
            class_of(SUM, &format!("{quoted}\nassert_eq!(owner(5, 2), 7);"))?,
            ExposureClass::Exposed,
            "{quoted}"
        );
    }
    Ok(())
}
