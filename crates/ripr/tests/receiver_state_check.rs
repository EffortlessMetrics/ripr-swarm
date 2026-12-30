//! Public-API controls for a test that compares the object a changed
//! `&mut self` method leaves behind (RIPR-SPEC-0240, #22603). ripr does not
//! follow the change through the object, so it reports no gap and no credit.

use ripr::{CheckInput, Finding, Mode, OutputFormat, check_workspace};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = r#"pub struct Shelf {
    rows: Vec<u32>,
    index: Vec<u32>,
    label: String,
}

impl Shelf {
    pub fn new(rows: Vec<u32>) -> Self {
        Self { rows, index: Vec::new(), label: String::from("a") }
    }

    pub fn settle(&mut self, limit: u32) {
        self.rows.retain(|row| *row < limit);
        self.index.clone_from(&self.rows);
    }

    pub fn first(&self) -> u32 {
        self.rows[0]
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}
"#;

const CHANGED: &str = "        self.rows.retain(|row| *row < limit);";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(source: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let this = Self {
            root: std::env::temp_dir().join(format!(
                "ripr-receiver-state-{}-{}",
                std::process::id(),
                SEQUENCE.fetch_add(1, Ordering::Relaxed)
            )),
        };
        let line = source
            .lines()
            .position(|line| line == CHANGED)
            .ok_or("premise: the changed line is in the source")?
            + 1;
        this.write(
            "Cargo.toml",
            "[package]\nname = \"shelf\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )?;
        this.write("src/lib.rs", source)?;
        this.write(
            "tests/shelf.rs",
            &format!("use shelf::Shelf;\n\n#[test]\nfn settles() {{\n{test}}}\n"),
        )?;
        this.write(
            "diff.patch",
            &format!(
                "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},0 +{line},1 @@\n+{CHANGED}\n",
            )
            .replace(&format!("-{line},0"), &format!("-{},0", line - 1)),
        )?;
        Ok(this)
    }

    fn write(&self, file: &str, text: &str) -> Result<(), String> {
        let path = self.root.join(file);
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("write {file}: {error}"))
    }

    fn findings(&self) -> Result<Vec<Finding>, String> {
        Ok(check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?
        .findings)
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class and the limit of the changed call.
fn read(source: &str, test: &str) -> Result<(String, Option<String>), String> {
    let findings = TempRepo::create(source, test)?.findings()?;
    let mut calls = findings
        .iter()
        .filter(|finding| finding.probe.family.as_str() == "call_deletion");
    let (Some(finding), None) = (calls.next(), calls.next()) else {
        return Err(format!("premise: one call finding, got {findings:?}"));
    };
    if finding.class.as_str() == "static_unknown" {
        let next = finding.recommended_next_step.as_deref().unwrap_or_default();
        if !next.contains("`settles` (tests/shelf.rs:") {
            return Err(format!("the next step names the assertion: {next}"));
        }
    }
    Ok((
        finding.class.as_str().to_string(),
        finding
            .static_limit_kind
            .as_ref()
            .map(|kind| kind.as_str().to_string()),
    ))
}

const MADE: &str = "    let mut shelf = Shelf::new(vec![1, 7]);\n    shelf.settle(5);\n";

fn unknown() -> (String, Option<String>) {
    (
        "static_unknown".to_string(),
        Some("rust_receiver_state_unresolved".to_string()),
    )
}

#[test]
fn an_exact_check_of_the_changed_object_is_not_called_a_gap() -> Result<(), String> {
    for check in [
        "    assert_eq!(shelf.first(), 1);\n",
        // A count beside it, and a helper that reads the object.
        "    assert_eq!(shelf.len(), 1);\n    assert_eq!(shelf.first(), 1);\n",
        "    assert_eq!(rows_of(&shelf), [1]);\n",
    ] {
        assert_eq!(
            read(SOURCE, &format!("{MADE}{check}"))?,
            unknown(),
            "{check}"
        );
    }
    Ok(())
}

#[test]
fn a_check_of_something_else_keeps_the_gap() -> Result<(), String> {
    for check in [
        // No check, a count, a field the method does not touch.
        "",
        "    assert_eq!(shelf.len(), 1);\n",
        "    assert_eq!(shelf.label(), \"a\");\n",
        // Weaker than exact.
        "    assert!(shelf.first() > 0);\n",
        // Another object, and an object that changed again.
        "    let other = Shelf::new(vec![1]);\n    assert_eq!(other.first(), 1);\n",
        "    shelf = Shelf::new(vec![1]);\n    assert_eq!(shelf.first(), 1);\n",
        "    let shelf = Shelf::new(vec![1]);\n    assert_eq!(shelf.first(), 1);\n",
        // A check that may not run.
        "    if ready() {\n        assert_eq!(shelf.first(), 1);\n    }\n",
    ] {
        let (class, limit) = read(SOURCE, &format!("{MADE}{check}"))?;
        assert_ne!(
            limit.as_deref(),
            Some("rust_receiver_state_unresolved"),
            "{check}: {class}"
        );
    }
    // The check runs before the call, and a call in a branch.
    for test in [
        "    let mut shelf = Shelf::new(vec![1, 7]);\n    assert_eq!(shelf.first(), 1);\n    shelf.settle(5);\n",
        "    let mut shelf = Shelf::new(vec![1, 7]);\n    if ready() {\n        shelf.settle(5);\n    }\n    assert_eq!(shelf.first(), 1);\n",
    ] {
        assert_ne!(read(SOURCE, test)?.1, unknown().1, "{test}");
    }
    Ok(())
}

#[test]
fn a_method_that_returns_a_value_keeps_the_gap() -> Result<(), String> {
    let returns = SOURCE
        .replace("limit: u32) {", "limit: u32) -> usize {")
        .replace(
            "clone_from(&self.rows);",
            "clone_from(&self.rows);\n        self.rows.len()",
        );
    let test = format!("{MADE}    assert_eq!(shelf.first(), 1);\n");
    assert_ne!(read(&returns, &test)?.1, unknown().1);
    let generic = SOURCE.replace(
        "settle(&mut self, limit: u32) {",
        "settle<F: Fn(u32) -> u32>(&mut self, limit: u32, keep: F) where F: Copy {",
    );
    assert_eq!(read(&generic, &test)?, unknown());
    Ok(())
}
