//! #21782: another assertion that reads the local takes no credit from the
//! exact check of it.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const POINT: (&str, &str) = (
    "Point",
    "    let n = s.len() as u32;\n    Point { x: n, y: n * @ }\n",
);
const TEXT: (&str, &str) = ("String", "    // The text, repeated.\n    s.repeat(@)\n");
const LIST: (&str, &str) = (
    "Vec<usize>",
    "    // Counts up.\n    (0..s.len() * @).collect()\n",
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
        "ripr-second-read-{}-{}",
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
fn another_assertion_on_the_local_takes_no_credit() -> Result<(), String> {
    for (owner, body) in [
        (
            OPTION,
            "let v = f(\"4\").unwrap();\nassert!(v > 0);\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let v = f(\"4\").unwrap();\nassert_eq!(v, 12);\nassert_ne!(v, 8);",
        ),
        (OPTION, "let r = f(\"4\");\nassert_eq!(r.unwrap(), 12);"),
        (
            RESULT,
            "let r = f(\"4\");\nassert!(r.is_ok());\nassert_eq!(r.unwrap(), 12);",
        ),
        (
            RESULT,
            "let r = f(\"4\");\nassert!(r.is_ok());\nassert_eq!(r, Ok(12));",
        ),
        (
            OPTION,
            "let r = f(\"4\");\nassert!(r.is_some());\nlet v = r.unwrap();\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let Some(v) = f(\"4\") else { panic!() };\nassert!(v > 0);\nassert_eq!(v, 12);",
        ),
        (
            TEXT,
            "let v = f(\"a\");\nassert!(!v.is_empty());\nassert_eq!(v, \"aaa\");",
        ),
        (
            TEXT,
            "let a = f(\"a\");\nlet b = f(\"b\");\nassert_eq!(a, \"aaa\");\nassert_eq!(b, \"bbb\");",
        ),
        (
            LIST,
            "let v = f(\"a\");\nassert_eq!(v[0], 0);\nassert_eq!(v, [0, 1, 2]);",
        ),
        (
            POINT,
            "let p = f(\"1234\");\nassert_eq!(p.x, 4);\nassert_eq!(p, Point { x: 4, y: 12 });",
        ),
    ] {
        assert_eq!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn any_other_use_of_the_local_keeps_the_reading() -> Result<(), String> {
    for (owner, body) in [
        (
            OPTION,
            "let v = f(\"4\").unwrap();\nassert!(v > 0);\nassert!(v < 90);",
        ),
        (
            OPTION,
            "let v = f(\"4\").unwrap();\nassert!(v > 0);\nassert_eq!(v, v / 12 * 12);",
        ),
        (
            OPTION,
            "let v = f(\"4\").unwrap();\nassert!(v > 0);\nlet v = v / v * 12;\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let mut v = f(\"4\").unwrap();\nassert!(v > 0);\nv = 12;\nassert_eq!(v, 12);",
        ),
        (
            OPTION,
            "let r = f(\"4\");\nassert!(r.is_some());\nassert_eq!(r.map(|_| 12), Some(12));",
        ),
        (
            OPTION,
            "let r = f(\"4\");\nassert!(r.is_some());\nassert_eq!(r.or(Some(1)).is_some(), true);",
        ),
        (
            POINT,
            "let p = f(\"1234\");\nlet y = p.y;\nassert_eq!(p.x, 4);\nassert_eq!(p, Point { x: 4, y });",
        ),
        (
            TEXT,
            "let v = f(\"a\");\nassert!(!v.is_empty());\nlet v = v.replace('a', \"b\");\nassert_eq!(v, \"bbb\");",
        ),
        (
            TEXT,
            "let mut v = f(\"a\");\nassert!(!v.is_empty());\nv = \"aaa\".into();\nassert_eq!(v, \"aaa\");",
        ),
        // Both versions return the same.
        (
            TEXT,
            "let v = f(\"\");\nassert!(v.is_empty());\nassert_eq!(v, \"\");",
        ),
        (
            OPTION,
            "let v = f(\"0\").unwrap();\nassert!(v < 9);\nassert_eq!(v, 0);",
        ),
        (
            OPTION,
            "let r = f(\"0\");\nassert!(r.is_some());\nassert_eq!(r.unwrap(), 0);",
        ),
        (
            POINT,
            "let p = f(\"\");\nassert_eq!(p.x, 0);\nassert_eq!(p, Point { x: 0, y: 0 });",
        ),
    ] {
        assert_ne!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
