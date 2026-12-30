//! #22321: when the diff makes a type name in the test point at another type,
//! a pinned `Display` text is not credited as `exposed` if the test passed on
//! the whole old version. When the name still means the same type, credit stays.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NEW: &str = "duration was empty";
const OLD: &str = "value was empty";

/// A module file with one `Display` type `name`, two ways to build it and `text`.
/// Its body is one `write_str`, so the reading of pinned texts applies to it.
fn module(name: &str, text: &str) -> String {
    format!(
        r#"pub enum {name} {{ Empty }}
impl std::fmt::Display for {name} {{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
        f.write_str("{text}")
    }}
}}
impl {name} {{
    pub fn new() -> Self {{
        {name}::Empty
    }}
}}
pub fn make() -> {name} {{
    {name}::Empty
}}
"#
    )
}

/// The type the name in the test meant before. It already wrote the new text.
fn v1() -> String {
    format!("{}pub use self::Old as E;\n", module("Old", NEW))
}

struct Row {
    name: &'static str,
    before_tail: &'static str,
    after_tail: &'static str,
    imports: &'static str,
    body: &'static str,
    exposed: bool,
}

const ROW: Row = Row {
    name: "",
    before_tail: "use v1 as current;\npub use current::E;\n",
    after_tail: "use v2 as current;\npub use current::E;\n",
    imports: "use demo::E;",
    body: r#"assert_eq!(E::Empty.to_string(), "duration was empty");"#,
    exposed: false,
};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One hunk over the whole file `path`, with the lines both sides share at its
/// start and end as context, as Git writes them.
fn rewrite(path: &str, before: &str, after: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let side = |mark: char, lines: &[&str]| -> String {
        lines.iter().map(|line| format!("{mark}{line}\n")).collect()
    };
    format!(
        "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n{}{}{}{}",
        old.len(),
        new.len(),
        side(' ', &new[..head]),
        side('-', &old[head..old.len() - tail]),
        side('+', &new[head..new.len() - tail]),
        side(' ', &new[new.len() - tail..]),
    )
}

/// The changed text line of `src/v2.rs` alone.
fn text_edit() -> Result<String, String> {
    let new = module("E", NEW);
    let (at, line) = new
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains(NEW))
        .ok_or("module fixture: no text line")?;
    Ok(format!(
        "diff --git a/src/v2.rs b/src/v2.rs\n--- a/src/v2.rs\n+++ b/src/v2.rs\n@@ -{at} +{at} @@\n-{}\n+{line}\n",
        line.replace(NEW, OLD),
        at = at + 1,
    ))
}

fn classes(row: &Row) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-display-reexport-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let lib = |tail: &str| format!("pub mod v1;\npub mod v2;\n{tail}");
    let mut patch = text_edit()?;
    if row.before_tail != row.after_tail {
        patch.push_str(&rewrite(
            "src/lib.rs",
            &lib(row.before_tail),
            &lib(row.after_tail),
        ));
    }
    let test = format!(
        "{}\n#[test]\nfn pins() {{\n    {}\n}}\n",
        row.imports, row.body
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("diff.patch", &patch),
        ("src/lib.rs", &lib(row.after_tail)),
        ("src/v1.rs", &v1()),
        ("src/v2.rs", &module("E", NEW)),
        ("tests/t.rs", &test),
    ] {
        let path = repo.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&repo.0))
            .and_then(|()| std::fs::write(path, text))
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
    .findings
    .into_iter()
    // A function the diff adds to `src/lib.rs` has a finding of its own.
    .filter(|finding| finding.probe.location.file.ends_with("src/v2.rs"))
    .collect::<Vec<_>>();
    if findings.is_empty() {
        return Err(format!("{}: the changed text has no finding", row.name));
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

fn require(rows: &[Row]) -> Result<(), String> {
    for row in rows {
        let classes = classes(row)?;
        if classes
            .iter()
            .any(|class| (*class == ExposureClass::Exposed) != row.exposed)
        {
            return Err(format!("{}: {classes:?}", row.name));
        }
    }
    Ok(())
}

#[test]
fn a_type_name_that_meant_another_type_says_nothing() -> Result<(), String> {
    require(&[
        Row {
            name: "alias module retarget",
            ..ROW
        },
        // The name of the type alone links this test to the changed `fmt`, so
        // the reading of the pinned text is not the only rule to ask.
        Row {
            name: "renaming export of a type of another name",
            before_tail: "pub use v1::Old as E;\n",
            after_tail: "pub use v2::E;\n",
            ..ROW
        },
        Row {
            name: "glob plus explicit export shadows",
            before_tail: "pub use v1::*;\n",
            after_tail: "pub use v1::*;\npub use v2::E;\n",
            ..ROW
        },
        Row {
            name: "import that wins over a glob",
            before_tail: "pub mod names {\n    pub use crate::v1::*;\n}\n",
            after_tail: "pub mod names {\n    pub use crate::v1::*;\n    pub use crate::v2::E;\n}\n",
            imports: "use demo::names::E;",
            ..ROW
        },
        Row {
            name: "format macro pins the same name",
            body: r#"assert_eq!(format!("{}", E::Empty), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "associated constructor after export retarget",
            body: r#"assert_eq!(E::new().to_string(), "duration was empty");"#,
            ..ROW
        },
        Row {
            name: "free function after export retarget",
            before_tail: "pub use v1::make;\n",
            after_tail: "pub use v2::make;\n",
            imports: "use demo::make;",
            body: r#"assert_eq!(make().to_string(), "duration was empty");"#,
            exposed: false,
        },
    ])
}

const SHAPE_MODULE: &str = r#"use std::fmt;

pub enum Shape {
    Empty,
}

impl fmt::Display for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OLD")
    }
}

