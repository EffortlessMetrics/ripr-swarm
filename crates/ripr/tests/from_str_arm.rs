//! #5334: a changed `from_str` arm reads `exposed` when a test parses the arm's
//! text and pins the result, and that assertion fails without the change. A parse
//! that gives the same result before the change, or that runs another `from_str`,
//! says nothing about the arm.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo(PathBuf);

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Row {
    name: &'static str,
    derives: &'static str,
    scrutinee: &'static str,
    /// The lines before the `match`, marked like `arms`.
    before: &'static [&'static str],
    /// The arms before the last, one a line. `-` marks a removed line and `+`
    /// an added one.
    arms: &'static [&'static str],
    /// What else `src/lib.rs` declares.
    extra: &'static str,
    /// The lines right below the `impl`, marked like `arms`.
    below: &'static [&'static str],
    /// The sections of the diff after the one for `src/lib.rs`.
    beside: &'static str,
    /// Production files on the new side, in addition to src/lib.rs.
    files: &'static [(&'static str, &'static str)],
    /// Pure renames. An edited rename carries its own hunk in `beside`.
    moves: &'static [(&'static str, &'static str)],
    imports: &'static str,
    body: &'static str,
}

const ROW: Row = Row {
    name: "",
    derives: "Debug, PartialEq",
    scrutinee: "()",
    before: &[],
    arms: &[
        " _ if s.eq_ignore_ascii_case(\"b\") => Ok(Self::Byte),",
        "+_ if s.eq_ignore_ascii_case(\"byte\") => Ok(Self::Byte),",
    ],
    extra: "",
    below: &[],
    beside: "",
    files: &[],
    moves: &[],
    imports: "use demo::Unit;",
    body: r#"assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte);"#,
};

