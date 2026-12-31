//! #21380: a changed exit of an owner with text parameters or a text return is
//! credited when the pinned call provably takes it: both versions run on the
//! call's literal arguments, return different values, and the pin names one.
//! The same owners with a call that cannot notice the change stay uncredited.
//!
//! A comparison under `!` beside `&&` or `||` is read by the same two runs.
use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A source file whose `[[old|new]]` marks the change, the test's assertion, and
/// whether the assertion fails on exactly one version.
struct Row<'a> {
    name: &'a str,
    source: &'a str,
    assertion: &'a str,
    noticed: bool,
}

const fn row<'a>(name: &'a str, source: &'a str, assertion: &'a str, noticed: bool) -> Row<'a> {
    Row {
        name,
        source,
        assertion,
        noticed,
    }
}

/// Rows of name, source, assertion and whether it notices the change.
macro_rules! rows {
    ($($name:expr, $source:expr, $assertion:expr, $noticed:expr;)*) => {
        &[$(row($name, $source, $assertion, $noticed)),*]
    };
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

const LEAST_REMAINDER: &str = "pub fn own(x: i8) -> String {
    if x < 0 {
        return format!(\"{}[[-|_]]\", x % -1);
    }
    String::new()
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

const CONSTANT: &str = "pub fn own(x: i64) -> i64 {
    return [[2|3]];
}
";
const GUARDED_CONSTANT: &str = "pub fn own(x: i64) -> i64 {
    if x > 9 {
        return x;
    }
    return [[2|3]];
}
";

const ROWS: &[Row<'_>] = rows! {
    // The path in front of the call does not matter (#23479).
    "constant", CONSTANT, "assert_eq!(own(4), 3);", true;
    "constant_path", CONSTANT, "assert_eq!(subject::constant_path::own(4), 3);", true;
    "constant_path_neither", CONSTANT, "assert_eq!(subject::constant_path_neither::own(4), 4);", false;
    "guarded_constant_path", GUARDED_CONSTANT, "assert_eq!(subject::guarded_constant_path::own(4), 3);", true;
    "guarded_constant_path_past", GUARDED_CONSTANT, "assert_eq!(subject::guarded_constant_path_past::own(12), 12);", false;
    "guarded_path", GUARDED, "assert_eq!(subject::guarded_path::own(101, \"ab\"), \"ab-101\");", true;
    // Another module's function of that name.
    "constant_elsewhere", CONSTANT, "assert_eq!(subject::constant::own(4), 3);", false;
    "guarded", GUARDED, "assert_eq!(own(101, \"ab\"), \"ab-101\");", true;
    "guarded_reversed", GUARDED, "assert_eq!(\"ab-101\".to_string(), own(101, \"ab\"));", true;
    "arms", ARMS, "assert_eq!(own(101, \"ab\"), \"ab-101\");", true;
    "number", NUMBER, "assert_eq!(own(7, \"off\"), 0);", true;
    "positional", "pub fn own(n: u8, on: bool) -> String {
    if on && n >= 3 {
        return format!(\"{}[[:|;]]{}\", n + 1, on);
    }
    String::from(\"off\")
}
", "assert_eq!(own(3, true), \"4:true\");", true;
    // The call never takes the changed exit.
    "guarded_past", GUARDED, "assert_eq!(own(100, \"ab\"), \"ab\");", false;
    "arms_past", ARMS, "assert_eq!(own(100, \"ab\"), \"ab\");", false;
    "number_past", NUMBER, "assert_eq!(own(7, \"on\"), 14);", false;
    // The pinned value is neither version's.
    "neither", GUARDED, "assert_eq!(own(101, \"ab\"), \"ab+101\");", false;
    // The argument or the pinned value is not a literal.
    "computed_argument", GUARDED, "let n = std::process::id() as i64;\n    assert_eq!(own(n, \"ab\"), \"ab-101\");", false;
    // `i8::MIN % -1` panics on both versions; one above it does not.
    "least_remainder", LEAST_REMAINDER, "assert_eq!(own(-128), \"0-\");", false;
    "remainder", LEAST_REMAINDER, "assert_eq!(own(-127), \"0-\");", true;
    // Both versions return one text for this call.
    "same_text", "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{}{x}\", [[s|\"ab\"]]);
    }
    s.to_string()
}
", "assert_eq!(own(101, \"ab\"), \"ab101\");", false;
    // An earlier exit leaves first.
    "earlier_exit", "pub fn own(x: i64, s: &str) -> String {
    if s == \"ab\" {
        return s.to_owned();
    }
    if x > 100 {
        return format!(\"{s}[[-|_]]{x}\");
    }
    String::new()
}
", "assert_eq!(own(101, \"ab\"), \"ab\");", false;
    // A placeholder with a format specification is not read.
    "specification", "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}[[-|_]]{x:0}\");
    }
    s.to_string()
}
", "assert_eq!(own(101, \"ab\"), \"ab-101\");", false;
    // `i64` is another type in this file.
    "rebound_integer", "type i64 = i8;
pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return format!(\"{s}[[-|_]]{x}\");
    }
    s.to_string()
}
", "assert_eq!(own(101, \"ab\"), \"ab-101\");", false;
    "negated", NEGATED, "assert_eq!(own(100, true), true);", true;
    "negated_or", NEGATED_OR, "assert_eq!(own(100, false), true);", true;
    // Both versions agree on these calls.
    "negated_past", NEGATED, "assert_eq!(own(101, true), false);", false;
    "negated_masked", NEGATED, "assert_eq!(own(100, false), false);", false;
    "negated_or_masked", NEGATED_OR, "assert_eq!(own(100, true), true);", false;
    // The same two calls where only the parentheses remain.
    "grouped", GROUPED, "assert_eq!(own(100, true), true);", true;
    "grouped_masked", GROUPED, "assert_eq!(own(100, false), false);", false;
    "grouped_twice", GROUPED_TWICE, "assert_eq!(own(100, true), true);", true;
    "grouped_twice_masked", GROUPED_TWICE, "assert_eq!(own(100, false), false);", false;
    // `(x) > 100` is not read as `x > 100`: the rest of the condition hides
    // the change from the boundary call.
    "parentheses_and", "pub fn own(x: i64) -> i64 {
    if (x) [[>|>=]] 100 && x != 100 { 1 } else { 0 }
}
", "assert_eq!(own(100), 0);", false;
    "parentheses_or", "pub fn own(x: i64, flag: bool) -> i64 {
    if (x) [[>|>=]] 100 || flag { 1 } else { 0 }
}
", "assert_eq!(own(100, true), 1);", false;
};

const GROUPED: &str = "pub fn own(x: i64, flag: bool) -> bool {
    (x [[>|>=]] 100) && flag
}
";

const GROUPED_TWICE: &str = "pub fn own(x: i64, flag: bool) -> bool {
    ((x [[>|>=]] 100)) && flag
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
    rows: &[Row<'_>],
    beside: &str,
) -> Result<BTreeMap<String, Vec<ExposureClass>>, String> {
    classes_editing(name, rows, beside, None)
}

/// A further hunk at the top of a file, and how many lines it takes out.
#[derive(Clone, Copy)]
struct Edit<'a> {
    file: &'a str,
    hunk: &'a str,
    removes: usize,
}

