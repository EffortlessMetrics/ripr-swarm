//! #21660, #21662, #21671, #21819, #21900: an exact check kept `exposed` where both
//! versions return one value as soon as the changed function took an enum, an
//! array, a `Box` or a type parameter, looped, asserted, or declared a constant
//! or a function of its own.
//!
//! Each row is one changed line (`«old|new»`) with two tests. `cargo test` ran
//! both on both versions when the table was written: the first test passes on
//! both, and the second fails on the old one and has to keep its credit.

use serde_json::Value;
use std::path::Path;
use std::process::Command;

const KIND: &str = "#[derive(Debug, Clone, Copy, PartialEq)]\npub enum Kind {\n    Low,\n    High,\n    Set(i32),\n    Wide { by: i32 },\n}\n";
const PAIR: &str = "#[derive(Debug, Clone, PartialEq, Default)]\npub struct Pair {\n    pub a: i32,\n    pub b: i32,\n}\n";

/// The items before the owner `F`, its text, the test that sees no
/// change and the one that does.
type Row = (&'static str, &'static str, &'static str, &'static str);

const ROWS: &[Row] = &[
    // Enums.
    (
        KIND,
        "pub fn F(kind: Kind, n: i32) -> i32 {
    let start = match kind {
        Kind::Low => n,
        Kind::Set(by) if by > n => by,
        Kind::Wide { by } => by - n,
        _ => 1,
    };
    start «*|+» 2
}",
        "assert_eq!(F(Kind::Low, 2), 4);",
        "assert_eq!(F(Kind::Set(3), 1), 5);",
    ),
    (
        KIND,
        "pub fn F(kind: Kind) -> i32 {
    let by = if let Kind::Set(by) = kind { by } else { 1 };
    by «*|+» 2
}",
        "assert_eq!(F(Kind::Set(2)), 4);",
        "assert_eq!(F(Kind::Set(3)), 5);",
    ),
    (
        KIND,
        "pub fn F(kind: Kind, n: i32) -> i32 {
    let by = if kind == Kind::High { 3 } else { 2 };
    n «*|+» by
}",
        "assert_eq!(F(Kind::Low, 2), 4);",
        "assert_eq!(F(Kind::Low, 3), 5);",
    ),
    (
        KIND,
        "pub fn F(n: i32) -> Kind {
    Kind::Set(n «*|+» 2)
}",
        "assert!(matches!(F(2), Kind::Set(4)));",
        "assert!(matches!(F(3), Kind::Set(5)));",
    ),
    (
        KIND,
        "pub fn F(n: i32) -> Kind {
    if n «>|>=» 5 { Kind::High } else { Kind::Low }
}",
        "assert_eq!(F(9), Kind::High);",
        "assert_eq!(F(5), Kind::High);",
    ),
    (
        KIND,
        "impl Kind {
    pub fn F(self, n: i32) -> i32 {
        match self {
            Self::Low | Self::High => n «*|+» 2,
            _ => 0,
        }
    }
}",
        "assert_eq!(Kind::Low.F(2), 4);",
        "assert_eq!(Kind::Low.F(3), 5);",
    ),
    (
        "#[derive(Clone, Copy)]\npub enum Step {\n    One = 1,\n    Two,\n}\n",
        "pub fn F(step: Step) -> i32 {
    step as i32 «*|+» 2
}",
        "assert_eq!(F(Step::Two), 4);",
        "assert_eq!(F(Step::One), 3);",
    ),
    // Arrays, slices and tuples.
    (
        "",
        "pub fn F(all: [i32; 3]) -> i32 {
    all[«0|2»]
}",
        "assert_eq!(F([1, 2, 1]), 1);",
        "assert_eq!(F([1, 1, 2]), 2);",
    ),
    (
        "",
        "pub fn F<const N: usize>(all: [i32; N]) -> usize {
    all.len() «*|+» N
}",
        "assert_eq!(F([7, 7]), 4);",
        "assert_eq!(F([7]), 2);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let start = match all {
        [] => 0,
        [only] => *only,
        [first, .., last] => first - last,
    };
    start «*|+» 2
}",
        "assert_eq!(F(&[2]), 4);",
        "assert_eq!(F(&[4, 9, 1]), 5);",
    ),
    (
        "",
        "pub fn F(pair: (i32, i32)) -> i32 {
    let (a, b) = pair;
    a «*|+» b
}",
        "assert_eq!(F((2, 2)), 4);",
        "assert_eq!(F((2, 3)), 5);",
    ),
    // Boxes, references and type parameters.
    (
        "",
        "pub fn F(held: Box<i32>) -> i32 {
    *held «*|+» 2
}",
        "assert_eq!(F(Box::new(2)), 4);",
        "assert_eq!(F(Box::new(3)), 5);",
    ),
    (
        "",
        "pub fn F(held: &i32) -> i32 {
    *held «*|+» 2
}",
        "assert_eq!(F(&2), 4);",
        "assert_eq!(F(&3), 5);",
    ),
    (
        "",
        "pub fn F<T: Clone>(all: &[T]) -> usize {
    all.len() «*|+» 2
}",
        "assert_eq!(F(&[1, 2]), 4);",
        "assert_eq!(F(&[1, 2, 3]), 5);",
    ),
    (
        "",
        "pub fn F<S>(text: S) -> usize
where
    S: AsRef<str>,
{
    text.as_ref().len() «*|+» 2
}",
        "assert_eq!(F(\"ab\"), 4);",
        "assert_eq!(F(\"abc\"), 5);",
    ),
    (
        "pub struct Name<'a> {\n    pub text: &'a str,\n}\n",
        "impl<'a> Name<'a> {
    pub fn F(&self) -> &'a str {
        self.text.«trim|trim_start»()
    }
}",
        "assert_eq!(Name { text: \"a\" }.F(), \"a\");",
        "assert_eq!(Name { text: \"a \" }.F(), \"a \");",
    ),
    // Structs over a base.
    (
        PAIR,
        "pub fn F(n: i32) -> Pair {
    Pair { a: n «*|+» 2, ..Default::default() }
}",
        "assert_eq!(F(2), Pair { a: 4, b: 0 });",
        "assert_eq!(F(3), Pair { a: 5, b: 0 });",
    ),
    (
        PAIR,
        "impl Pair {
    pub fn F(self, n: i32) -> Self {
        Pair { a: n «*|+» 2, ..self }
    }
}",
        "assert_eq!(Pair { a: 1, b: 1 }.F(2), Pair { a: 4, b: 1 });",
        "assert_eq!(Pair { a: 1, b: 1 }.F(3), Pair { a: 5, b: 1 });",
    ),
    // Statements.
    (
        "",
        "pub fn F(n: i32) -> i32 {
    assert!(n > 0, \"n is {n}\");
    println!(\"{n}\");
    n «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    const STEP: i32 = 2;
    n «*|+» STEP
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    fn next(n: i32) -> i32 {
        n + 1
    }
    next(n) «*|+» 2
}",
        "assert_eq!(F(1), 4);",
        "assert_eq!(F(2), 5);",
    ),
    (
        "",
        "pub fn F(all: &[Option<i32>]) -> i32 {
    let mut total = 0;
    for given in all {
        let Some(n) = given else {
            break;
        };
        total += n;
    }
    total «*|+» 2
}",
        "assert_eq!(F(&[Some(2), None, Some(1)]), 4);",
        "assert_eq!(F(&[Some(3)]), 5);",
    ),
    (
        "",
        "pub fn F(all: &[i32]) -> i32 {
    let mut total = 0;
    for n in all {
        if *n > 5 {
            continue;
        }
        total += n;
    }
    total «*|+» 2
}",
        "assert_eq!(F(&[2, 9]), 4);",
        "assert_eq!(F(&[3, 9]), 5);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    let mut total = 1;
    for step in 0..n {
        total += step;
    }
    total «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 6);",
    ),
    (
        "",
        "pub fn F(n: i32) -> i32 {
    let mut left = n;
    let mut turns = 0;
    while left > 3 {
        left -= 3;
        turns += 1;
    }
    turns «*|+» 2
}",
        "assert_eq!(F(9), 4);",
        "assert_eq!(F(4), 3);",
    ),
    // #21900: `Err` here is the name of an associated type only.
    (
        "pub struct Count(pub i32);
impl std::str::FromStr for Count {
    type Err = String;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self).map_err(|_| text.to_string())
    }
}
",
        "pub fn F(n: i32) -> Result<i32, String> {
    if n > 90 {
        return Err(String::new());
    }
    Ok(n «*|+» 2)
}",
        "assert_eq!(F(2), Ok(4));",
        "assert_eq!(F(3), Ok(5));",
    ),
    // #21819: `f` is also the name of a parameter of `fmt`.
    (
        "pub struct Shown;\nimpl std::fmt::Display for Shown {\n    fn fmt(&self, F: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n        write!(F, \"-\")\n    }\n}\n",
        "pub fn F(n: i32) -> i32 {
    n «*|+» 2
}",
        "assert_eq!(F(2), 4);",
        "assert_eq!(F(3), 5);",
    ),
];

