//! A test local annotated with a type path through its crate
//! (`let mut file: demo::File = ..`) types the receiver of the methods the
//! test calls on it, as the imported name does, when that path is established
//! as the workspace's one type of the name (#22588; RIPR-SPEC-0005).

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = "[package]\nname = 'demo'\nversion = '0.0.0'\nedition = '2024'\n";
const ROOT: &str = "pub mod file;\npub use file::File;\n";
const LIBRARY: &str = "#[derive(Default)]\npub struct File { pub v: usize }\nimpl File {\n    pub fn plain(&mut self, n: usize) -> usize {\n        n + 2\n    }\n}\n";
const BORROWING: &str = "#[derive(Default)]\npub struct File<'a> { pub v: Option<&'a str> }\nimpl File<'_> {\n    pub fn plain(&mut self, n: usize) -> usize {\n        n + 2\n    }\n}\n";

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The class of the changed `n + 2` in `library_file`, and why the test
/// `reads` misses it, if it does.
fn verdict(library_file: &str, files: &[(&str, &str)]) -> Result<(String, Option<String>), String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-crate-path-annotation-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )));
    let diff = format!(
        "diff --git a/{library_file} b/{library_file}\n--- a/{library_file}\n+++ b/{library_file}\n@@ -5 +5 @@\n-        n + 1\n+        n + 2\n"
    );
    for (name, source) in files
        .iter()
        .copied()
        .chain([("change.diff", diff.as_str())])
    {
        let target = scratch.0.join(name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(target, source).map_err(|error| error.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("change.diff")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: serde_json::Value =
        serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
            .map_err(|error| error.to_string())?;
    let findings = json["findings"].as_array().ok_or("missing findings")?;
    let [finding] = findings.as_slice() else {
        return Err(format!("expected one finding: {json}"));
    };
    let miss = finding["related_tests"]
        .as_array()
        .and_then(|tests| tests.iter().find(|test| test["name"] == "reads"))
        .and_then(|test| test["miss"].as_str())
        .map(str::to_string);
    let class = finding["classification"].as_str().unwrap_or_default();
    Ok((class.to_string(), miss))
}

fn test(imports: &str, body: &str) -> String {
    format!("{imports}#[test]\nfn reads() {{\n    {body}\n    assert_eq!(file.plain(1), 3);\n}}\n")
}

#[test]
fn an_annotation_through_the_crate_types_the_receiver() -> Result<(), String> {
    for (label, library, body) in [
        (
            "plain",
            LIBRARY,
            "let mut file: demo::File = Default::default();",
        ),
        (
            "reference",
            LIBRARY,
            "let file: &mut demo::File = &mut Default::default();",
        ),
        (
            "generic arguments",
            BORROWING,
            "let mut file: demo::File<'_> = Default::default();",
        ),
        (
            "elided lifetime",
            BORROWING,
            "let mut file: demo::File = Default::default();",
        ),
    ] {
        let source = test("", body);
        let (class, miss) = verdict(
            "src/file.rs",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", ROOT),
                ("src/file.rs", library),
                ("tests/reads.rs", &source),
            ],
        )?;
        assert_eq!(class, "exposed", "{label}: {miss:?}");
    }
    Ok(())
}

#[test]
fn a_workspace_member_and_another_packages_test_read_the_same() -> Result<(), String> {
    let source = test("", "let mut file: demo::File = Default::default();");
    let member = [
        (
            "Cargo.toml",
            "[workspace]\nmembers = ['demo', 'user']\nresolver = '3'\n",
        ),
        ("demo/Cargo.toml", MANIFEST),
        ("demo/src/lib.rs", ROOT),
        ("demo/src/file.rs", LIBRARY),
        (
            "user/Cargo.toml",
            "[package]\nname = 'user'\nversion = '0.0.0'\nedition = '2024'\n[dependencies]\ndemo = { path = '../demo' }\n",
        ),
        ("user/src/lib.rs", ""),
    ];
    for file in ["demo/tests/reads.rs", "user/tests/reads.rs"] {
        let mut files = member.to_vec();
        files.push((file, source.as_str()));
        let (class, miss) = verdict("demo/src/file.rs", &files)?;
        assert_eq!(class, "exposed", "{file}: {miss:?}");
    }
    Ok(())
}

#[test]
fn a_path_that_may_name_another_type_is_not_credited() -> Result<(), String> {
    const TWO: &str = "pub mod file;\npub mod other { #[derive(Default)] pub struct File; }\npub use other::File;\n";
    let local = "let mut file: demo::File = Default::default();";
    for (label, root, imports, body) in [
        (
            "another crate",
            ROOT,
            "",
            "let mut file: other::File = Default::default();",
        ),
        ("renamed import", ROOT, "use other as demo;\n", local),
        (
            "renamed import in the body",
            ROOT,
            "",
            "use other as demo;\n    let mut file: demo::File = Default::default();",
        ),
        (
            "module of the crate's name",
            ROOT,
            "mod demo { pub use other::File; }\n",
            local,
        ),
        ("two types of the name", TWO, "", local),
    ] {
        let source = test(imports, body);
        let (class, miss) = verdict(
            "src/file.rs",
            &[
                ("Cargo.toml", MANIFEST),
                ("src/lib.rs", root),
                ("src/file.rs", LIBRARY),
                ("tests/reads.rs", &source),
            ],
        )?;
        assert_ne!(class, "exposed", "{label}: {miss:?}");
    }
    Ok(())
}
