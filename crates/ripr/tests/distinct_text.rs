//! #22858: a new fixed text reads `exposed` when one check of a test needs it
//! and nothing else in the workspace can supply it, however far the changed
//! line is from the call in the test. Every row was run with `cargo test`: the
//! rows that are credited fail without the changed line.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A rule behind a trait object: no call path leads from `run` to the text.
/// `@` stands for the changed line.
const BEHIND_A_TRAIT: &str = r#"use std::fmt;
pub enum E { Drop, Other(u32) }
impl fmt::Display for E {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
@
            E::Other(n) => write!(f, "other {n}"),
        }
    }
}
pub trait Rule { fn check(&self, s: &str) -> Result<(), E>; }
pub struct A;
impl Rule for A {
    fn check(&self, s: &str) -> Result<(), E> {
        if s.len() > 3 {
            return Err(E::Drop);
        }
        Err(E::Other(s.len() as u32))
    }
}
pub fn rules() -> Vec<Box<dyn Rule>> { vec![Box::new(A)] }
pub fn run(s: &str) -> String {
    for r in rules() {
        if let Err(e) = r.check(s) {
            return format!("error: {e}");
        }
    }
    String::new()
}
"#;

const ERRORS: &str = r#"#[derive(Debug)]
pub struct Er { pub code: u32, pub m: String }
impl Er { pub fn new(code: u32, m: &str) -> Self { Er { code, m: m.to_string() } } }
pub fn run(s: &str) -> Result<u32, Er> {
    let n = s.len() as u32;
    if n > 3 {
@
    }
    Ok(n)
}
"#;

#[derive(Clone, Copy)]
struct Row<'a> {
    name: &'static str,
    source: &'static str,
    old: &'static str,
    new: &'static str,
    /// What stands in the test module before the test.
    beside: &'static str,
    gate: &'static str,
    attributes: &'static str,
    body: &'static str,
    files: &'a [(&'static str, &'static str)],
}

const ROW: Row<'static> = Row {
    name: "",
    source: BEHIND_A_TRAIT,
    old: r#"E::Drop => write!(f, "bad"),"#,
    new: r#"E::Drop => write!(f, "formatting would drop a comment"),"#,
    beside: "",
    gate: "#[cfg(test)]",
    attributes: "#[test]",
    body: r#"assert_eq!(run("long"), "error: formatting would drop a comment");"#,
    files: &[],
};

const fn body(name: &'static str, body: &'static str) -> Row<'static> {
    Row { name, body, ..ROW }
}

