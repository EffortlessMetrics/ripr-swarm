//! #22257: masked return comparisons withdraw false `exposed` credit through
//! `unpaired_return_gate`, while calls that let the comparison decide stay
//! credited.

use ripr::domain::ExposureClass;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::collections::BTreeMap;
use std::path::PathBuf;

struct Row<'a> {
    name: &'a str,
    body: &'a str,
    assertion: &'a str,
}

const fn row<'a>(name: &'a str, body: &'a str, assertion: &'a str) -> Row<'a> {
    Row {
        name,
        body,
        assertion,
    }
}

fn versions(body: &str) -> Result<(String, String, usize), String> {
    let open = body.find("[[").ok_or("no mark")?;
    let bar = open + body[open..].find('|').ok_or("no mark")?;
    let close = bar + body[bar..].find("]]").ok_or("no mark")?;
    let (head, tail) = (&body[..open], &body[close + 2..]);
    Ok((
        format!("{head}{}{tail}", &body[open + 2..bar]),
        format!("{head}{}{tail}", &body[bar + 1..close]),
        head.matches('\n').count(),
    ))
}

fn exposure_for(rows: &[Row<'_>], suite: &str) -> Result<BTreeMap<String, ExposureClass>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("masked_return_unpaired_22257")
        .join(suite);
    let mut library = String::new();
    let mut diff = String::new();
    for row in rows {
        let (old, new, line) = versions(row.body)?;
        let at = line + 1;
        let old_line = old
            .lines()
            .nth(line)
            .map(str::to_string)
            .ok_or("no changed line")?;
        let new_line = new
            .lines()
            .nth(line)
            .map(str::to_string)
            .ok_or("no changed line")?;
        diff.push_str(&format!(
            "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n@@ -{at},1 +{at},1 @@\n-{old_line}\n+{new_line}\n",
            file = row.name,
        ));
        library.push_str(&format!("pub mod {};\n", row.name));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(root.join(format!("src/{}.rs", row.name)), new)
            .map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join(format!("tests/{}.rs", row.name)),
            format!(
                "use subject::{}::own;\n\n#[test]\nfn pins() {{\n    {}\n}}\n",
                row.name, row.assertion
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), library).map_err(|e| e.to_string())?;
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut classes = BTreeMap::new();
    for finding in &report.findings {
        if finding.probe.family != ripr::domain::ProbeFamily::ReturnValue {
            continue;
        }
        let stem = finding
            .probe
            .location
            .file
            .file_stem()
            .ok_or("no stem")?
            .to_string_lossy();
        classes.insert(stem.to_string(), finding.class.clone());
    }
    Ok(classes)
}

const MASKED: &[Row<'_>] = &[
    row(
        "triple_and",
        "pub fn own(x: i64, f: bool, g: bool) -> bool {\n    x [[>|>=]] 100 && f && g\n}",
        "assert_eq!(own(100, false, true), false);",
    ),
    row(
        "nested_or",
        "pub fn own(x: i64, f: bool, g: bool) -> bool {\n    x [[>|>=]] 100 && (f || g)\n}",
        "assert_eq!(own(100, false, false), false);",
    ),
    row(
        "is_empty",
        "pub fn own(x: i64, s: &str) -> bool {\n    x [[>|>=]] 100 && s.is_empty()\n}",
        "assert_eq!(own(100, \"a\"), false);",
    ),
    row(
        "wrapped",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100 && f)\n}",
        "assert_eq!(own(100, false), false);",
    ),
    row(
        "grouped_cmp",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100) && f\n}",
        "assert_eq!(own(100, false), false);",
    ),
    row(
        "return_prefix",
        "pub fn own(x: i64, f: bool) -> bool {\n    return x [[>|>=]] 100 && f;\n}",
        "assert_eq!(own(100, false), false);",
    ),
    row(
        "bit_and",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100) & f\n}",
        "assert_eq!(own(100, false), false);",
    ),
    row(
        "triple_or",
        "pub fn own(x: i64, f: bool, g: bool) -> bool {\n    x [[>|>=]] 100 || f || g\n}",
        "assert_eq!(own(100, true, false), true);",
    ),
    row(
        "bit_or",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100) | f\n}",
        "assert_eq!(own(100, true), true);",
    ),
];

