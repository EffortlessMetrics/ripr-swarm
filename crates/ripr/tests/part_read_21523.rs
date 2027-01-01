//! Public-API acceptance for #21523: an assertion that reads one part of a
//! returned list or text credits a change only when that part differs.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(files: &[(&str, String)]) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-part-read-{}-{}",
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

/// The class of `n > 5` changed to `n >= 5` in an owner `F` that returns
/// `returned` for a larger `n` and `otherwise` below, under a test with the
/// statements `body`.
fn class_of(
    (ty, otherwise, returned): (&str, &str, &str),
    body: &str,
) -> Result<ExposureClass, String> {
    let patch = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if n > 5 {\n+    if n >= 5 {\n";
    let findings = TempRepo::create(&[
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        (
            "src/lib.rs",
            format!(
                "pub fn part(n: i32) -> {ty} {{\n    if n >= 5 {{\n        {returned}\n    }} else {{\n        {otherwise}\n    }}\n}}\n"
            ),
        ),
        (
            "tests/t.rs",
            format!(
                "use app::part;\n#[test]\nfn t() {{\n    {}\n}}\n",
                body.replace("F", "part(5)")
            ),
        ),
        ("diff.patch", patch.to_string()),
    ])?
    .findings()?;
    findings
        .iter()
        .find(|finding| finding.probe.location.line == 2)
        .map(|finding| finding.class.clone())
        .ok_or_else(|| "premise: the changed condition has a finding".to_string())
}

const LIST: (&str, &str, &str) = ("Vec<i32>", "vec![7]", "vec![7, 1]");
const TEXT: (&str, &str, &str) = ("&'static str", "\"ab\"", "\"a\"");
const BACK: (&str, &str, &str) = ("&'static str", "\"b-a\"", "\"c-a\"");

/// `cargo test` passes every one of these on both versions.
#[test]
fn a_part_both_versions_return_does_not_credit_the_change() -> Result<(), String> {
    for (owner, body) in [
        (LIST, "assert_eq!(F[0], 7);"),
        (LIST, "assert_eq!(F.get(0), Some(&7));"),
        (LIST, "assert_eq!(F.iter().next(), Some(&7));"),
        (LIST, "assert_eq!(F.into_iter().nth(0), Some(7));"),
        (LIST, "assert_eq!(&F[..1], &[7]);"),
        (LIST, "assert_eq!(F.iter().max(), Some(&7));"),
        (LIST, "let v = F;\n    assert_eq!(&v[0..=0], &[7]);"),
        (TEXT, "assert_eq!(&F[..1], \"a\");"),
        (TEXT, "assert_eq!(F.as_bytes()[0], b'a');"),
        (TEXT, "assert_eq!(F.bytes().next(), Some(97));"),
        (TEXT, "assert_eq!(F.chars().next(), Some('a'));"),
        (TEXT, "assert_eq!(F.find(\"a\"), Some(0));"),
        (TEXT, "assert_eq!(F.split(\"b\").next(), Some(\"a\"));"),
        (TEXT, "assert_eq!(F.lines().count(), 1);"),
        (BACK, "assert_eq!(&F[1..], \"-a\");"),
        (BACK, "assert_eq!(F.split(\"-\").nth(1), Some(\"a\"));"),
        (BACK, "assert_eq!(F.rfind(\"-\"), Some(1));"),
    ] {
        assert_eq!(
            class_of(owner, body)?,
            ExposureClass::WeaklyExposed,
            "{owner:?}: {body}"
        );
    }
    Ok(())
}

/// `cargo test` fails every one of these when the change is put back.
#[test]
fn a_part_only_one_version_returns_keeps_the_credit() -> Result<(), String> {
    for (owner, body) in [
        (LIST, "assert_eq!(F, vec![7, 1]);"),
        (LIST, "assert_eq!(F[1], 1);"),
        (LIST, "assert_eq!(F.get(1), Some(&1));"),
        (LIST, "assert_eq!(F.iter().nth(1), Some(&1));"),
        (LIST, "assert_eq!(&F[..2], &[7, 1]);"),
        (LIST, "assert_eq!(&F[1..], &[1]);"),
        (LIST, "assert_eq!(F.iter().min(), Some(&1));"),
        (LIST, "assert_eq!(F[0], 7);\n    assert_eq!(F.len(), 2);"),
        (TEXT, "assert_eq!(F.as_bytes(), b\"a\");"),
        (TEXT, "assert_eq!(F.find(\"b\"), None);"),
        (TEXT, "assert_eq!(F.split(\"b\").count(), 1);"),
        (BACK, "assert_eq!(&F[..1], \"c\");"),
        (BACK, "assert_eq!(F.split(\"-\").next(), Some(\"c\"));"),
    ] {
        assert_eq!(
            class_of(owner, body)?,
            ExposureClass::Exposed,
            "{owner:?}: {body}"
        );
    }
    Ok(())
}

const ARRAY: (&str, &str, &str) = ("[i32; 2]", "[4, 1]", "[4, 2]");
const SIGN: (&str, &str, &str) = ("i32", "-3", "3");
/// `n` is 5 at the boundary, so each pair holds one value there.
const SAME_OPTION: (&str, &str, &str) = ("Option<i32>", "Some(5)", "Some(n)");
const SAME_TEXT: (&str, &str, &str) = ("String", "n.to_string()", "5.to_string()");
const SAME_LIST: (&str, &str, &str) = ("Vec<i32>", "vec![n, 1]", "vec![5, 1]");
const NEXT_OPTION: (&str, &str, &str) = ("Option<i32>", "Some(6)", "Some(n)");

/// #22524: `cargo test` passes every one of these on both versions. The
/// changed condition picks the other branch, which returns the same value, or
/// one whose length or square is the same.
#[test]
fn a_value_both_branches_give_does_not_credit_the_change() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (owner, body) in [
        (ARRAY, "assert_eq!(F.len(), 2);"),
        (ARRAY, "assert!(!F.is_empty());"),
        (ARRAY, "assert_eq!(F.first(), Some(&4));"),
        (ARRAY, "assert_eq!(F.iter().count(), 2);"),
        (SIGN, "let r = F;\n    assert_eq!(r * r, 9);"),
        (SIGN, "let r = F;\n    assert_eq!((r * r) + 1, 10);"),
        (SAME_OPTION, "assert_eq!(F, Some(5));"),
        (SAME_OPTION, "assert_eq!(F.unwrap_or(7), 5);"),
        (SAME_OPTION, "let r = F;\n    assert_eq!(r, Some(5));"),
        (SAME_TEXT, "assert_eq!(F, \"5\");"),
        (SAME_TEXT, "assert_eq!(F.len(), 1);"),
        (SAME_LIST, "assert_eq!(F, vec![5, 1]);"),
    ] {
        // This pair names the limit itself, so it is a clamp, for which ripr
        // asks for no input at the limit (#21839).
        let expected = if owner == SAME_OPTION {
            ExposureClass::InfectionUnknown
        } else {
            ExposureClass::WeaklyExposed
        };
        let class = class_of(owner, body)?;
        if class != expected {
            wrong.push(format!("{owner:?}: {body} is {class:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    Ok(())
}

/// `cargo test` fails every one of these when the change is put back.
#[test]
fn a_value_only_one_branch_gives_keeps_the_credit() -> Result<(), String> {
    for (owner, body) in [
        (ARRAY, "assert_eq!(F, [4, 2]);"),
        (ARRAY, "assert_eq!(F.last(), Some(&2));"),
        (ARRAY, "assert_eq!(F.len(), 2);\n    assert_eq!(F[1], 2);"),
        (SIGN, "let r = F;\n    assert_eq!(r + r, 6);"),
        // One read of `r` hides the change and the other shows it.
        (SIGN, "let r = F;\n    assert_eq!(r.abs() + r, 6);"),
        (SIGN, "let r = F;\n    assert_eq!(r + r.abs(), 6);"),
        (NEXT_OPTION, "assert_eq!(F, Some(5));"),
        (NEXT_OPTION, "assert_eq!(F.unwrap_or(7), 5);"),
    ] {
        assert_eq!(
            class_of(owner, body)?,
            ExposureClass::Exposed,
            "{owner:?}: {body}"
        );
    }
    Ok(())
}