/// The class of every finding on the changed line.
fn classes(row: &Row<'_>) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-distinct-text-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (above, below) = row
        .source
        .split_once('@')
        .ok_or_else(|| format!("{}: no changed line", row.name))?;
    let below = format!(
        "{below}{}\nmod tests {{\n    use super::*;\n{}\n    {}\n    fn t() {{\n        {}\n    }}\n}}\n",
        row.gate, row.beside, row.attributes, row.body
    );
    let count = |text: &str| text.lines().count();
    let marked = |sign: char, text: &str| -> String {
        text.lines().map(|line| format!("{sign}{line}\n")).collect()
    };
    let below = below.trim_start_matches('\n');
    let around = count(above) + count(below);
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{}{}{}{}",
        around + count(row.old),
        around + count(row.new),
        marked(' ', above),
        marked('-', row.old),
        marked('+', row.new),
        marked(' ', below)
    );
    let library = format!("{above}{}\n{below}", row.new);
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", &library),
        ("diff.patch", &patch),
    ]
    .into_iter()
    .chain(row.files.iter().copied())
    {
        let path = repo.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&repo.0))
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| error.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: repo.0.clone(),
        base: None,
        diff_file: Some(repo.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    if findings.is_empty() {
        return Err(format!("{}: the changed line has no finding", row.name));
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

fn require(rows: &[Row<'_>], exposed: bool) -> Result<(), String> {
    let mut wrong = Vec::new();
    for row in rows {
        let classes = classes(row)?;
        if classes.contains(&ExposureClass::Exposed) != exposed {
            wrong.push(format!("{}: {classes:?}", row.name));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}

#[test]
fn a_check_that_needs_the_new_text_notices_the_line() -> Result<(), String> {
    require(
        &[
            Row {
                name: "assert_eq",
                ..ROW
            },
            body(
                "the text on the left",
                r#"assert_eq!("error: formatting would drop a comment", run("long"));"#,
            ),
            body(
                "an owned text",
                r#"assert_eq!(run("long"), String::from("error: formatting would drop a comment"));"#,
            ),
            body(
                "contains",
                r#"let out = run("long");
        assert!(out.contains("formatting would drop a comment"), "{out}");"#,
            ),
            body(
                "contains a part",
                r#"assert!(run("long").contains("would drop a comment"));"#,
            ),
            body(
                "==",
                r#"assert!(run("long") == "error: formatting would drop a comment");"#,
            ),
            Row {
                name: "should_panic",
                attributes: r#"#[test]
    #[should_panic(expected = "formatting would drop a comment")]"#,
                body: r#"panic!("{}", run("long"));"#,
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn the_text_is_read_in_other_kinds_of_lines() -> Result<(), String> {
    const FAILS: &str = "pub fn run(s: &str) -> Result<u32, String> {\n    let n = s.len() as u32;\n    if n > 3 {\n@\n    }\n    Ok(n)\n}\n";
    const PUSHES: &str = "pub fn run(n: &str) -> String {\n    let mut out = String::new();\n    if n.len() > 1 {\n@\n    }\n    out\n}\n";
    let checked = r#"assert_eq!(run("long"), Err("formatting would drop a comment".to_string()));"#;
    require(
        &[
            Row {
                name: "return",
                source: FAILS,
                old: r#"return Err("bad".to_string());"#,
                new: r#"return Err("formatting would drop a comment".to_string());"#,
                body: checked,
                ..ROW
            },
            Row {
                name: "over several lines",
                source: FAILS,
                old: r#"return Err("bad".to_string());"#,
                new: "return Err(\n    \"formatting would drop a comment\".to_string(),\n);",
                body: checked,
                ..ROW
            },
            Row {
                name: "a template compared whole",
                source: FAILS,
                old: r#"return Err("bad".to_string());"#,
                new: r#"return Err(format!("formatting would drop a comment at {}", n));"#,
                body: r#"assert_eq!(run("long"), Err("formatting would drop a comment at 4".to_string()));"#,
                ..ROW
            },
            Row {
                name: "an argument",
                source: PUSHES,
                old: r#"out.push_str("bad");"#,
                new: r#"out.push_str("formatting would drop a comment");"#,
                body: r#"assert!(run("long").contains("formatting would drop a comment"));"#,
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn a_check_that_may_not_run_or_does_not_need_the_text_says_nothing() -> Result<(), String> {
    const CHECK: &str = ROW.body;
    require(
        &[
            body(
                "negated",
                r#"assert!(!run("lo").contains("formatting would drop a comment"));"#,
            ),
            body(
                "assert_ne",
                r#"assert_ne!(run("lo"), "error: formatting would drop a comment");"#,
            ),
            body(
                "one of two",
                r#"assert!(run("lo").contains("formatting would drop a comment") || run("lo").contains("other"));"#,
            ),
            body(
                "in a branch",
                r#"if run("lo").is_empty() {
            assert_eq!(run("long"), "error: formatting would drop a comment");
        }"#,
            ),
            body(
                "in a loop",
                r#"for s in Vec::<&str>::new() {
            assert_eq!(run(s), "error: formatting would drop a comment");
        }"#,
            ),
            body(
                "in a closure",
                r#"let _f = || {
            assert_eq!(run("long"), "error: formatting would drop a comment");
        };"#,
            ),
            body(
                "after a return",
                r#"if std::env::var("NOPE").is_err() { return; }
        assert_eq!(run("long"), "error: formatting would drop a comment");"#,
            ),
            body(
                "a debug check",
                r#"debug_assert_eq!(run("long"), "error: formatting would drop a comment");"#,
            ),
            body(
                "a comment",
                r#"assert_eq!(run("lo"), "error: other 2"); // formatting would drop a comment"#,
            ),
            body("too short", r#"assert!(run("long").contains("drop"));"#),
            Row {
                name: "ignored",
                attributes: "#[test]\n    #[ignore]",
                body: CHECK,
                ..ROW
            },
            Row {
                name: "another platform",
                attributes: "#[test]\n    #[cfg(windows)]",
                body: CHECK,
                ..ROW
            },
            Row {
                name: "a module of another platform",
                gate: "#[cfg(all(test, windows))]",
                body: CHECK,
                ..ROW
            },
            Row {
                name: "a macro of the same name",
                beside: "    macro_rules! assert_eq { ($a:expr, $b:expr) => { let _ = ($a, $b); } }",
                body: r#"assert_eq!(run("lo"), "error: formatting would drop a comment");"#,
                ..ROW
            },
            Row {
                name: "a file no module names",
                gate: "#[cfg(any())]",
                files: &[(
                    "src/dead.rs",
                    "#[test]\nfn t() {\n    assert_eq!(crate::run(\"long\"), \"error: formatting would drop a comment\");\n}\n",
                )],
                ..ROW
            },
        ],
        false,
    )
}

#[test]
fn a_text_with_another_source_says_nothing() -> Result<(), String> {
    const PINS_OTHER: &str = r#"assert_eq!(other(), "formatting would drop a comment");"#;
    require(
        &[
            body(
                "a literal against itself",
                r#"let e = "formatting would drop a comment";
        assert_eq!(e, "formatting would drop a comment");"#,
            ),
            body(
                "two halves joined",
                r#"let x = ["formatting would", "drop a comment"].join(" ");
        assert_eq!(x, "formatting would drop a comment");"#,
            ),
            body(
                "single words joined",
                r#"let w = vec!["formatting", "would", "drop", "a", "comment"];
        assert_eq!(w.join(" "), "formatting would drop a comment");"#,
            ),
            body(
                "another case",
                r#"assert_eq!("FORMATTING WOULD DROP A COMMENT".to_lowercase(), "formatting would drop a comment");"#,
            ),
            body(
                "underscores replaced",
                r#"assert_eq!("formatting_would_drop_a_comment".replace('_', " "), "formatting would drop a comment");"#,
            ),
            Row {
                name: "a helper of the tests",
                beside: r#"    fn other() -> String { "formatting would drop a comment".to_string() }"#,
                body: PINS_OTHER,
                ..ROW
            },
            Row {
                name: "a template of the tests",
                beside: r#"    fn other() -> String { format!("formatting would {} a comment", "drop") }"#,
                body: PINS_OTHER,
                ..ROW
            },
            Row {
                name: "parts in a constant",
                beside: r#"    fn other() -> &'static str { concat!("formatting would ", "drop a comment") }"#,
                body: PINS_OTHER,
                ..ROW
            },
            Row {
                name: "words of a macro",
                beside: r#"    fn other() -> String { stringify!(formatting would drop a comment).to_string() }"#,
                body: PINS_OTHER,
                ..ROW
            },
            Row {
                name: "a data file",
                body: r#"assert_eq!(include_str!("m.txt").trim(), "formatting would drop a comment");"#,
                files: &[("src/m.txt", "formatting would drop a comment\n")],
                ..ROW
            },
            Row {
                name: "a text the diff moves",
                old: r#"E::Drop => { let m = "formatting would drop a comment"; write!(f, "{m}") }"#,
                ..ROW
            },
            Row {
                name: "a text of the standard library",
                new: r#"E::Drop => write!(f, "invalid digit found in string"),"#,
                body: r#"assert!("x".parse::<u8>().unwrap_err().to_string().contains("invalid digit found in string"));"#,
                ..ROW
            },
        ],
        false,
    )
}

/// The check reads the text alone, so a line that changes something else with
/// it stays open.
#[test]
fn a_line_that_changes_more_than_the_text_stays_open() -> Result<(), String> {
    let row = Row {
        source: ERRORS,
        body: r#"assert_eq!(run("long").unwrap_err().m, "formatting would drop a comment");"#,
        ..ROW
    };
    require(
        &[
            Row {
                name: "a number beside it",
                old: r#"return Err(Er::new(400, "bad"));"#,
                new: r#"return Err(Er::new(404, "formatting would drop a comment"));"#,
                ..row
            },
            Row {
                name: "a value beside it",
                old: r#"return Err(Er::new(n, "bad"));"#,
                new: r#"return Err(Er::new(n * n, "formatting would drop a comment"));"#,
                ..row
            },
            Row {
                name: "the rest of a template",
                source: BEHIND_A_TRAIT,
                new: r#"E::Drop => write!(f, "formatting would drop a comment at {}", 4),"#,
                body: r#"assert!(run("long").contains("formatting would drop a comment"));"#,
                ..ROW
            },
        ],
        false,
    )
}

/// The program and snapshot checks stand in `tests/`, far from the changed
/// function; the crates themselves are not needed to read the call.
#[test]
fn a_program_or_a_snapshot_check_needs_the_text() -> Result<(), String> {
    const TRAIT: &str = "pub trait R { fn c(&self) -> String; }\npub struct A;\nimpl R for A {\n    fn c(&self) -> String {\n@\n    }\n}\npub fn all() -> Vec<Box<dyn R>> { vec![Box::new(A)] }\npub fn run() -> String { all().iter().map(|r| r.c()).collect() }\n";
    const MAIN: (&str, &str) = (
        "src/main.rs",
        "fn main() { eprintln!(\"{}\", demo::run()); }\n",
    );
    let base = Row {
        source: TRAIT,
        old: r#""bad".to_string()"#,
        new: r#""formatting would drop a comment".to_string()"#,
        body: "",
        ..ROW
    };
    let program = [
        MAIN,
        (
            "tests/t.rs",
            r#"use predicates::prelude::*;
#[test]
fn t() {
    assert_cmd::Command::cargo_bin("demo")
        .unwrap()
        .assert()
        .failure()
        .stderr(predicate::str::contains("formatting would drop a comment"));
}
"#,
        ),
    ];
    let snapshot = [(
        "tests/t.rs",
        "#[test]\nfn t() {\n    insta::assert_snapshot!(demo::run(), @\"formatting would drop a comment\");\n}\n",
    )];
    let in_a_filled_loop = [
        MAIN,
        (
            "tests/t.rs",
            r#"use predicates::prelude::*;
#[test]
fn t() {
    for arguments in [vec!["a"], vec!["a", "b"]] {
        assert_cmd::Command::cargo_bin("demo")
            .unwrap()
            .args(arguments)
            .assert()
            .stderr(predicate::str::contains("formatting would drop a comment"));
    }
}
"#,
        ),
    ];
    let in_an_empty_loop = [
        MAIN,
        (
            "tests/t.rs",
            r#"use predicates::prelude::*;
#[test]
fn t() {
    for _ in [1; 0] {
        assert_cmd::Command::cargo_bin("demo")
            .unwrap()
            .assert()
            .stderr(predicate::str::contains("formatting would drop a comment"));
    }
}
"#,
        ),
    ];
    let negated = [
        MAIN,
        (
            "tests/t.rs",
            r#"use predicates::prelude::*;
#[test]
fn t() {
    assert_cmd::Command::cargo_bin("demo")
        .unwrap()
        .assert()
        .stderr(predicate::str::contains("formatting would drop a comment").not());
}
"#,
        ),
    ];
    let echoed = [
        MAIN,
        (
            "tests/t.rs",
            r#"use predicates::prelude::*;
#[test]
fn t() {
    assert_cmd::Command::cargo_bin("echo")
        .unwrap()
        .arg("formatting would drop a comment")
        .assert()
        .stdout(predicate::str::contains("formatting would drop a comment"));
}
"#,
        ),
    ];

    require(
        &[
            Row {
                name: "program",
                files: &program,
                ..base
            },
            Row {
                name: "a filled loop",
                files: &in_a_filled_loop,
                ..base
            },
            Row {
                name: "snapshot",
                files: &snapshot,
                ..base
            },
        ],
        true,
    )?;
    require(
        &[
            Row {
                name: "an empty loop",
                files: &in_an_empty_loop,
                ..base
            },
            Row {
                name: "negated",
                files: &negated,
                ..base
            },
            Row {
                name: "echoed",
                files: &echoed,
                ..base
            },
        ],
        false,
    )
}