const POSITIVE: &[Row<'_>] = &[
    row(
        "triple_and",
        "pub fn own(x: i64, f: bool, g: bool) -> bool {\n    x [[>|>=]] 100 && f && g\n}",
        "assert_eq!(own(100, true, true), true);",
    ),
    row(
        "nested_or",
        "pub fn own(x: i64, f: bool, g: bool) -> bool {\n    x [[>|>=]] 100 && (f || g)\n}",
        "assert_eq!(own(100, true, false), true);",
    ),
    row(
        "is_empty",
        "pub fn own(x: i64, s: &str) -> bool {\n    x [[>|>=]] 100 && s.is_empty()\n}",
        "assert_eq!(own(100, \"\"), true);",
    ),
    row(
        "wrapped",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100 && f)\n}",
        "assert_eq!(own(100, true), true);",
    ),
    row(
        "grouped_cmp",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100) && f\n}",
        "assert_eq!(own(100, true), true);",
    ),
    row(
        "return_prefix",
        "pub fn own(x: i64, f: bool) -> bool {\n    return x [[>|>=]] 100 && f;\n}",
        "assert_eq!(own(100, true), true);",
    ),
    row(
        "bit_and",
        "pub fn own(x: i64, f: bool) -> bool {\n    (x [[>|>=]] 100) & f\n}",
        "assert_eq!(own(100, true), true);",
    ),
];

/// A non-pure call is not evaluated; refusal does not apply and the prior
/// reading stays fail-closed toward credit.
const UNKNOWN_CALL: &[Row<'_>] = &[row(
    "unknown_len",
    "pub fn own(x: i64, s: &str) -> bool {\n    x [[>|>=]] 100 && s.as_ptr().is_null()\n}",
    "assert_eq!(own(100, \"a\"), false);",
)];

#[test]
fn masked_returns_do_not_read_exposed() -> Result<(), String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("masked_return_unpaired_22257")
        .join("masked");
    let mut library = String::new();
    let mut diff = String::new();
    for row in MASKED {
        let (old, new, line) = versions(row.body)?;
        let at = line + 1;
        let old_line = old.lines().nth(line).ok_or("no changed line")?;
        let new_line = new.lines().nth(line).ok_or("no changed line")?;
        diff.push_str(&format!(
            "diff --git a/src/{file}.rs b/src/{file}.rs\n--- a/src/{file}.rs\n+++ b/src/{file}.rs\n@@ -{at},1 +{at},1 @@\n-{old_line}\n+{new_line}\n",
            file = row.name,
        ));
        library.push_str(&format!("pub mod {};\n", row.name));
        std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
        std::fs::write(root.join(format!("src/{}.rs", row.name)), new)
            .map_err(|e| e.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(
            root.join(format!("tests/{}.rs", row.name)),
            format!(
                "use subject::{}::own;\n\n#[test]\nfn pins() {{\n    {}\n}}\n",
                row.name, row.assertion
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::fs::write(root.join("src/lib.rs"), library).map_err(|e| e.to_string())?;
    std::fs::write(root.join("diff.patch"), diff).map_err(|e| e.to_string())?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut wrong = Vec::new();
    for finding in &report.findings {
        if finding.probe.family != ripr::domain::ProbeFamily::ReturnValue
            || finding.class != ExposureClass::Exposed
        {
            continue;
        }
        let stem = finding
            .probe
            .location
            .file
            .file_stem()
            .ok_or("a finding without a file")?
            .to_string_lossy();
        if MASKED.iter().any(|row| row.name == stem) {
            wrong.push(format!(
                "{stem}: expr={:?} before={:?}",
                finding.probe.expression, finding.probe.before
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

#[test]
fn deciding_operands_keep_exposed() -> Result<(), String> {
    let classes = exposure_for(POSITIVE, "positive")?;
    let wrong: Vec<_> = POSITIVE
        .iter()
        .filter_map(|row| {
            let class = classes.get(row.name)?;
            (*class != ExposureClass::Exposed).then_some(format!("{}: {class:?}", row.name))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    Ok(())
}

#[test]
fn unknown_calls_stay_conservative() -> Result<(), String> {
    let classes = exposure_for(UNKNOWN_CALL, "unknown")?;
    let row = &UNKNOWN_CALL[0];
    let class = classes.get(row.name).ok_or("missing finding")?;
    assert_eq!(*class, ExposureClass::Exposed);
    Ok(())
}
