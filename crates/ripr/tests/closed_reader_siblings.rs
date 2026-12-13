//! Public-path controls: the closed readers behind the bare-call scalar pin,
//! the tuple-struct operand gate and the guard-return pin must not pair the
//! old changed line with the new owner's other lines.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// One owner body line: `' '` context, `'-'` removed, `'+'` added.
type Row = (char, &'static str);

struct Shape {
    prelude: &'static str,
    signature: &'static str,
    rows: Vec<Row>,
    assertion: &'static str,
}

impl Shape {
    fn lib(&self) -> String {
        let mut text = String::from(self.prelude);
        text.push_str(self.signature);
        text.push('\n');
        for (kind, line) in &self.rows {
            if *kind != '-' {
                text.push_str(&format!("    {line}\n"));
            }
        }
        text.push_str(&format!(
            "}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        {}\n    }}\n}}\n",
            self.assertion
        ));
        text
    }

    fn start(&self) -> usize {
        self.prelude.lines().count() + 1
    }

    fn patch(&self) -> String {
        let old = self.rows.iter().filter(|(kind, _)| *kind != '+').count() + 2;
        let new = self.rows.iter().filter(|(kind, _)| *kind != '-').count() + 2;
        let mut text = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 1111111..2222222 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -{s},{old} +{s},{new} @@\n {}\n",
            self.signature,
            s = self.start()
        );
        // Git groups a changed block as its removals, then its additions.
        let mut removed = String::new();
        let mut added = String::new();
        for (kind, line) in &self.rows {
            match kind {
                '-' => removed.push_str(&format!("-    {line}\n")),
                '+' => added.push_str(&format!("+    {line}\n")),
                _ => {
                    text.push_str(&removed);
                    text.push_str(&added);
                    removed.clear();
                    added.clear();
                    text.push_str(&format!(" {line}\n"));
                }
            }
        }
        text.push_str(&removed);
        text.push_str(&added);
        text.push_str(" }\n");
        text
    }

    /// The new-side line number of the row at `index` among kept rows.
    fn line_of(&self, text: &str) -> Option<usize> {
        let mut at = self.start() + 1;
        for (kind, line) in &self.rows {
            if *kind == '-' {
                continue;
            }
            if *line == text {
                return Some(at);
            }
            at += 1;
        }
        None
    }
}

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(shape: &Shape) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-closed-siblings-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"siblings\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), shape.lib()).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), shape.patch()).map_err(|error| error.to_string())?;
        Ok(Self { root })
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

/// Class of the single finding on the new result line `result`.
fn class(shape: &Shape, result: &str) -> Result<ExposureClass, String> {
    let repo = TempRepo::create(shape)?;
    let line = shape
        .line_of(result)
        .ok_or_else(|| format!("premise: result line {result:?} in the new owner"))?;
    let findings = repo.findings()?;
    let mut on_line = findings
        .iter()
        .filter(|f| f.probe.location.line == line && f.probe.expression.trim() == result.trim_end_matches(';'));
    match (on_line.next(), on_line.next()) {
        (Some(finding), None) => {
            if std::env::var_os("DUMP_WHY").is_some() {
                println!("  before={:?} why: {:?} | {:?} | {:?}", finding.probe.before, finding.ripr.reveal.discriminate.summary, finding.missing, finding.related_tests.iter().map(|t| (&t.miss, &t.oracle_strength)).collect::<Vec<_>>());
            }
            Ok(finding.class.clone())
        }
        _ => Err(format!(
            "premise: one finding on line {line} for {result:?}; all: {:?}",
            findings
                .iter()
                .map(|f| (f.probe.location.line, f.probe.expression.clone(), f.class.clone()))
                .collect::<Vec<_>>()
        )),
    }
}

#[test]
fn probe_dump() -> Result<(), String> {
    let scalar = |rows: Vec<Row>, assertion| Shape {
        prelude: "",
        signature: "pub fn owner(a: u32) -> Result<u32, u32> {",
        rows,
        assertion,
    };
    let t = |rows: Vec<Row>, assertion| scalar(rows, assertion);
    let cases: Vec<(&str, Shape, &str)> = vec![
        ("A Ok(10)", t(vec![('-', "if a > 5 { return Err(1); }"), ('+', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(10));"), "Ok(a - 1)"),
        ("A Ok(8)", t(vec![('-', "if a > 5 { return Err(1); }"), ('+', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(8));"), "Ok(a - 1)"),
        ("A Ok(3)", t(vec![('-', "if a > 5 { return Err(1); }"), ('+', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(3));"), "Ok(a - 1)"),
        ("A Err(1)", t(vec![('-', "if a > 5 { return Err(1); }"), ('+', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Err(1));"), "Ok(a - 1)"),
        ("B Ok(10)", t(vec![('-', "if a > 20 { return Err(1); }"), ('+', "if a > 5 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(10));"), "Ok(a - 1)"),
        ("B Ok(8)", t(vec![('-', "if a > 20 { return Err(1); }"), ('+', "if a > 5 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(8));"), "Ok(a - 1)"),
        ("B Ok(3)", t(vec![('-', "if a > 20 { return Err(1); }"), ('+', "if a > 5 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(3));"), "Ok(a - 1)"),
        ("B Err(1)", t(vec![('-', "if a > 20 { return Err(1); }"), ('+', "if a > 5 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Err(1));"), "Ok(a - 1)"),
        ("D Ok(10)", t(vec![(' ', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(10));"), "Ok(a - 1)"),
        ("D Ok(8)", t(vec![(' ', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(8));"), "Ok(a - 1)"),
        ("D Ok(3)", t(vec![(' ', "if a > 20 { return Err(1); }"), ('-', "Ok(a + 1)"), ('+', "Ok(a - 1)")], "assert_eq!(owner(9), Ok(3));"), "Ok(a - 1)"),
    ];
    for (name, shape, result) in cases {
        println!("{name}: {:?}", class(&shape, result));
    }
    Ok(())
}