impl Shape {
    pub fn new() -> Self {
        Shape::Empty
    }
}

pub fn make() -> Shape {
    Shape::Empty
}
"#;

fn honest_display_twin(imports: &str, body: &str, label: &str) -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-display-reexport-positive-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let (at, line) = SHAPE_MODULE
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("OLD"))
        .ok_or("shape fixture: no OLD line")?;
    let (old_line, new_line) = (line.replace("OLD", OLD), line.replace("OLD", NEW));
    let patch = format!(
        "diff --git a/src/shape.rs b/src/shape.rs\n--- a/src/shape.rs\n+++ b/src/shape.rs\n@@ -{at},{old_lines} +{at},{new_lines} @@\n-{old_body}\n+{new_body}\n",
        at = at + 1,
        old_lines = old_line.lines().count(),
        new_lines = new_line.lines().count(),
        old_body = old_line.replace('\n', "\n-"),
        new_body = new_line.replace('\n', "\n+"),
    );
    let shape = SHAPE_MODULE.replace("OLD", NEW);
    let test = format!("{imports}\n\n#[test]\nfn pins() {{\n    {body}\n}}\n");
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("diff.patch", &patch),
        ("src/lib.rs", "pub mod shape;\npub use shape::*;\n"),
        ("src/shape.rs", &shape),
        ("tests/t.rs", &test),
    ] {
        let path = repo.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&repo.0))
            .and_then(|()| std::fs::write(path, text))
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
    .findings
    .into_iter()
    // A function the diff adds to `src/lib.rs` has a finding of its own.
    .filter(|finding| finding.probe.location.file.ends_with("src/v2.rs"))
    .collect::<Vec<_>>();
    if findings.is_empty() {
        return Err(format!("{label}: no findings"));
    }
    if findings
        .iter()
        .any(|finding| finding.class != ExposureClass::Exposed)
    {
        return Err(format!(
            "{label}: {:?}",
            findings
                .iter()
                .map(|finding| format!("{:?}", finding.class))
                .collect::<Vec<_>>()
        ));
    }
    if !findings.iter().any(|finding| {
        finding
            .related_tests
            .iter()
            .any(|related| related.name == "pins")
    }) {
        return Err(format!("{label}: pins not credited in related_tests"));
    }
    Ok(())
}

#[test]
fn the_same_type_name_before_and_after_stays_exposed() -> Result<(), String> {
    honest_display_twin(
        "use demo::Shape;",
        r#"assert_eq!(Shape::Empty.to_string(), "duration was empty");"#,
        "variant without export swap",
    )?;
    honest_display_twin(
        "use demo::Shape;",
        r#"assert_eq!(Shape::new().to_string(), "duration was empty");"#,
        "associated constructor without export swap",
    )?;
    require(&[
        Row {
            name: "variant, stable re-export",
            before_tail: "pub use v2::E;\n",
            after_tail: "pub use v2::E;\n",
            exposed: true,
            ..ROW
        },
        Row {
            name: "associated constructor, stable re-export",
            before_tail: "pub use v2::E;\n",
            after_tail: "pub use v2::E;\n",
            body: r#"assert_eq!(E::new().to_string(), "duration was empty");"#,
            exposed: true,
            ..ROW
        },
        Row {
            name: "free function, stable re-export",
            before_tail: "pub use v2::make;\n",
            after_tail: "pub use v2::make;\n",
            imports: "use demo::make;",
            body: r#"assert_eq!(make().to_string(), "duration was empty");"#,
            exposed: true,
        },
    ])
}

/// The value comes from a function the old code did not have under that name, so
/// the test did not compile on the whole old version. It fails when only the
/// text is put back.
#[test]
fn a_function_the_diff_adds_or_renames_keeps_the_credit() -> Result<(), String> {
    let added = "pub use v2::E;\npub fn size() -> E {\n    E::Empty\n}\n";
    let row = Row {
        name: "added function",
        before_tail: "pub use v2::E;\n",
        after_tail: added,
        imports: "use demo::size;",
        body: r#"assert_eq!(size().to_string(), "duration was empty");"#,
        exposed: true,
    };
    require(&[
        Row {
            name: "added function, bound value",
            body: r#"let s = size(); assert_eq!(s.to_string(), "duration was empty");"#,
            ..row
        },
        Row {
            name: "renamed function",
            before_tail: "pub use v2::E;\npub fn built() -> E {\n    E::Empty\n}\n",
            ..row
        },
        Row {
            name: "added function, full path",
            imports: "",
            body: r#"assert_eq!(demo::size().to_string(), "duration was empty");"#,
            ..row
        },
        Row {
            name: "added error-producing function",
            after_tail: "pub use v2::E;\npub fn size() -> Result<u8, E> {\n    Err(E::Empty)\n}\n",
            body: r#"assert_eq!(size().unwrap_err().to_string(), "duration was empty");"#,
            ..row
        },
        // The name was there, and gave a type that already wrote the new text.
        Row {
            name: "function of another type under the name",
            before_tail: "pub use v2::E;\npub fn size() -> v1::Old {\n    v1::Old::Empty\n}\n",
            exposed: false,
            ..row
        },
        row,
    ])
}