/// [`classes`] of a diff that also makes `edit`.
fn classes_editing(
    name: &str,
    rows: &[Row<'_>],
    beside: &str,
    edit: Option<Edit<'_>>,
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
        let first = edit.filter(|edit| edit.file == row.name);
        let hunk = first.map_or("", |edit| edit.hunk);
        let old_at = at + first.map_or(0, |edit| edit.removes);
        let text = |version: &str| {
            version
                .lines()
                .nth(line)
                .map(str::to_string)
                .ok_or("no changed line")
        };
        diff.push_str(&format!(
            "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n{hunk}@@ -{old_at},1 +{at},1 @@\n-{}\n+{}\n",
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
    if let Some(edit) = edit.filter(|edit| edit.file == "lib") {
        diff.push_str(&format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n{}",
            edit.hunk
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

/// The refusal for a masked comparison in parentheses takes back credit only: a
/// test that shows a gap still shows it.
#[test]
fn a_grouped_comparison_keeps_the_gap_it_had() -> Result<(), String> {
    const GAPS: [ExposureClass; 2] = [
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
    ];
    let checks = [
        ("unchecked", "let _ = own(100, true);"),
        (
            "far",
            "assert_eq!(own(5000, true).to_string().len() > 3, true);",
        ),
        ("masked", "assert!(own(100, false) == own(100, false));"),
    ];
    for (check, assertion) in checks {
        let rows = [
            row("grouped", GROUPED, assertion, false),
            row("negated", NEGATED, assertion, false),
            row("negated_or", NEGATED_OR, assertion, false),
        ];
        let classes = classes(&format!("gaps_{check}"), &rows, "")?;
        for row in &rows {
            let found = classes.get(row.name).ok_or("no finding")?;
            assert!(
                found.iter().any(|class| GAPS.contains(class))
                    && !found.contains(&ExposureClass::PropagationUnknown)
                    && !found.contains(&ExposureClass::Exposed),
                "{check} {}: {found:?}",
                row.name
            );
        }
    }
    Ok(())
}

const OWN_STRING: &str = "#[derive(Debug)]
pub struct String(std::string::String);
impl From<&str> for String {
    fn from(s: &str) -> Self {
        String(s.to_ascii_lowercase())
    }
}
impl PartialEq<&str> for String {
    fn eq(&self, other: &&str) -> bool {
        self.0.eq_ignore_ascii_case(other)
    }
}
";
const OWN_CONVERSION: &str = "macro_rules! declare {
    ($name:ident) => {
        pub trait Shown {
            fn $name(self) -> String;
        }
        impl Shown for i64 {
            fn $name(self) -> String {
                \"ab\".into()
            }
        }
    };
}
declare!(to_string);
";

/// `String` or `to_string` is the project's own where the owner is declared,
/// though the owner's file does not say so itself.
#[test]
fn a_name_the_owner_takes_from_elsewhere_leaves_the_exit_unread() -> Result<(), String> {
    const BODY: &str = "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return String::from([[\"ab\"|\"AB\"]]);
    }
    String::from(s)
}
";
    let from_parent = format!("use super::*;\n{BODY}");
    let from_macro = format!(
        "macro_rules! declare {{\n    ($name:ident) => {{\n        pub struct $name(pub i32);\n    }};\n}}\ndeclare!(String);\n{BODY}"
    );
    let beside_tests = format!(
        "{from_parent}\n#[cfg(test)]\nmod tests {{\n    thread_local! {{ static SEEN: u8 = 0; }}\n}}\n"
    );
    let conversion = "use super::Shown;
pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return [[x|s]].to_string();
    }
    String::new()
}
";
    let text = "assert_eq!(own(101, \"q\"), \"AB\");";
    for (name, source, assertion, beside, credited) in [
        (
            "parent_string",
            from_parent.as_str(),
            text,
            OWN_STRING,
            false,
        ),
        (
            "parent_macro",
            from_parent.as_str(),
            text,
            OWN_CONVERSION,
            false,
        ),
        ("own_macro", from_macro.as_str(), text, "", false),
        (
            "conversion",
            conversion,
            "assert_eq!(own(101, \"ab\"), \"ab\");",
            OWN_CONVERSION,
            false,
        ),
        ("parent_plain", from_parent.as_str(), text, "", true),
        ("macro_in_tests", beside_tests.as_str(), text, "", true),
    ] {
        let classes = classes(name, &[row("guarded", source, assertion, credited)], beside)?;
        let found = classes.get("guarded").ok_or("no finding")?;
        assert_eq!(
            found.contains(&ExposureClass::Exposed),
            credited,
            "{name}: {found:?}"
        );
    }
    Ok(())
}

/// A dependency's trait can answer `x.to_string()` first, and its source is not
/// read. A `&str` receiver and `format!` leave it no such chance.
#[test]
fn an_import_from_elsewhere_leaves_a_number_to_string_unread() -> Result<(), String> {
    let exit = |import: &str, old: &str, new: &str| {
        format!(
            "{import}pub fn own(x: i64, s: &str) -> String {{\n    if x > 100 {{\n        return [[{old}|{new}]];\n    }}\n    String::from(s)\n}}\n"
        )
    };
    let number = "x.to_string()";
    let text = "String::from(\"zz\")";
    for (name, source, credited) in [
        ("plain", exit("", text, number), true),
        ("standard", exit("use std::fmt;\n", text, number), true),
        ("foreign", exit("use dep::Shown;\n", text, number), false),
        (
            "renamed",
            exit("use dep::Shown as _;\n", text, number),
            false,
        ),
        (
            "string",
            exit(
                "use dep::Shown;\n",
                text,
                "String::from(\"101\").to_string()",
            ),
            false,
        ),
        (
            "text",
            exit("use dep::Shown;\n", text, "\"101\".to_string()"),
            true,
        ),
        (
            "formatted",
            exit("use dep::Shown;\n", text, "format!(\"{x}\")"),
            true,
        ),
    ] {
        let assertion = "assert_eq!(own(101, \"ab\"), \"101\");";
        let classes = classes(
            &format!("import_{name}"),
            &[row("guarded", &source, assertion, credited)],
            "",
        )?;
        let found = classes.get("guarded").ok_or("no finding")?;
        assert_eq!(
            found.contains(&ExposureClass::Exposed),
            credited,
            "{name}: {found:?}"
        );
    }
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
    let raw = beside.replace("fn to_string", "fn r#to_string");
    for (name, beside) in [("own_to_string", beside), ("raw_to_string", raw.as_str())] {
        let classes = classes(name, &rows, beside)?;
        let found = classes.get("guarded").ok_or("no finding")?;
        assert!(
            !found.contains(&ExposureClass::Exposed),
            "{name}: {found:?}"
        );
    }
    Ok(())
}

/// `format!` is another macro where the owner is declared, also when only the
/// old line calls it.
#[test]
fn a_rebound_format_macro_leaves_the_exit_unread() -> Result<(), String> {
    let removed = "pub fn own(x: i64, s: &str) -> String {
    if x > 100 {
        return [[format!(\"{s}-old\")|String::from(s)]];
    }
    String::new()
}
";
    let rows = [
        row(
            "guarded",
            GUARDED,
            "assert_eq!(own(101, \"ab\"), \"ab-101\");",
            true,
        ),
        row(
            "removed",
            removed,
            "assert_eq!(own(101, \"ab\"), \"ab\");",
            true,
        ),
    ];
    let rebound = "macro_rules! format {\n    ($($t:tt)*) => { String::from(\"ab\") };\n}\n";
    for (name, beside, credited) in [("std_format", "", true), ("own_format", rebound, false)] {
        let classes = classes(name, &rows, beside)?;
        for row in ["guarded", "removed"] {
            let found = classes.get(row).ok_or("no finding")?;
            assert_eq!(
                found.contains(&ExposureClass::Exposed),
                credited,
                "{name} {row}: {found:?}"
            );
        }
    }
    Ok(())
}

/// The old version ran where the names had the meaning the old code gave them,
/// so a definition the diff removes counts as one that is still there.
#[test]
fn a_name_the_diff_gives_back_its_meaning_leaves_the_exit_unread() -> Result<(), String> {
    // The removed line stands apart from the owner.
    let guarded = format!("//! Subject.\n\n{GUARDED}");
    let converted = "//! Subject.

pub fn own(x: i64, s: &str) -> String {
    if s == \"off\" {
        return [[x|(x + 1)]].to_string();
    }
    String::new()
}
";
    let rows = [
        row(
            "guarded",
            &guarded,
            "assert_eq!(own(101, \"ab\"), \"ab-101\");",
            true,
        ),
        row(
            "converted",
            converted,
            "assert_eq!(own(7, \"off\"), \"7\");",
            true,
        ),
    ];
    for (name, file, gone, read, conversion) in [
        ("module", "lib", "mod gone;", true, true),
        (
            "std_import",
            "guarded",
            "use std::fmt::{Debug, format};",
            true,
            true,
        ),
        (
            "value",
            "lib",
            "fn gone(format: u8) -> u8 { format }",
            true,
            true,
        ),
        (
            "call",
            "lib",
            "fn gone() -> String { format!(\"{}\", 1.to_string()) }",
            true,
            true,
        ),
        (
            "macro",
            "lib",
            "macro_rules! format { ($($t:tt)*) => { String::new() } }",
            false,
            false,
        ),
        (
            "macro_import",
            "guarded",
            "use other::format;",
            false,
            false,
        ),
        ("string", "guarded", "pub struct String;", false, true),
        (
            "method",
            "lib",
            "pub trait Shown { fn to_string(self) -> String; }",
            false,
            false,
        ),
        // A `&str` has no rival conversion, a number may.
        ("import", "converted", "use other::Shown;", true, false),
    ] {
        let edit = Edit {
            file,
            hunk: &format!("@@ -1,1 +0,0 @@\n-{gone}\n"),
            removes: 1,
        };
        let classes = classes_editing(&format!("gone_{name}"), &rows, "", Some(edit))?;
        for (row, credited) in [("guarded", read), ("converted", conversion)] {
            let found = classes.get(row).ok_or("no finding")?;
            assert_eq!(
                found.contains(&ExposureClass::Exposed),
                credited,
                "{name} {row}: {found:?}"
            );
        }
    }
    // The definition keeps its line, inside a comment the diff adds.
    let edit = Edit {
        file: "lib",
        hunk: "@@ -0,0 +1,1 @@\n+/*\n@@ -1,0 +3,1 @@\n+*/\n",
        removes: 0,
    };
    let beside = "/*\nmacro_rules! format { ($($t:tt)*) => { String::new() } }\n*/\n";
    let classes = classes_editing("commented_out", &rows, beside, Some(edit))?;
    let found = classes.get("guarded").ok_or("no finding")?;
    assert!(!found.contains(&ExposureClass::Exposed), "{found:?}");
    Ok(())
}
