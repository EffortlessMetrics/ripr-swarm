//! #21785: a returned list that a test keeps in a local and compares with
//! `vec![..]` is checked as exactly as in one line.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const LIST: (&str, &str) = (
    "Vec<usize>",
    "    // Counts up.\n    (0..s.len() * @).collect()\n",
);

/// The class of `n * 2` to `n * 3` in what `f` returns under a test with this `body`.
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
        "ripr-bound-list-{}-{}",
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
fn a_bound_list_compared_with_vec_is_an_exact_check() -> Result<(), String> {
    for (owner, body) in [
        (LIST, "assert_eq!(f(\"a\"), vec![0, 1, 2]);"),
        (LIST, "let v = f(\"a\");\nassert_eq!(v, vec![0, 1, 2]);"),
        (LIST, "let v = f(\"a\");\nassert_eq!(vec![0, 1, 2], v);"),
        (
            LIST,
            "let v = f(\"a\");\nassert_ne!(v, vec![]);\nassert!(!v.is_empty());\nassert_eq!(v, vec![0, 1, 2]);",
        ),
        (
            LIST,
            "let v = f(\"a\");\nassert_eq!(v, vec![0, 1, 2]);\nlet v = f(\"\");\nassert_eq!(v, vec![]);",
        ),
    ] {
        assert_eq!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}

#[test]
fn a_list_that_cannot_tell_the_versions_apart_earns_nothing() -> Result<(), String> {
    for (owner, body) in [
        // Both versions return an empty list.
        (LIST, "let v = f(\"\");\nassert_eq!(v, vec![]);"),
        // The expected list holds the result itself.
        (
            LIST,
            "let v = f(\"a\");\nassert_eq!(v, vec![v[0], v[1], v[2]]);",
        ),
        (LIST, "let v = f(\"a\");\nassert_ne!(v, vec![7]);"),
        (
            LIST,
            "let mut v = f(\"a\");\nv.truncate(1);\nassert_eq!(v, vec![0]);",
        ),
        (LIST, "let v = f(\"a\");\nassert_eq!(v, my_list![0, 1, 2]);"),
        (
            LIST,
            "let want = f(\"a\");\nlet v = f(\"a\");\nassert_eq!(v, vec![want[0], 1, 2]);",
        ),
    ] {
        assert_ne!(class(owner, body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