/// `text` with one side of its `«old|new»`.
fn version(text: &str, at: usize) -> Option<String> {
    let (before, rest) = text.split_once('«')?;
    let (change, after) = rest.split_once('»')?;
    let (old, new) = change.split_once('|')?;
    Some(format!("{before}{}{after}", [old, new][at]))
}

/// `text` with `name` for each word `F`.
fn named(text: &str, name: &str) -> String {
    let mut named = String::new();
    for part in text.split_inclusive(|letter: char| !letter.is_alphanumeric() && letter != '_') {
        match part.strip_prefix('F') {
            Some(after)
                if after.chars().count() <= 1 && !after.starts_with(char::is_alphanumeric) =>
            {
                named.push_str(name);
                named.push_str(after);
            }
            _ => named.push_str(part),
        }
    }
    named
}

/// The files of one version: two for each row, `alike` and `apart`.
fn files(at: usize) -> Option<Vec<(String, String)>> {
    let mut library = String::new();
    let mut files = Vec::new();
    for (index, (items, owner, alike, apart)) in ROWS.iter().enumerate() {
        for (name, test) in [("alike", alike), ("apart", apart)] {
            library.push_str(&format!("pub mod {name}_{index};\n"));
            let text = format!(
                "{items}\n{}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn row() {{\n        {test}\n    }}\n}}\n",
                version(owner, at)?
            );
            files.push((
                format!("src/{name}_{index}.rs"),
                named(&text, &format!("{name}_owner_{index}")),
            ));
        }
    }
    files.push(("src/lib.rs".to_string(), library));
    Some(files)
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("write {}: {error}", path.display()))
}

