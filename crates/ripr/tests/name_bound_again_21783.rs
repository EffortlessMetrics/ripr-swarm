//! #21783: a test that binds the name of its result again (`let v = f(4); ..;
//! let v = f(5); ..`) has one variable per `let`, and each exact check reads
//! its own.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NUMBER: (&str, &str) = ("u32", "    let n = s.len() as u32;\n    n * @\n");
const TEXT: (&str, &str) = ("String", "    // The text, repeated.\n    s.repeat(@)\n");
const POINT: (&str, &str) = (
    "Point",
    "    let n = s.len() as u32;\n    Point { x: n, y: n * @ }\n",
);
const RESULT: (&str, &str) = (
    "Result<u32, String>",
    "    let n: u32 = s.parse().map_err(|_| \"bad\".to_string())?;\n    Ok(n * @)\n",
);
const OPTION: (&str, &str) = (
    "Option<u32>",
    "    let n: u32 = s.parse().ok()?;\n    Some(n * @)\n",
);

/// The class of `n * 2` to `n * 3` in what `f` returns under a test with this `body`.
fn class((ty, owner): (&str, &str), body: &str) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let source = format!(
        "#[derive(Debug, Clone, PartialEq)]\npub struct Point {{ pub x: u32, pub y: u32 }}\npub fn f(s: &str) -> {ty} {{\n{}}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn exact() {{\n        {body}\n    }}\n}}\n",
        owner.replace('@', "3")
    );
    let line = owner.lines().last().ok_or("no owner")?;
    let diff = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,1 +5,1 @@\n-{}\n+{}\n",
        line.replace('@', "2"),
        line.replace('@', "3")
    );
    let fixture = Fixture(std::env::temp_dir().join(format!(
        "ripr-name-bound-again-{}-{}",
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
    // A changed field has a finding of its own beside the returned value's.
    let mut classes = output.findings.iter().map(|finding| &finding.class);
    let exposed = classes
        .clone()
        .find(|class| **class == ExposureClass::Exposed);
    exposed
        .or_else(|| classes.next())
        .cloned()
        .ok_or_else(|| format!("no finding for {body}"))
}

#[test]
fn each_check_reads_the_variable_of_its_own_let() -> Result<(), String> {
    for (owner, body) in [
        (
            NUMBER,
            "let v = f(\"1234\");\nassert_eq!(v, 12);\nlet v = f(\"12345\");\nassert_eq!(v, 15);",
        ),
        (
            NUMBER,
            "{\n    let v = f(\"1234\");\n    assert_eq!(v, 12);\n}\n{\n    let v = f(\"12345\");\n    assert_eq!(v, 15);\n}",
        ),
        (
            NUMBER,
            "let v = 3;\nassert_eq!(v, 3);\nlet v = f(\"1234\");\nassert_eq!(v, 12);",
        ),
        // The first check fails on the old version, the second on neither.
        (
            NUMBER,
            "let v = f(\"1234\");\nassert_eq!(v, 12);\nlet v = f(\"\");\nassert_eq!(v, 0);",
        ),
        (
            NUMBER,
            "let v = f(\"1234\");\nassert_eq!(v, 12);\nlet (v, w) = (1, 2);\nassert_eq!(v + w, 3);",
        ),
        (
            TEXT,
            "let v = f(\"a\");\nassert_eq!(v, \"aaa\");\nlet v = f(\"b\");\nassert_eq!(v, \"bbb\");",
        ),
        (
            OPTION,
            "let v = f(\"4\");\nassert_eq!(v, Some(12));\nlet v = f(\"5\");\nassert_eq!(v, Some(15));",
        ),
        (
            OPTION,
            "let r = f(\"4\");\nlet v = r.unwrap();\nassert_eq!(v, 12);\nlet r = f(\"5\");\nlet v = r.unwrap();\nassert_eq!(v, 15);",
        ),
        (
            RESULT,
            "let Ok(v) = f(\"4\") else { panic!() };\nassert_eq!(v, 12);\nlet Ok(v) = f(\"5\") else { panic!() };\nassert_eq!(v, 15);",
        ),
        (
            POINT,
            "let p = f(\"1234\");\nassert_eq!(p, Point { x: 4, y: 12 });\nlet p = f(\"12\");\nassert_eq!(p, Point { x: 2, y: 6 });",
        ),
    ] {
        assert_eq!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_check_of_another_variable_earns_nothing() -> Result<(), String> {
    for (owner, body) in [
        // The variable that the assertion reads never came from `f`.
        (
            NUMBER,
            "let v = f(\"1234\");\nassert!(v > 0);\nlet v = 12;\nassert_eq!(v, 12);",
        ),
        (
            NUMBER,
            "let v = f(\"1234\");\nassert!(v > 0);\nlet v = v / v * 12;\nassert_eq!(v, 12);",
        ),
        (
            NUMBER,
            "let v = 12;\n{\n    let v = f(\"1234\");\n    assert!(v > 0);\n}\nassert_eq!(v, 12);",
        ),
        (
            NUMBER,
            "let v = f(\"1234\");\nassert!(v > 0);\nlet (v, w) = (12, 2);\nassert!(w > 0);\nassert_eq!(v, 12);",
        ),
        (
            NUMBER,
            "let v = f(\"1234\");\nassert!(v > 0);\nif let Some(v) = Some(12) {\n    assert_eq!(v, 12);\n}",
        ),
        (
            NUMBER,
            "let v = f(\"1234\");\nassert!(v > 0);\nlet mut v = v;\nv = 12;\nassert_eq!(v, 12);",
        ),
        // Whether the second `let` is compiled is not known.
        (
            NUMBER,
            "let v = 12;\nassert_eq!(v, 12);\n#[cfg(any())]\nlet v = f(\"1234\");\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let r = f(\"4\");\nassert!(r.is_some());\nlet r = Some(12);\nlet v = r.unwrap();\nassert_eq!(v, 12);",
        ),
        // Both versions return 0 every time.
        (
            NUMBER,
            "let v = f(\"\");\nassert_eq!(v, 0);\nlet v = f(\"\");\nassert_eq!(v, 0);",
        ),
        (
            OPTION,
            "let v = f(\"0\").unwrap();\nassert_eq!(v, 0);\nlet v = f(\"0\").unwrap();\nassert_eq!(v, 0);",
        ),
    ] {
        assert_ne!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