/// The class of every finding, by its family.
fn classes(row: &Row) -> Result<Vec<(String, ExposureClass)>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo(std::env::temp_dir().join(format!(
        "ripr-from-str-arm-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    let head = format!(
        "use std::str::FromStr;\n#[derive({})]\npub enum Unit {{ Byte, Kilo, Many(u32) }}\nimpl FromStr for Unit {{\n    type Err = String;\n    fn from_str(s: &str) -> Result<Self, Self::Err> {{\n",
        row.derives
    );
    let selected = format!("     match {} {{", row.scrutinee);
    let tail =
        "            _ => Err(format!(\"unknown unit {}\", s)),\n        }\n    }\n}\n".to_string();
    let mut lib = head.clone();
    let mut hunk: String = head.lines().map(|line| format!(" {line}\n")).collect();
    let selected = selected.as_str();
    let lines = row.before.iter().chain([&selected]);
    for line in lines.chain(row.arms) {
        let (sign, text) = line.split_at(1);
        hunk.push_str(&format!("{sign}            {text}\n"));
        if sign != "-" {
            lib.push_str(&format!("            {text}\n"));
        }
    }
    lib.push_str(&tail);
    hunk.extend(tail.lines().map(|line| format!(" {line}\n")));
    for line in row.below {
        hunk.push_str(&format!("{line}\n"));
        if !line.starts_with('-') {
            lib.push_str(&format!("{}\n", &line[1..]));
        }
    }
    lib.push_str(row.extra);
    let side = |other: char| hunk.lines().filter(|line| !line.starts_with(other)).count();
    let mut patch = format!(
        "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{} +1,{} @@\n{hunk}{}",
        side('+'),
        side('-'),
        row.beside
    );
    for (old, new) in row.moves {
        patch.push_str(&format!(
            "diff --git a/{old} b/{new}\nsimilarity index 100%\nrename from {old}\nrename to {new}\n"
        ));
    }
    let test = format!(
        "{}\n#[test]\nfn parses() {{\n    {}\n}}\n",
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
        return Err(format!("{}: the changed arm has no finding", row.name));
    }
    Ok(findings
        .into_iter()
        .map(|finding| (format!("{:?}", finding.probe.family), finding.class))
        // An import or an alias that changes beside the arm.
        .filter(|(family, _)| family != "StaticUnknown")
        .collect())
}

fn require(rows: &[Row], exposed: bool) -> Result<(), String> {
    for row in rows {
        let classes = classes(row)?;
        if !row.moves.is_empty() {
            let mut families: Vec<_> = classes.iter().map(|(name, _)| name.as_str()).collect();
            families.sort_unstable();
            if families != ["MatchArm", "ReturnValue"] {
                return Err(format!(
                    "{}: expected both arm findings, got {classes:?}",
                    row.name
                ));
            }
        }
        if classes.is_empty()
            || classes
                .iter()
                .any(|(_, class)| (*class == ExposureClass::Exposed) != exposed)
        {
            return Err(format!("{}: {classes:?}", row.name));
        }
    }
    Ok(())
}

const LITERALS: Row = Row {
    scrutinee: "s.trim()",
    arms: &[
        " \"b\" => Ok(Self::Byte),",
        "+\"k\" | \"kilo\" => Ok(Unit::Kilo),",
    ],
    ..ROW
};

#[test]
fn a_pinned_parse_notices_the_changed_arm() -> Result<(), String> {
    require(
        &[
            Row {
                name: "unwrapped",
                ..ROW
            },
            Row {
                name: "beside an edit of another file",
                beside: "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n-old\n+new\n",
                ..ROW
            },
            Row {
                name: "another case of the text",
                body: r#"assert_eq!("BYTE".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "a text spelled with an escape",
                body: r#"assert_eq!("\x62yte".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "an alias of the same type spelled in another way",
                below: &[
                    "-pub type Size = self::Unit;",
                    "+pub type Size = crate::Unit;",
                ],
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a method of the type, and a trait whose method str has itself",
                arms: &[" \"kb\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.trim().to_lowercase().as_str()",
                extra: "impl Unit { pub fn as_str(&self) -> &str { \"\" } }\npub trait Trim { fn trim(&self) -> u8; }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a name that the diff makes public",
                below: &["-type Size = Unit;", "+pub type Size = Unit;"],
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a name that the diff adds",
                below: &["+pub use self::Unit as Size;"],
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a glob of a module that the diff adds",
                below: &["+pub mod prelude { pub use crate::Unit; }"],
                imports: "use demo::prelude::*;",
                ..ROW
            },
            Row {
                name: "a new unit test that globs the crate",
                below: &[
                    " pub type Size = Unit;",
                    "+#[cfg(test)]",
                    "+mod tests {",
                    "+    use crate::*;",
                    "+    #[test]",
                    "+    fn parses() { assert_eq!(\"byte\".parse::<Size>().unwrap(), Size::Byte); }",
                    "+}",
                ],
                imports: "",
                body: "",
                ..ROW
            },
            Row {
                name: "the whole result",
                body: r#"assert_eq!("byte".parse::<Unit>(), Ok(Unit::Byte));"#,
                ..ROW
            },
            Row {
                name: "from_str",
                imports: "use demo::Unit;\nuse std::str::FromStr;",
                body: r#"assert_eq!(Unit::from_str("byte").unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "a typed binding",
                body: "let unit: Unit = \"byte\".parse().unwrap();\n    assert_eq!(unit, Unit::Byte);",
                ..ROW
            },
            Row {
                name: "an input bound to a name",
                body: "let text = \"byte\";\n    assert_eq!(text.parse::<Unit>().unwrap(), Unit::Byte);",
                ..ROW
            },
            Row {
                name: "a comment after the arm",
                arms: &[
                    " \"b\" => Ok(Self::Byte),",
                    "+\"byte\" => Ok(Self::Byte), // long form",
                ],
                scrutinee: "&s.to_ascii_lowercase()[..]",
                ..ROW
            },
            Row {
                name: "an early return",
                before: &["+if s == \"byte\" {", "+    return Ok(Self::Byte);", "+}"],
                arms: &[],
                ..ROW
            },
            Row {
                name: "another value for the text",
                arms: &[
                    "-\"m\" => Ok(Self::Many(1)),",
                    "+\"m\" => Ok(Self::Many(2)),",
                ],
                scrutinee: "s",
                body: r#"assert_eq!("m".parse::<Unit>().unwrap(), Unit::Many(2));"#,
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn every_new_text_of_an_arm_needs_a_test() -> Result<(), String> {
    require(
        &[
            Row {
                name: "both texts",
                body: "assert_eq!(\"k\".parse::<Unit>().unwrap(), Unit::Kilo);\n    assert_eq!(\" kilo \".parse::<Unit>().unwrap(), Unit::Kilo);",
                ..LITERALS
            },
            Row {
                name: "the one text that is new",
                arms: &[
                    "-\"k\" => Ok(Unit::Kilo),",
                    "+\"k\" | \"kilo\" => Ok(Unit::Kilo),",
                ],
                body: r#"assert_eq!("kilo".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..LITERALS
            },
        ],
        true,
    )?;
    let inner = classes(&Row {
        name: "a new arm with two returns",
        before: &[
            "+if s.starts_with(\"by\") {",
            "+    if s == \"byte\" {",
            "+        return Ok(Self::Byte);",
            "+    }",
            "+    return Ok(Self::Kilo);",
            "+}",
        ],
        arms: &[],
        ..ROW
    })?;
    if inner
        .iter()
        .filter(|(family, class)| family == "ReturnValue" && *class == ExposureClass::Exposed)
        .count()
        != 1
    {
        return Err(format!("a new arm with two returns: {inner:?}"));
    }
    for row in [
        Row {
            name: "one of two texts",
            body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
            ..LITERALS
        },
        Row {
            name: "a text that is new in other cases only",
            scrutinee: "s",
            arms: &[
                " \"byte\" => Ok(Self::Byte),",
                "+_ if s.eq_ignore_ascii_case(\"byte\") || s == \"b\" => Ok(Self::Byte),",
            ],
            body: r#"assert_eq!("b".parse::<Unit>().unwrap(), Unit::Byte);"#,
            ..ROW
        },
    ] {
        let one = classes(&row)?;
        if one
            .iter()
            .any(|(family, class)| (*class == ExposureClass::Exposed) != (family == "ReturnValue"))
        {
            return Err(format!("{}: {one:?}", row.name));
        }
    }
    Ok(())
}

#[test]
fn a_parse_that_reads_the_same_before_says_nothing() -> Result<(), String> {
    require(
        &[
            Row {
                name: "the text of another arm",
                body: r#"assert_eq!("b".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "an arm that an earlier one hides",
                arms: &["+\"b\" => Ok(Self::Byte),", " \"b\" => Ok(Self::Byte),"],
                scrutinee: "s",
                body: r#"assert_eq!("b".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "the text that the arm took before",
                arms: &[
                    "-\"k\" => Ok(Unit::Kilo),",
                    "+\"k\" | \"kilo\" => Ok(Unit::Kilo),",
                ],
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..LITERALS
            },
            Row {
                name: "a type whose values are all equal",
                derives: "Debug",
                arms: &["-\"k\" => Ok(Self::Byte),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s",
                extra: "impl PartialEq for Unit { fn eq(&self, _: &Unit) -> bool { true } }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a constant of the same value",
                arms: &["-\"k\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::KILO),"],
                scrutinee: "s",
                extra: "impl Unit { pub const KILO: Unit = Unit::Kilo; }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a trait of the crate that answers for the text",
                arms: &[" \"kk\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.to_lowercase().trim()",
                extra: "trait Double { fn trim(&self) -> &str; }\nimpl Double for String { fn trim(&self) -> &str { \"kk\" } }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a lowercase constant",
                arms: &[
                    "+\"k\" => Ok(Self::Kilo),",
                    " kb => Ok(Self::Byte),",
                    " x if x == \"k\" => Ok(Self::Kilo),",
                ],
                scrutinee: "s",
                extra: "#[allow(non_upper_case_globals)]\npub const kb: &str = \"zz\";\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a constant that the diff makes a variant",
                arms: &["-\"k\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Byte),"],
                scrutinee: "s",
                below: &[
                    "-impl Unit {",
                    "-    pub const Kilo: Unit = Unit::Byte;",
                    "-}",
                ],
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "an old pattern that an import made a constant",
                arms: &[
                    "-other => Ok(Self::Byte),",
                    "+\"k\" => Ok(Self::Kilo),",
                    " x if x == \"k\" => Ok(Self::Kilo),",
                ],
                scrutinee: "s",
                below: &["-use units::other;"],
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a type name that meant another type",
                below: &["-pub type Size = v1::Unit;", "+pub type Size = Unit;"],
                extra: "pub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a new unit test whose glob gave another type",
                below: &[
                    "-pub type Size = v1::Unit;",
                    "+pub type Size = Unit;",
                    "+#[cfg(test)]",
                    "+mod tests {",
                    "+    use crate::*;",
                    "+    #[test]",
                    "+    fn parses() { assert_eq!(\"byte\".parse::<Size>().unwrap(), Size::Byte); }",
                    "+}",
                ],
                extra: "pub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "",
                body: "",
                ..ROW
            },
            Row {
                name: "a type name that meant a type of another package",
                below: &[
                    "-pub use units::Unit as Size;",
                    "+pub use self::Unit as Size;",
                ],
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a name that one glob hides and another may have given",
                below: &[
                    " pub mod names {",
                    "     pub use crate::first::*;",
                    "     pub use crate::v1::*;",
                    "+    pub use crate::Unit;",
                    " }",
                ],
                extra: "pub mod first { use crate::Unit; pub fn first() -> Unit { Unit::Byte } }\npub mod v1 {\n    pub use inner::*;\n    #[cfg(not(windows))]\n    pub mod inner {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n    }\n}\n",
                imports: "use demo::names::Unit;",
                body: r#"assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "a type name that meant a type in a gated module",
                below: &["-pub type Size = v1::Unit;", "+pub type Size = Unit;"],
                extra: "#[cfg(not(windows))]\npub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a type name that meant a type with a parameter",
                below: &["-pub type Size = v1::Unit<u8>;", "+pub type Size = Unit;"],
                extra: "pub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit<T> { Byte, Other(T) }\n    impl std::str::FromStr for Unit<u8> {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "a module name on the way that meant another module",
                below: &[
                    "-use v1 as current;",
                    "+use crate as current;",
                    " pub use current::Unit as Size;",
                ],
                extra: "pub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "use demo::Size;",
                body: r#"assert_eq!("byte".parse::<Size>().unwrap(), Size::Byte);"#,
                ..ROW
            },
            Row {
                name: "an import that wins over a glob",
                below: &[
                    " pub mod names {",
                    "     pub use crate::v1::*;",
                    "+    pub use crate::Unit;",
                    " }",
                ],
                extra: "pub mod v1 {\n    #[derive(Debug, PartialEq)]\n    pub enum Unit { Byte }\n    impl std::str::FromStr for Unit {\n        type Err = String;\n        fn from_str(_: &str) -> Result<Self, String> { Ok(Self::Byte) }\n    }\n}\n",
                imports: "use demo::names::Unit;",
                body: r#"assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "a trait that gives the parameter a method",
                arms: &[" \"kk\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.as_str()",
                extra: "trait Double { fn as_str(&self) -> &str; }\nimpl Double for str { fn as_str(&self) -> &str { \"kk\" } }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a trait implemented over two lines",
                arms: &[" \"kk\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.to_lowercase().trim()",
                extra: "trait Double { fn trim(&self) -> &str; }\nimpl Double\nfor String { fn trim(&self) -> &str { \"kk\" } }\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a trait that a macro writes",
                arms: &[" \"kk\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.to_lowercase().trim()",
                extra: "macro_rules! double { () => {\n    trait Double { fn trim(&self) -> &str; }\n    impl Double for String { fn trim(&self) -> &str { \"kk\" } }\n} }\ndouble!();\n",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a trait that the diff removes",
                arms: &[" \"kk\" => Ok(Self::Kilo),", "+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s.to_lowercase().trim()",
                below: &[
                    "-trait Double { fn trim(&self) -> &str; }",
                    "-impl Double for String { fn trim(&self) -> &str { \"kk\" } }",
                ],
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "a written equality that the diff replaces",
                below: &["-impl PartialEq for Unit { fn eq(&self, _: &Self) -> bool { true } }"],
                ..ROW
            },
            Row {
                name: "an Ok of the crate",
                extra: "#[allow(non_snake_case)]\npub fn Ok(_: Unit) -> Result<Unit, String> { Err(String::new()) }\n",
                ..ROW
            },
            Row {
                name: "a test that fails now",
                body: r#"assert_eq!("b".parse::<Unit>().unwrap(), Unit::Kilo);
    assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "an assertion that may not run",
                body: r#"if std::env::var("CI").is_ok() { assert_eq!("byte".parse::<Unit>().unwrap(), Unit::Byte); }"#,
                ..ROW
            },
            Row {
                name: "an old return that may not run",
                before: &[
                    "-if s.len() > 0 || return Err(String::new()) {}",
                    "-if s == \"k\" { return Ok(Self::Kilo); }",
                ],
                arms: &["+\"k\" => Ok(Self::Kilo),"],
                scrutinee: "s",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
            Row {
                name: "an ignored test",
                imports: "use demo::Unit;\n#[ignore]",
                ..ROW
            },
            Row {
                name: "two arms swapped",
                arms: &[
                    "+\"k\" => Ok(Self::Kilo),",
                    " \"b\" => Ok(Self::Byte),",
                    "-\"k\" => Ok(Self::Kilo),",
                ],
                scrutinee: "s",
                body: r#"assert_eq!("k".parse::<Unit>().unwrap(), Unit::Kilo);"#,
                ..ROW
            },
        ],
        false,
    )
}

#[test]
fn another_from_str_says_nothing() -> Result<(), String> {
    require(
        &[
            Row {
                name: "beside a file whose edit the diff does not show",
                beside: "diff --git a/src/facade.rs b/src/facade.rs\nindex 1111111..2222222 100644\nBinary files a/src/facade.rs and b/src/facade.rs differ\n",
                ..ROW
            },
            Row {
                name: "beside a file that the diff deletes",
                beside: "diff --git a/src/v1.rs b/src/v1.rs\ndeleted file mode 100644\n--- a/src/v1.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-pub struct Unit;\n",
                ..ROW
            },
            Row {
                name: "another type",
                extra: "#[derive(Debug, PartialEq)]\npub enum Other { Byte }\nimpl FromStr for Other {\n    type Err = ();\n    fn from_str(_: &str) -> Result<Self, ()> { Ok(Other::Byte) }\n}\n",
                imports: "use demo::Other as Unit;",
                ..ROW
            },
            Row {
                name: "an inherent from_str",
                extra: "impl Unit { pub fn from_str(_: &str) -> Result<Unit, ()> { Ok(Unit::Byte) } }\n",
                body: r#"assert_eq!(Unit::from_str("byte").unwrap(), Unit::Byte);"#,
                ..ROW
            },
            Row {
                name: "another trait's from_str",
                extra: "pub trait Read: Sized { fn from_str(_: &str) -> Result<Self, ()>; }\nimpl Read for Unit { fn from_str(_: &str) -> Result<Unit, ()> { Ok(Unit::Byte) } }\n",
                imports: "use demo::{Read, Unit};",
                body: r#"assert_eq!(Unit::from_str("byte").unwrap(), Unit::Byte);"#,
                ..ROW
            },
        ],
        false,
    )
}

const FACADE: (&str, &str) = ("src/facade.rs", "pub use crate::Unit;\n");
const OLD: (&str, &str) = ("src/zz_old.rs", "pub use crate::v1::Unit;\n");

/// RIPR-SPEC-0229 (#22397), as in rust_from_str_renamed_facade.
/// Before the two moves the same assertion already passes through v1::Unit.
const SWAP: Row = Row {
    scrutinee: "s.trim()",
    arms: &[" \"b\" => Ok(Self::Byte),", "+\"m\" => Ok(Self::Kilo),"],
    extra: r#"
pub mod facade;
pub mod v1 {
    #[derive(Debug, PartialEq)]
    pub enum Unit { Kilo }
    impl std::str::FromStr for Unit {
        type Err = String;
        fn from_str(_: &str) -> Result<Self, Self::Err> { Ok(Self::Kilo) }
    }
}
"#,
    files: &[FACADE, OLD],
    moves: &[
        ("src/spare.rs", "src/facade.rs"),
        ("src/facade/mod.rs", "src/zz_old.rs"),
    ],
    imports: "use demo::facade::Unit;",
    body: r#"assert_eq!("m".parse::<Unit>().unwrap(), Unit::Kilo);"#,
    ..ROW
};

#[test]
fn the_old_facade_must_name_the_type_whose_arm_changed() -> Result<(), String> {
    require(
        &[
            Row {
                name: "facade/mod.rs left and facade.rs arrived",
                ..SWAP
            },
            Row {
                name: "facade.rs left and facade/mod.rs arrived",
                files: &[("src/facade/mod.rs", FACADE.1), OLD],
                moves: &[
                    ("src/facade.rs", "src/zz_old.rs"),
                    ("src/spare.rs", "src/facade/mod.rs"),
                ],
                ..SWAP
            },
            Row {
                name: "the old path has two conditional bindings",
                files: &[
                    FACADE,
                    (
                        OLD.0,
                        "#[cfg(any())]\npub use crate::Unit;\n#[cfg(not(any()))]\npub use crate::v1::Unit;\n",
                    ),
                ],
                ..SWAP
            },
            Row {
                name: "an edit on the move away changed the old binding",
                files: &[
                    FACADE,
                    (
                        OLD.0,
                        "// the previous public binding\npub use crate::Unit;\n",
                    ),
                ],
                moves: &[("src/spare.rs", "src/facade.rs")],
                beside: "diff --git a/src/facade/mod.rs b/src/zz_old.rs
similarity index 54%
rename from src/facade/mod.rs
rename to src/zz_old.rs
--- a/src/facade/mod.rs
+++ b/src/zz_old.rs
@@ -1,2 +1,2 @@
 // the previous public binding
-pub use crate::v1::Unit;
+pub use crate::Unit;
",
                ..SWAP
            },
            Row {
                name: "a patch gives one source two different destinations",
                moves: &[
                    ("src/spare.rs", "src/facade.rs"),
                    ("src/spare.rs", "src/zz_old.rs"),
                ],
                ..SWAP
            },
            Row {
                name: "the old module moved outside the Rust index",
                files: &[FACADE, ("notes.txt", OLD.1)],
                moves: &[
                    ("src/spare.rs", "src/facade.rs"),
                    ("src/facade/mod.rs", "notes.txt"),
                ],
                ..SWAP
            },
        ],
        false,
    )
}

#[test]
fn a_rename_can_leave_the_parse_on_the_changed_type() -> Result<(), String> {
    require(
        &[
            Row {
                name: "the test names the changed type directly despite the swap",
                imports: "use demo::Unit;",
                ..SWAP
            },
            Row {
                name: "the two files export the same type",
                files: &[FACADE, (OLD.0, "// old facade\npub use crate::Unit;\n")],
                ..SWAP
            },
            Row {
                name: "the incoming edit was on the spare, not the old facade",
                files: &[
                    (
                        FACADE.0,
                        "// the current public binding\npub use crate::Unit;\n",
                    ),
                    (OLD.0, FACADE.1),
                ],
                moves: &[("src/facade/mod.rs", "src/zz_old.rs")],
                beside: "diff --git a/src/spare.rs b/src/facade.rs
similarity index 54%
rename from src/spare.rs
rename to src/facade.rs
--- a/src/spare.rs
+++ b/src/facade.rs
@@ -1,2 +1,2 @@
 // the current public binding
-pub use crate::v1::Unit;
+pub use crate::Unit;
",
                ..SWAP
            },
            Row {
                name: "a move between the two file names of the same module",
                files: &[FACADE],
                moves: &[("src/facade/mod.rs", "src/facade.rs")],
                ..SWAP
            },
            Row {
                name: "an unrelated file moved",
                moves: &[("src/spare.rs", "src/zz_old.rs")],
                ..SWAP
            },
            Row {
                name: "an unrelated file moved outside the Rust index",
                files: &[FACADE, ("notes.txt", OLD.1)],
                moves: &[("src/spare.rs", "notes.txt")],
                ..SWAP
            },
        ],
        true,
    )
}
