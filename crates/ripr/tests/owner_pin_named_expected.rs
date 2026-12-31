//! #23398: an exact test may name the value it expects. Where the changed
//! function leaves early, both versions are run on the call, and the name has
//! to be followed to its value to see that the test passes on one of them only.
use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

struct Row {
    /// The module and its test file.
    name: &'static str,
    /// What stands above the function, before and after the change.
    above: (&'static str, &'static str),
    /// What stands above the test.
    beside: &'static str,
    /// The body of the test.
    test: &'static str,
    /// Whether the test passes on exactly one version.
    noticed: bool,
}

/// `cut(6)` is 18 before the change and 9 after it, `cut(0)` is 1 on both.
fn cut(change: &str) -> String {
    format!(
        "pub fn cut(n: u32) -> u32 {{
    if n <= 1 {{
        return n + 1;
    }}
    {change}
}}
"
    )
}

/// `label(101, "ab")` is `ab-101` before the change and `ab_101` after it.
fn label(change: &str) -> String {
    format!(
        "pub fn label(x: i64, s: &str) -> String {{
    if x > 100 {{
        return format!(\"{{s}}{change}{{x}}\");
    }}
    s.to_string()
}}
"
    )
}

const fn row(name: &'static str, beside: &'static str, test: &'static str, noticed: bool) -> Row {
    Row {
        name,
        above: ("", ""),
        beside,
        test,
        noticed,
    }
}

const ROWS: &[Row] = &[
    row("written", "", "assert_eq!(cut(6), 9);", true),
    row(
        "local",
        "",
        "let want = 9;\n    assert_eq!(cut(6), want);",
        true,
    ),
    row(
        "local_reversed",
        "",
        "let want: u32 = 9;\n    assert_eq!(want, cut(6));",
        true,
    ),
    row(
        "local_text",
        "",
        "let want = \"ab_101\";\n    assert_eq!(label(101, \"ab\"), want);",
        true,
    ),
    row(
        "test_constant",
        "const NINE: u32 = 9;\n",
        "assert_eq!(cut(6), NINE);",
        true,
    ),
    row(
        "constant_through_local",
        "const NINE_AGAIN: u32 = 9;\n",
        "let want = NINE_AGAIN;\n    assert_eq!(cut(6), want);",
        true,
    ),
    Row {
        name: "own_constant",
        above: ("pub const LIMIT: u32 = 9;\n", "pub const LIMIT: u32 = 9;\n"),
        beside: "",
        test: "assert_eq!(cut(6), LIMIT);",
        noticed: true,
    },
    // The input is one at which both versions agree.
    row(
        "agreeing_input",
        "",
        "let want = 1;\n    assert_eq!(cut(0), want);",
        false,
    ),
    // The value is neither version's.
    row(
        "neither",
        "",
        "let want = 10;\n    assert_eq!(cut(6), want);",
        false,
    ),
    row(
        "neither_text",
        "",
        "let want = \"ab+101\";\n    assert_eq!(label(101, \"ab\"), want);",
        false,
    ),
    // The local holds another value by then.
    row(
        "written_again",
        "",
        "let mut want = 9;\n    want += std::process::id();\n    assert_eq!(cut(6), want);",
        false,
    ),
    row(
        "bound_twice",
        "",
        "let want = 9;\n    let want = want + std::process::id();\n    assert_eq!(cut(6), want);",
        false,
    ),
    // The function and the constant move together, so the test passes on both.
    Row {
        name: "moved_together",
        above: (
            "pub const MOVED: u32 = 18;\n",
            "pub const MOVED: u32 = 9;\n",
        ),
        beside: "",
        test: "assert_eq!(cut(6), MOVED);",
        noticed: false,
    },
];

#[test]
fn a_named_expected_value_counts_as_the_value_it_names() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("owner_pin_named_expected");
    let mut files = vec![(
        "Cargo.toml".to_string(),
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n".to_string(),
    )];
    let (mut library, mut diff) = (String::new(), String::new());
    for row in ROWS {
        let name = row.name;
        let (old, new) = if row.test.contains("label(") {
            (label("-"), label("_"))
        } else {
            (cut("n * 3"), cut("n + 3"))
        };
        let (old, new) = (
            format!("{}{old}", row.above.0),
            format!("{}{new}", row.above.1),
        );
        diff.push_str(&format!(
            "diff --git a/src/{name}.rs b/src/{name}.rs\n--- a/src/{name}.rs\n+++ b/src/{name}.rs\n"
        ));
        for (at, (before, after)) in (1..).zip(old.lines().zip(new.lines())) {
            if before != after {
                diff.push_str(&format!("@@ -{at},1 +{at},1 @@\n-{before}\n+{after}\n"));
            }
        }
        library.push_str(&format!("pub mod {name};\n"));
        files.push((format!("src/{name}.rs"), new));
        files.push((
            format!("tests/{name}.rs"),
            format!(
                "use subject::{name}::*;\n\n{}#[test]\nfn pins() {{\n    {}\n}}\n",
                row.beside, row.test
            ),
        ));
    }
    files.push(("src/lib.rs".to_string(), library));
    files.push(("diff.patch".to_string(), diff));
    for (path, text) in &files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut wrong = Vec::new();
    for row in ROWS {
        let found: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| {
                finding.probe.location.file.file_stem() == Some(std::ffi::OsStr::new(row.name))
            })
            .map(|finding| finding.class.clone())
            .collect();
        if found.is_empty() || found.contains(&ExposureClass::Exposed) != row.noticed {
            wrong.push(format!("{}: {found:?}", row.name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}
