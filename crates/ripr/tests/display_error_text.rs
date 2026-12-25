//! #5334: a changed `Display` error text is credited by a test that pins the
//! whole text of the error a workspace function returns. The text must be one
//! that only the changed line can write; every other test keeps the reading it
//! had, because nothing about its input is read.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OLD: &str = "value was empty";
const NEW: &str = "duration was empty";
const EMPTY: &str = r#"write!(f, "TEXT")"#;
const BAD: &str = r#"write!(f, "bad {}", n)"#;

/// The library with the two arms' writers, extra items and one test body.
fn library(empty: &str, bad: &str, extra: &str, body: &str) -> String {
    format!(
        "use std::fmt;

#[derive(Debug, PartialEq)]
pub enum Error {{
    Empty,
    Bad(usize),
}}

impl fmt::Display for Error {{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{
        match self {{
            Error::Empty => {empty},
            Error::Bad(n) => {bad},
        }}
    }}
}}

pub fn parse(s: &str) -> Result<u32, Error> {{
    if s.is_empty() {{
        return Err(Error::Empty);
    }}
    s.len().checked_sub(3).map(|n| n as u32).ok_or(Error::Bad(s.len()))
}}
{extra}
#[cfg(test)]
mod tests {{
    use super::*;

    #[test]
    fn pins() {{
        {body}
    }}
}}
"
    )
}

