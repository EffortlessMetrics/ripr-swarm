//! #21380: a changed exit of an owner with text parameters or a text return is
//! credited when the pinned call provably takes it: both versions run on the
//! call's literal arguments, return different values, and the pin names one.
//! The same owners with a call that cannot notice the change stay uncredited.
//!
//! `(x) > 100` reads as `x > 100` (the last two rows), and a comparison under
//! `!` beside `&&` or `||` is read by the same two runs.
use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A source file whose `[[old|new]]` marks the change, the test's assertion, and
/// whether the assertion fails on exactly one version.
struct Row {
    name: &'static str,
    source: &'static str,
    assertion: &'static str,
    noticed: bool,
}

const fn row(
    name: &'static str,
    source: &'static str,
    assertion: &'static str,
    noticed: bool,
) -> Row {
    Row {
        name,
        source,
        assertion,
        noticed,
    }
}

const GUARDED: &str = "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}[[-|_]]{x}\");
    }
    s.to_string()
}
";
const ARMS: &str = "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        format!(\"{s}[[-|_]]{x}\")
    } else {
        s.to_string()
    }
}
";
const NUMBER: &str = "pub fn own(x: i64, s: &str) -> i64 {
    if s == \"off\" {
        return [[0|1]];
    }
    x * 2
}
";

const NEGATED: &str = "pub fn own(x: i64, flag: bool) -> bool {
    !(x [[>|>=]] 100) && flag
}
";
const NEGATED_OR: &str = "pub fn own(x: i64, flag: bool) -> bool {
    !(x [[>|>=]] 100) || flag
}
";

const ROWS: &[Row] = &[
    row(
        "guarded",
        GUARDED,
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        true,
    ),
    row(
        "guarded_reversed",
        GUARDED,
        "assert_eq!(\"ab-101\".to_string(), own(101, \"ab\"));",
        true,
    ),
    row(
        "arms",
        ARMS,
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        true,
    ),
    row("number", NUMBER, "assert_eq!(own(7, \"off\"), 0);", true),
    row(
        "positional",
        "pub fn own(n: u8, on: bool) -> String {
    if on && n >= 3 {
        return format!(\"{}[[:|;]]{}\", n + 1, on);
    }
    String::from(\"off\")
}
",
        "assert_eq!(own(3, true), \"4:true\");",
        true,
    ),
    // The call never takes the changed exit.
    row(
        "guarded_past",
        GUARDED,
        "assert_eq!(own(100, \"ab\"), \"ab\");",
        false,
    ),
    row(
        "arms_past",
        ARMS,
        "assert_eq!(own(100, \"ab\"), \"ab\");",
        false,
    ),
    row(
        "number_past",
        NUMBER,
        "assert_eq!(own(7, \"on\"), 14);",
        false,
    ),
    // The pinned value is neither version's.
    row(
        "neither",
        GUARDED,
        "assert_eq!(own(101, \"ab\"), \"ab+101\");",
        false,
    ),
    // The argument or the pinned value is not a literal.
    row(
        "computed_argument",
        GUARDED,
        "let n = std::process::id() as i64;\n    assert_eq!(own(n, \"ab\"), \"ab-101\");",
        false,
    ),
    // Both versions return one text for this call.
    row(
        "same_text",
        "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{}{x}\", [[s|\"ab\"]]);
    }
    s.to_string()
}
",
        "assert_eq!(own(101, \"ab\"), \"ab101\");",
        false,
    ),
    // An earlier exit leaves first.
    row(
        "earlier_exit",
        "pub fn own(x: i64, s: &str) -> String {
    if s == \"ab\" {
        return s.to_owned();
    }
    if x > 100 {
        return format!(\"{s}[[-|_]]{x}\");
    }
    String::new()
}
",
        "assert_eq!(own(101, \"ab\"), \"ab\");",
        false,
    ),
    // A placeholder with a format specification is not read.
    row(
        "specification",
        "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}[[-|_]]{x:0}\");
    }
    s.to_string()
}
",
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        false,
    ),
    // `i64` is another type in this file.
    row(
        "rebound_integer",
        "type i64 = i8;
pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}[[-|_]]{x}\");
    }
    s.to_string()
}
",
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        false,
    ),
    row(
        "negated",
        NEGATED,
        "assert_eq!(own(100, true), true);",
        true,
    ),
    row(
        "negated_or",
        NEGATED_OR,
        "assert_eq!(own(100, false), true);",
        true,
    ),
    // Both versions agree on these calls.
    row(
        "negated_past",
        NEGATED,
        "assert_eq!(own(101, true), false);",
        false,
    ),
    row(
        "negated_masked",
        NEGATED,
        "assert_eq!(own(100, false), false);",
        false,
    ),
    row(
        "negated_or_masked",
        NEGATED_OR,
        "assert_eq!(own(100, true), true);",
        false,
    ),
    // The same two calls where only the parentheses remain.
    row(
        "grouped",
        GROUPED,
        "assert_eq!(own(100, true), true);",
        true,
    ),
    row(
        "grouped_masked",
        GROUPED,
        "assert_eq!(own(100, false), false);",
        false,
    ),
    row(
        "parentheses",
        "pub fn own(x: i64) -> i64 {
    if (x) [[>|>=]] 100 { 1 } else { 0 }
}
",
        "assert_eq!(own(100), 0);\n    assert_eq!(own(101), 1);",
        true,
    ),
    row(
        "parentheses_past",
        "pub fn own(x: i64) -> i64 {
    if (x) [[>|>=]] 100 { 1 } else { 0 }
}
",
        "assert_eq!(own(101), 1);",
        false,
    ),
];

