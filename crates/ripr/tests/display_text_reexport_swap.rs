//! #22321: when the diff makes a type name in the test point at another type,
//! a pinned `Display` text is not credited as `exposed` if the test passed on
//! the whole old version. When the name still means the same type, credit stays.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const NEW: &str = "duration was empty";
const OLD: &str = "value was empty";

const HELPERS: &str = r#"    impl E {
        pub fn new() -> Self {
            E::A
        }
    }
    pub fn make() -> E {
        E::A
    }
"#;

fn v1() -> String {
    format!(
        r#"pub mod v1 {{
    pub enum E {{ A }}
    impl std::fmt::Display for E {{
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
            let _ = self;
            f.write_str("{NEW}")
        }}
    }}
{HELPERS}}}
"#
    )
}

fn v2(text: &str) -> String {
    format!(
        r#"pub mod v2 {{
    pub enum E {{ A }}
    impl std::fmt::Display for E {{
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {{
            let _ = self;
            f.write_str("{text}")
        }}
    }}
{HELPERS}}}
"#
    )
}

struct Row {
    name: &'static str,
    before_tail: &'static str,
    after_tail: &'static str,
    /// Extra export lines after the modules, marked `-` / `+` in the diff only.
    below: &'static [&'static str],
    imports: &'static str,
    body: &'static str,
    exposed: bool,
}

const ROW: Row = Row {
    name: "",
    before_tail: "use v1 as current;\npub use current::E;\n",
    after_tail: "use v2 as current;\npub use current::E;\n",
    below: &[],
    imports: "use demo::E;",
    body: r#"assert_eq!(E::A.to_string(), "duration was empty");"#,
    exposed: false,
};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn classes_with_modules(row: &Row, include_v1: bool) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-display-reexport-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let before = if include_v1 {
        format!("{}\n{}{}", v1(), v2(OLD), row.before_tail)
    } else {
        format!("{}{}", v2(OLD), row.before_tail)
    };
    let after = if include_v1 {
        format!("{}\n{}{}", v1(), v2(NEW), row.after_tail)
    } else {
        format!("{}{}", v2(NEW), row.after_tail)
    };
    let lib = after.clone();
    let mut hunk = String::new();
    for (old, new) in before.lines().zip(after.lines()) {
        if old == new {
            hunk.push_str(&format!(" {old}\n"));
        } else {
            hunk.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    for line in row.below {
        hunk.push_str(&format!("{line}\n"));
    }
    let side = |other: char| hunk.lines().filter(|line| !line.starts_with(other)).count();
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{hunk}",
        side('+'),
        side('-'),
    );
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
        ("src/lib.rs", &lib),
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
    .findings;
    if findings.is_empty() {
        return Err(format!("{}: the changed text has no finding", row.name));
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

fn classes(row: &Row) -> Result<Vec<ExposureClass>, String> {
    classes_with_modules(row, true)
}

fn require(rows: &[Row]) -> Result<(), String> {
    require_modules(rows, true)
}

fn require_modules(rows: &[Row], include_v1: bool) -> Result<(), String> {
    for row in rows {
        let classes = classes_with_modules(row, include_v1)?;
        if row.exposed {
            if !classes
                .iter()
                .any(|class| *class == ExposureClass::Exposed)
            {
                return Err(format!("{}: {classes:?}", row.name));
            }
        } else if classes
            .iter()
            .any(|class| *class == ExposureClass::Exposed)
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
            body: r#"assert_eq!(format!("{}", E::A), "duration was empty");"#,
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
            below: &[],
        },
    ])
}

#[test]
fn the_same_type_name_before_and_after_stays_exposed() -> Result<(), String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-display-reexport-positive-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let shape = |text: &str| {
        format!(
            r#"use std::fmt;
pub enum Shape {{ Empty }}
impl fmt::Display for Shape {{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {{
        let _ = self;
        f.write_str("{text}")
    }}
}}
impl Shape {{
    pub fn new() -> Self {{
        Shape::Empty
    }}
}}
pub fn make() -> Shape {{
    Shape::Empty
}}
"#
        )
    };
    let before = shape(OLD);
    let after = shape(NEW);
    let mut hunk = String::new();
    for (old, new) in before.lines().zip(after.lines()) {
        if old == new {
            hunk.push_str(&format!(" {old}\n"));
        } else {
            hunk.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    let side = |other: char| hunk.lines().filter(|line| !line.starts_with(other)).count();
    let patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{hunk}",
        side('+'),
        side('-'),
    );
    for (path, text) in [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("diff.patch", &patch),
        ("src/lib.rs", &after),
    ] {
        let path = repo.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap_or(&repo.0))
            .and_then(|()| std::fs::write(path, text))
            .map_err(|error| error.to_string())?;
    }
    for (name, label, imports, body) in [
        (
            "variant_without_export_swap",
            "variant without export swap",
            "use demo::Shape;",
            r#"assert_eq!(Shape::Empty.to_string(), "duration was empty");"#,
        ),
        (
            "constructor_without_export_swap",
            "associated constructor without export swap",
            "use demo::Shape;",
            r#"assert_eq!(Shape::new().to_string(), "duration was empty");"#,
        ),
        (
            "free_fn_without_export_swap",
            "free function without export swap",
            "use demo::make;",
            r#"assert_eq!(make().to_string(), "duration was empty");"#,
        ),
    ] {
        let test_path = repo.0.join(format!("tests/{name}.rs"));
        std::fs::create_dir_all(test_path.parent().unwrap_or(&repo.0))
            .and_then(|()| {
                std::fs::write(
                    &test_path,
                    format!("{imports}\n\n#[test]\nfn pins() {{\n    {body}\n}}\n"),
                )
            })
            .map_err(|error| error.to_string())?;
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
        if !findings
            .iter()
            .any(|finding| finding.class == ExposureClass::Exposed)
        {
            return Err(format!(
                "{label}: {:?}",
                findings
                    .iter()
                    .map(|finding| format!("{:?}", finding.class))
                    .collect::<Vec<_>>()
            ));
        }
    }
    Ok(())
}