/// A unified diff of the lines that differ, over the whole file.
fn diff(before: &str, after: &str) -> String {
    let count = after.lines().count();
    let mut hunk = String::new();
    for (old, new) in before.lines().zip(after.lines()) {
        if old == new {
            hunk.push_str(&format!(" {old}\n"));
        } else {
            hunk.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    format!(
        "diff --git a/src/lib.rs b/src/lib.rs
index 1111111..2222222 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,{count} +1,{count} @@
{hunk}"
    )
}

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn classes(before: &str, after: &str) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    if before == after || before.lines().count() != after.lines().count() {
        return Err("the versions must differ line for line".to_string());
    }
    let root = std::env::temp_dir().join(format!(
        "ripr-display-error-text-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let repo = TempRepo { root };
    std::fs::create_dir_all(repo.root.join("src")).map_err(|e| e.to_string())?;
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"error-text\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", after),
        ("diff.patch", &diff(before, after)),
    ] {
        std::fs::write(repo.root.join(path), text).map_err(|e| e.to_string())?;
    }
    let findings = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?
    .findings;
    if findings.is_empty() {
        return Err("the changed text has no finding".to_string());
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

struct Row {
    name: &'static str,
    empty: &'static str,
    bad: &'static str,
    extra: &'static str,
    body: &'static str,
}

const ROW: Row = Row {
    name: "",
    empty: EMPTY,
    bad: BAD,
    extra: "",
    body: r#"assert_eq!(parse("").unwrap_err().to_string(), "duration was empty");"#,
};

fn row_classes(row: &Row) -> Result<Vec<ExposureClass>, String> {
    let version = |text: &str| {
        library(
            &row.empty.replace("TEXT", text),
            &row.bad.replace("TEXT", text),
            row.extra,
            row.body,
        )
    };
    classes(&version(OLD), &version(NEW)).map_err(|error| format!("{}: {error}", row.name))
}

#[test]
fn a_pin_of_the_whole_changed_error_text_is_exposed() -> Result<(), String> {
    let rows = [
        Row {
            name: "unwrap_err",
            ..ROW
        },
        Row {
            name: "expect_err, expected text first",
            body: r#"assert_eq!("duration was empty", parse("").expect_err("e").to_string());"#,
            ..ROW
        },
        Row {
            name: "err unwrap, expected String",
            body: r#"assert_eq!(parse("").err().unwrap().to_string(), "duration was empty".to_string());"#,
            ..ROW
        },
        Row {
            name: "bound error that another assertion reads",
            body: r#"let err = parse("").unwrap_err(); assert_eq!(err, Error::Empty); assert_eq!(err.to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a test that still expects the old text",
            body: r#"assert_eq!(parse("").unwrap_err().to_string(), "value was empty");"#,
            ..ROW
        },
        Row {
            name: "bound text",
            body: r#"let err = parse("").unwrap_err(); let text = err.to_string(); assert_eq!(text, "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "the second line of a literal",
            empty: "write!(f, \"input \\\n                 TEXT\")",
            body: r#"assert_eq!(parse("").unwrap_err().to_string(), "input duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a spelled-out result path",
            extra: "pub fn first(s: &str) -> std::result::Result<u32, Error> { parse(s) }",
            body: r#"assert_eq!(first("").unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a named result type",
            extra: "pub type Parsed = Result<u32, Error>; pub fn first(s: &str) -> Parsed { parse(s) }",
            body: r#"assert_eq!(first("").unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "write_str",
            empty: r#"f.write_str("TEXT")"#,
            ..ROW
        },
        Row {
            name: "fixed text beside a placeholder",
            empty: r#"write!(f, "empty")"#,
            bad: r#"write!(f, "TEXT at {}", n)"#,
            body: r#"assert_eq!(parse("x").unwrap_err().to_string(), "duration was empty at 1");"#,
            ..ROW
        },
        Row {
            name: "escaped braces",
            empty: r#"write!(f, "{{}} TEXT")"#,
            body: r#"assert_eq!(parse("").unwrap_err().to_string(), "{} duration was empty");"#,
            ..ROW
        },
    ];
    for row in &rows {
        let classes = row_classes(row)?;
        assert!(
            classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{}: {classes:?}",
            row.name
        );
    }
    Ok(())
}

#[test]
fn a_text_the_changed_line_may_not_have_written_is_not_exposed() -> Result<(), String> {
    let rows = [
        Row {
            name: "another arm's text",
            body: r#"assert_eq!(parse("x").unwrap_err().to_string(), "bad 1");"#,
            ..ROW
        },
        Row {
            name: "another arm already writes the new text",
            bad: r#"write!(f, "duration was {}", if *n == 1 { "empty" } else { "bad" })"#,
            body: r#"assert_eq!(parse("x").unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "an arm that writes by other means",
            bad: r#"fmt::Debug::fmt(n, f)"#,
            ..ROW
        },
        Row {
            name: "part of the text",
            body: r#"assert!(parse("").unwrap_err().to_string().contains("empty"));"#,
            ..ROW
        },
        Row {
            name: "another function's error type",
            extra: r#"pub fn go() -> Result<u32, String> { Err("duration was empty".into()) }"#,
            body: r#"assert_eq!(go().unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a local function of the same name",
            body: r#"fn parse(_: &str) -> Result<u32, String> { Err("duration was empty".into()) } assert_eq!(parse("").unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a text that is overwritten",
            body: r#"let mut text = parse("").unwrap_err().to_string(); text = "duration was empty".into(); assert_eq!(text, "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a named result of another error",
            extra: r#"pub type Said = Result<u32, String>; pub fn go() -> Said { Err("duration was empty".into()) }"#,
            body: r#"assert_eq!(go().unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a rebound name",
            body: r#"let err = parse("").unwrap_err(); drop(err); let err = "duration was empty"; assert_eq!(err.to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "a trait method that wins over Display",
            extra: r#"pub trait Loud { fn to_string(self) -> String; } impl Loud for Error { fn to_string(self) -> String { "duration was empty".into() } }"#,
            ..ROW
        },
        Row {
            name: "a method that a macro names",
            extra: r#"macro_rules! text { ($n:ident) => { impl Error { pub fn $n(&self) -> String { "duration was empty".into() } } }; } text!(to_string);"#,
            ..ROW
        },
        Row {
            name: "a method that a macro declares",
            extra: r#"macro_rules! text { ($t:ident) => { impl $t { pub fn to_string(&self) -> String { "duration was empty".into() } } }; } text!(Error);"#,
            ..ROW
        },
        Row {
            name: "another Result",
            extra: r#"pub enum Result<A, B> { Ok(A), Err(B) } impl<A, B> Result<A, B> { pub fn unwrap_err(self) -> String { "duration was empty".into() } }"#,
            ..ROW
        },
        Row {
            name: "an assertion a branch can skip",
            body: r#"if parse("abcd").is_err() { assert_eq!(parse("").unwrap_err().to_string(), "duration was empty"); }"#,
            ..ROW
        },
        Row {
            name: "an assertion a return can skip",
            body: r#"if parse("abcd").is_ok() { return; } assert_eq!(parse("").unwrap_err().to_string(), "duration was empty");"#,
            ..ROW
        },
    ];
    for row in &rows {
        let classes = row_classes(row)?;
        assert!(
            !classes.contains(&ExposureClass::Exposed),
            "{}: {classes:?}",
            row.name
        );
    }
    Ok(())
}

#[test]
fn a_text_the_old_placeholder_could_hold_is_not_exposed() -> Result<(), String> {
    let body = r#"assert_eq!(parse("x").unwrap_err().to_string(), "bad value 1");"#;
    let version = |bad: &str| library(r#"write!(f, "empty")"#, bad, "", body);
    // `bad {}` writes the same text for a value that prints `value 1`.
    let ambiguous = classes(&version(BAD), &version(r#"write!(f, "bad value {}", n)"#))?;
    assert!(
        !ambiguous.contains(&ExposureClass::Exposed),
        "{ambiguous:?}"
    );
    let distinct = classes(
        &version(r#"write!(f, "wrong {}", n)"#),
        &version(r#"write!(f, "bad value {}", n)"#),
    )?;
    assert!(
        distinct
            .iter()
            .all(|class| *class == ExposureClass::Exposed),
        "{distinct:?}"
    );
    Ok(())
}

#[test]
fn a_message_chosen_in_a_let_is_read_as_its_literals() -> Result<(), String> {
    let version = |tail: &str, text: &str, expected: &str| {
        library(EMPTY, BAD, "", "").replace(
            "        match self {
            Error::Empty => write!(f, \"TEXT\"),
            Error::Bad(n) => write!(f, \"bad {}\", n),
        }
",
            &format!(
                "        let text = match self {{
            Error::Empty => \"{text}\",
            Error::Bad(_) => \"bad\",
        }};
        {tail}
"
            ),
        )
        .replace(
            "    fn pins() {",
            &format!("    fn pins() {{ assert_eq!(parse(\"\").unwrap_err().to_string(), \"{expected}\");"),
        )
    };
    for (tail, expected) in [
        (r#"write!(f, "{}", text)"#, "duration was empty"),
        (r#"write!(f, "error: {text}")"#, "error: duration was empty"),
        ("f.write_str(text)", "duration was empty"),
    ] {
        let classes = classes(&version(tail, OLD, expected), &version(tail, NEW, expected))?;
        assert!(
            classes.iter().all(|class| *class == ExposureClass::Exposed),
            "{tail}: {classes:?}"
        );
    }
    // Two writes: the whole text is not the changed literal.
    let twice = r#"f.write_str(text)?; f.write_str(text)"#;
    let expected = "duration was empty";
    let classes = classes(
        &version(twice, OLD, expected),
        &version(twice, NEW, expected),
    )?;
    assert!(!classes.contains(&ExposureClass::Exposed), "{classes:?}");
    Ok(())
}
