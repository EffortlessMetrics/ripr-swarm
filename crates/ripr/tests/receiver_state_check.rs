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
        Self::create_at(source, CHANGED, test)
    }

    fn create_at(source: &str, changed: &str, test: &str) -> Result<Self, String> {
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
            .position(|line| line == changed)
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
                "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{line},0 +{line},1 @@\n+{changed}\n",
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
        // Two statements on one line.
        "    let one = 1; assert_eq!(shelf.first(), one);\n",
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
        "    if ready() { assert_eq!(shelf.first(), 1); }\n",
        // Replaced on the assertion's own line, and inside an assertion.
        "    shelf = Shelf::new(vec![1]); assert_eq!(shelf.first(), 1);\n",
        "    assert!({ shelf = Shelf::new(vec![1]); true });\n    assert_eq!(shelf.first(), 1);\n",
    ] {
        let (class, limit) = read(SOURCE, &format!("{MADE}{check}"))?;
        assert_ne!(
            limit.as_deref(),
            Some("rust_receiver_state_unresolved"),
            "{check}: {class}"
        );
    }
    // The check runs before the call, a call in a branch, and a method of the
    // same name on an object of another type.
    for test in [
        "    #[derive(Debug, PartialEq)]\n    struct Other(u32);\n    impl Other {\n        fn settle(&mut self, limit: u32) {\n            self.0 = limit;\n        }\n    }\n    let mut other = Other(0);\n    other.settle(4);\n    let mut shelf = Shelf::new(vec![1, 7]);\n    shelf.settle(5);\n    assert_eq!(shelf.len(), 1);\n    assert_eq!(other, Other(4));\n",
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
    let unit = SOURCE.replace("limit: u32) {", "limit: u32) -> () {");
    assert_eq!(read(&unit, &test)?, unknown());
    Ok(())
}

#[test]
fn a_change_ripr_does_follow_keeps_its_gap() -> Result<(), String> {
    // The last statement can only write `index`; the test reads `rows`.
    let last = |statement: &str, rest: &str| {
        SOURCE
            .replace("        self.index.clone_from(&self.rows);\n", "")
            .replace(
                CHANGED,
                &format!("        self.rows.truncate(1);\n{CHANGED}"),
            )
            .replace(CHANGED, statement)
            + rest
    };
    let test = format!("{MADE}    assert_eq!(shelf.first(), 1);\n");
    let read_at = |statement: &str, rest: &str| {
        let source = last(statement, rest);
        let findings = TempRepo::create_at(&source, statement, &test)?.findings()?;
        findings
            .iter()
            .find(|finding| finding.probe.family.as_str() == "call_deletion")
            .map(|finding| {
                finding
                    .static_limit_kind
                    .as_ref()
                    .map(|kind| kind.as_str().to_string())
            })
            .ok_or(format!("premise: a call finding, got {findings:?}"))
    };
    let writes = |field: &str| {
        format!("\nfn refresh(shelf: &mut Shelf) {{\n    shelf.{field}.clear();\n}}\n")
    };
    for (statement, rest) in [
        ("        refresh(self);", writes("index")),
        ("        refresh(&mut *self);", writes("index")),
        (
            "        fill(&mut self.index, limit);",
            "\nfn fill(index: &mut Vec<u32>, limit: u32) {\n    index.resize(1, limit);\n}\n"
                .to_string(),
        ),
        ("        self.rows.push(limit);", String::new()),
    ] {
        assert_ne!(read_at(statement, &rest)?, unknown().1, "{statement}");
    }
    // The callee writes the field the test reads, or hands the object on.
    let hands_on = format!(
        "{}\nfn all(shelf: &mut Shelf) {{\n    refresh(shelf);\n}}\n",
        writes("rows")
    );
    for (statement, rest) in [
        ("        refresh(self);", writes("rows")),
        ("        all(self);", hands_on),
    ] {
        assert_eq!(read_at(statement, &rest)?, unknown().1, "{statement}");
    }
    Ok(())
}

#[test]
fn names_outside_ascii_are_read_whole() -> Result<(), String> {
    let test = format!(
        "{MADE}    let \u{e9}shelf = 1;\n    assert_eq!((\u{e9}shelf, shelf.first()), (1, 1));\n"
    );
    assert_eq!(read(SOURCE, &test)?, unknown());
    Ok(())
}
