//! #21781: a pattern that names the payload of a call and fails the test on any
//! other value checks the payload as `unwrap()` does.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const RESULT: (&str, &str) = (
    "Result<u32, String>",
    "    let n: u32 = s.parse().map_err(|_| \"bad\".to_string())?;\n    Ok(n * @)\n",
);
const OPTION: (&str, &str) = (
    "Option<u32>",
    "    let n: u32 = s.parse().ok()?;\n    Some(n * @)\n",
);

/// The class of `n * 2` to `n * 3` in the `Ok(..)` or `Some(..)` that `f`
/// returns under a test with this `body`.
fn class((ty, owner): (&str, &str), body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let source = format!(
        "pub fn f(s: &str) -> {ty} {{\n{}}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n",
        owner.replace('@', "3")
    );
    let line = owner.lines().last().ok_or("no owner")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -3,1 +3,1 @@\n-{}\n+{}\n",
        line.replace('@', "2"),
        line.replace('@', "3")
    );
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-pattern-payload-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                .to_string(),
        ),
        ("src/lib.rs", source),
        ("diff.patch", diff),
    ] {
        let path = fixture.0.join(relative);
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {relative}: {error}"))?;
    }
    let output = check_workspace(CheckInput {
        root: fixture.0.clone(),
        diff_file: Some(fixture.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    match output.findings.as_slice() {
        [finding] => Ok(finding.class.clone()),
        findings => Err(format!("{} findings for {body}", findings.len())),
    }
}

#[test]
fn a_pattern_that_fails_on_any_other_value_reads_as_unwrap() -> Result<(), String> {
    for (owner, body) in [
        (RESULT, "let v = f(\"4\").unwrap();\nassert_eq!(v, 12);"),
        (
            RESULT,
            "let Ok(v) = f(\"4\") else { panic!(\"none\") };\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let Some(v) = f(\"4\") else {\n    unreachable!();\n};\nassert_eq!(12, v);",
        ),
        (
            RESULT,
            "match f(\"4\") {\n    Ok(v) => assert_eq!(v, 12),\n    Err(e) => panic!(\"{e}\"),\n}",
        ),
        (
            OPTION,
            "match f(\"4\") {\n    None => panic!(),\n    Some(v) => {\n        assert_eq!(v, 12);\n    }\n}",
        ),
        (
            OPTION,
            "if let Some(v) = f(\"4\") {\n    assert_eq!(v, 12);\n} else {\n    panic!(\"none\");\n}",
        ),
    ] {
        assert_eq!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_pattern_the_test_can_pass_without_earns_nothing() -> Result<(), String> {
    for (owner, body) in [
        (
            OPTION,
            "let Some(v) = f(\"4\") else { return };\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "if let Some(v) = f(\"4\") {\n    assert_eq!(v, 12);\n}",
        ),
        (
            OPTION,
            "if let Some(v) = f(\"4\") {\n    assert_eq!(v, 12);\n} else {\n    println!(\"none\");\n}",
        ),
        (
            RESULT,
            "match f(\"4\") {\n    Ok(v) => assert_eq!(v, 12),\n    Err(_) => {}\n}",
        ),
        (
            RESULT,
            "match f(\"4\") {\n    Ok(v) if v > 0 => assert_eq!(v, 12),\n    _ => panic!(),\n}",
        ),
        (
            OPTION,
            "let Some(v) = f(\"x\") else { panic!(\"{}\", std::process::exit(0)) };\nassert_eq!(v, 12);",
        ),
        // The name stands for another value.
        (
            OPTION,
            "let v = f(\"4\");\nassert!(v.is_some());\nmatch Some(12) {\n    Some(v) => assert_eq!(v, 12),\n    None => panic!(),\n}",
        ),
        (
            OPTION,
            "let Some(v) = f(\"4\") else { panic!() };\nlet v = v / v * 12;\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let Some(mut v) = f(\"4\") else { panic!() };\nv = 12;\nassert_eq!(v, 12);",
        ),
        (
            RESULT,
            "match f(\"x\") {\n    Err(v) => assert_eq!(v, \"bad\"),\n    Ok(_) => panic!(),\n}",
        ),
        // Both versions return 0.
        (
            OPTION,
            "let Some(v) = f(\"0\") else { panic!() };\nassert_eq!(v, 0);",
        ),
        (
            RESULT,
            "match f(\"0\") {\n    Ok(v) => assert_eq!(v, 0),\n    Err(e) => panic!(\"{e}\"),\n}",
        ),
        (
            OPTION,
            "if let Some(v) = f(\"0\") {\n    assert_eq!(v, 0);\n} else {\n    panic!();\n}",
        ),
    ] {
        assert_ne!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

/// `Some(w)` in a pattern beside the check names a variant, not a value that
/// the expected payload could come from.
#[test]
fn a_pattern_of_another_value_leaves_the_check_its_credit() -> Result<(), String> {
    for (owner, body) in [
        (OPTION, "let Some(w) = Some(1) else { panic!() };"),
        (OPTION, "if let Some(w) = Some(1) {\n    assert!(w > 0);\n}"),
        (
            RESULT,
            "let Ok(w) = \"1\".parse::<u32>() else { panic!() };",
        ),
    ] {
        for check in [
            "let v = f(\"4\").unwrap();\nassert_eq!(v, 12);",
            "assert_eq!(f(\"4\").unwrap(), 12);",
        ] {
            let body = format!("{body}\n{check}");
            assert_eq!(class(owner, &body)?, ExposureClass::Exposed, "{body}");
        }
    }
    let itself =
        "let Some(w) = f(\"4\") else { panic!() };\nlet v = f(\"4\").unwrap();\nassert_eq!(v, w);";
    assert_ne!(class(OPTION, itself)?, ExposureClass::Exposed, "{itself}");
    Ok(())
}