/// A unified diff of the one changed line of `path`, without context.
fn patch(path: &str, before: &str, after: &str) -> String {
    before
        .lines()
        .zip(after.lines())
        .enumerate()
        .filter(|(_, (old, new))| old != new)
        .map(|(at, (old, new))| {
            let line = at + 1;
            format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{line} +{line} @@\n-{old}\n+{new}\n")
        })
        .collect()
}

#[test]
fn a_changed_function_of_these_forms_is_run_on_both_versions() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-function-forms-{}", std::process::id()));
    let (before, after) = files(0).zip(files(1)).ok_or("each row marks one change")?;
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    let mut change = String::new();
    for ((path, old), (_, new)) in before.iter().zip(&after) {
        write(&root.join(path), new)?;
        change.push_str(&patch(path, old, new));
    }
    write(&root.join("change.patch"), &change)?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(root.join("change.patch"))
        .args(["--format", "json"])
        .env("RIPR_CHECK_FINDINGS_BYTES", "0")
        .output()
        .map_err(|error| format!("run ripr: {error}"));
    let _ = std::fs::remove_dir_all(&root);
    let output = output?;
    let report: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "parse check report: {error}: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })?;
    let findings = report
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("report has no findings")?;
    let mut wrong = Vec::new();
    for (index, (_, owner, alike, apart)) in ROWS.iter().enumerate() {
        for (name, test, is_credited) in [("alike", alike, false), ("apart", apart, true)] {
            let file = format!("src/{name}_{index}.rs");
            let classes: Vec<&str> = findings
                .iter()
                .filter(|finding| {
                    finding
                        .pointer("/probe/file")
                        .and_then(Value::as_str)
                        .is_some_and(|path| path.ends_with(&file))
                })
                .filter_map(|finding| finding.get("classification").and_then(Value::as_str))
                .collect();
            if classes.is_empty() || classes.contains(&"exposed") != is_credited {
                wrong.push(format!("{file} {owner}\n{test}: {classes:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
    Ok(())
}