const GROUPED: &str = "pub fn own(x: i64, flag: bool) -> bool {
    (x [[>|>=]] 100) && flag
}
";

/// `source` on both sides of its `[[old|new]]` mark, and the changed line.
fn versions(source: &str) -> Result<(String, String, usize), String> {
    let open = source.find("[[").ok_or("no mark")?;
    let bar = open + source[open..].find('|').ok_or("no mark")?;
    let close = bar + source[bar..].find("]]").ok_or("no mark")?;
    let (head, tail) = (&source[..open], &source[close + 2..]);
    Ok((
        format!("{head}{}{tail}", &source[open + 2..bar]),
        format!("{head}{}{tail}", &source[bar + 1..close]),
        head.matches('\n').count(),
    ))
}

/// The best class ripr gives each row's changed line.
fn classes(
    name: &str,
    rows: &[Row],
    beside: &str,
) -> Result<BTreeMap<String, Vec<ExposureClass>>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("entered_exit_credit")
        .join(name);
    let mut files = vec![(
        "Cargo.toml".to_string(),
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n".to_string(),
    )];
    let mut library = beside.to_string();
    let mut diff = String::new();
    for row in rows {
        let (old, new, line) = versions(row.source)?;
        let at = line + 1;
        let text = |version: &str| {
            version
                .lines()
                .nth(line)
                .map(str::to_string)
                .ok_or("no changed line")
        };
        diff.push_str(&format!(
            "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n@@ -{at},1 +{at},1 @@\n-{}\n+{}\n",
            text(&old)?,
            text(&new)?,
            file = row.name,
        ));
        library.push_str(&format!("pub mod {};\n", row.name));
        files.push((format!("src/{}.rs", row.name), new));
        files.push((
            format!("tests/{}.rs", row.name),
            format!(
                "use subject::{}::own;\n\n#[test]\nfn pins() {{\n    {}\n}}\n",
                row.name, row.assertion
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
    let mut classes: BTreeMap<String, Vec<ExposureClass>> = BTreeMap::new();
    for finding in &report.findings {
        let row = finding
            .probe
            .location
            .file
            .file_stem()
            .ok_or("a finding without a file")?
            .to_string_lossy();
        classes
            .entry(row.to_string())
            .or_default()
            .push(finding.class.clone());
    }
    Ok(classes)
}

#[test]
fn an_exit_the_pinned_call_takes_is_credited_and_no_other_is() -> Result<(), String> {
    let classes = classes("rows", ROWS, "")?;
    let mut wrong = Vec::new();
    for row in ROWS {
        let found = classes
            .get(row.name)
            .ok_or_else(|| format!("{}: no finding on the changed line", row.name))?;
        if found.contains(&ExposureClass::Exposed) != row.noticed {
            wrong.push(format!("{}: {found:?}", row.name));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

/// A trait of the workspace can answer `s.to_string()` before the standard one.
#[test]
fn a_workspace_to_string_method_leaves_the_exit_unread() -> Result<(), String> {
    let rows = [row(
        "guarded",
        GUARDED,
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        true,
    )];
    let beside = "pub trait Shown {\n    fn to_string(self) -> String;\n}\nimpl Shown for i64 {\n    fn to_string(self) -> String {\n        String::new()\n    }\n}\n";
    let classes = classes("own_to_string", &rows, beside)?;
    let found = classes.get("guarded").ok_or("no finding")?;
    assert!(!found.contains(&ExposureClass::Exposed), "{found:?}");
    Ok(())
}

/// `format!` is another macro where the owner is declared.
#[test]
fn a_rebound_format_macro_leaves_the_exit_unread() -> Result<(), String> {
    let rows = [row(
        "guarded",
        GUARDED,
        "assert_eq!(own(101, \"ab\"), \"ab-101\");",
        true,
    )];
    let beside = "macro_rules! format {\n    ($($t:tt)*) => { String::new() };\n}\n";
    let classes = classes("own_format", &rows, beside)?;
    let found = classes.get("guarded").ok_or("no finding")?;
    assert!(!found.contains(&ExposureClass::Exposed), "{found:?}");
    Ok(())
}
