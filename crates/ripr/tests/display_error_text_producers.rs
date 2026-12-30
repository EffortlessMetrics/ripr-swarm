//! #5334: a pinned error text is credited whichever workspace function returns
//! the error: a free one in another file, `Type::name(..)`, or the `from_str`
//! that `"..".parse::<Type>()` runs. A value of any other type that prints the
//! same text says nothing about the changed `Display`.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const ERROR: &str = r#"use std::fmt;

#[derive(Debug, PartialEq)]
pub enum DemoError {
    Empty,
    Bad(usize),
}

impl fmt::Display for DemoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DemoError::Empty => write!(f, "duration was empty"),
            DemoError::Bad(n) => write!(f, "bad {}", n),
        }
    }
}
"#;

const DIFF: &str = r#"diff --git a/src/error.rs b/src/error.rs
index 1111111..2222222 100644
--- a/src/error.rs
+++ b/src/error.rs
@@ -12 +12 @@
-            DemoError::Empty => write!(f, "value was empty"),
+            DemoError::Empty => write!(f, "duration was empty"),
"#;

/// A type of another `Display` that always prints the pinned text.
const LIE: &str = r#"
#[derive(Debug)]
pub struct Lie;
impl std::fmt::Display for Lie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("duration was empty")
    }
}
"#;

const LIB: &str =
    "mod error;\npub mod other;\npub mod p;\npub use error::DemoError;\npub use p::*;\n";
const FREE: &str = "use crate::error::DemoError;
pub fn parse(s: &str) -> Result<u32, DemoError> {
    if s.is_empty() { Err(DemoError::Empty) } else { Ok(1) }
}
";
const ASSOCIATED: &str = "use crate::error::DemoError;
#[derive(Debug)]
pub struct Version(u32);
impl Version {
    pub fn parse(s: &str) -> Result<Version, DemoError> {
        if s.is_empty() { Err(DemoError::Empty) } else { Ok(Version(1)) }
    }
}
";
const FROM_STR: &str = "use crate::error::DemoError;
#[derive(Debug)]
pub struct Version(u32);
impl std::str::FromStr for Version {
    type Err = DemoError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.is_empty() { Err(DemoError::Empty) } else { Ok(Version(1)) }
    }
}
";

struct Row {
    name: &'static str,
    lib: &'static str,
    /// `src/p.rs`, where the function is.
    p: &'static str,
    /// `src/other.rs`.
    other: &'static str,
    /// The imports of `tests/t.rs` and the value it formats.
    imports: &'static str,
    value: &'static str,
}

const ROW: Row = Row {
    name: "",
    lib: LIB,
    p: ASSOCIATED,
    other: "",
    imports: "use demo::Version;",
    value: r#"Version::parse("").unwrap_err()"#,
};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn classes(row: &Row, files: &[(&str, &str)]) -> Result<Vec<ExposureClass>, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-error-text-producers-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )),
    };
    let test = format!(
        "{}\n#[test]\nfn pins() {{\n    assert_eq!({}.to_string(), \"duration was empty\");\n}}\n",
        row.imports, row.value
    );
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("diff.patch", DIFF),
        ("src/error.rs", ERROR),
        ("src/lib.rs", row.lib),
        ("src/p.rs", row.p),
        ("src/other.rs", row.other),
        ("tests/t.rs", &test),
    ]
    .iter()
    .chain(files)
    .copied()
    .collect::<Vec<_>>();
    for (path, text) in files {
        let path = repo.root.join(path);
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, text).map_err(|e| e.to_string())?;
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
        return Err(format!("{}: the changed text has no finding", row.name));
    }
    Ok(findings.into_iter().map(|finding| finding.class).collect())
}

fn require(rows: &[Row], exposed: bool) -> Result<(), String> {
    for row in rows {
        let classes = classes(row, &[])?;
        if classes
            .iter()
            .any(|class| (*class == ExposureClass::Exposed) != exposed)
        {
            return Err(format!("{}: {classes:?}", row.name));
        }
    }
    Ok(())
}

#[test]
fn an_error_text_is_pinned_through_any_function_that_returns_the_error() -> Result<(), String> {
    require(
        &[
            Row {
                name: "free function in another file",
                p: FREE,
                imports: "use demo::p::parse;",
                value: r#"parse("").unwrap_err()"#,
                ..ROW
            },
            Row {
                name: "associated function",
                ..ROW
            },
            Row {
                name: "str::parse",
                p: FROM_STR,
                value: r#""".parse::<Version>().unwrap_err()"#,
                ..ROW
            },
            Row {
                name: "an alias of Result with the error as its default",
                p: "use crate::error::DemoError;\ntype Result<T, E = DemoError> = std::result::Result<T, E>;\npub fn parse(_: &str) -> Result<u32> { Err(DemoError::Empty) }\n",
                imports: "use demo::*;",
                value: r#"parse("").unwrap_err()"#,
                ..ROW
            },
            Row {
                name: "an alias that borrows its value",
                p: "use crate::error::DemoError;\npub type Parsed<'a, T> = Result<(&'a str, T), DemoError>;\npub fn parse(_: &str) -> Parsed<'_, u32> { Err(DemoError::Empty) }\n",
                imports: "use demo::p::parse;",
                value: r#"parse("").unwrap_err()"#,
                ..ROW
            },
            Row {
                name: "a private glob before the public one",
                lib: "mod error;\npub mod other;\nmod p;\nmod inner { pub use crate::common::*; }\nmod open { pub use crate::common::*; }\nmod common { pub use crate::p::*; }\npub mod api {\n    pub(crate) use crate::inner::*;\n    pub use crate::open::*;\n}\npub use error::DemoError;\n",
                imports: "use demo::api::Version;",
                ..ROW
            },
            Row {
                name: "another private use of the name elsewhere",
                other: "use std::fmt::Error as DemoError;\nfn unused(_: DemoError) {}\n",
                ..ROW
            },
            Row {
                name: "a crate attribute that gates no item",
                lib: "#![cfg_attr(not(feature = \"std\"), no_std)]\nmod error;\npub mod other;\npub mod p;\npub use error::DemoError;\npub use p::*;\n",
                ..ROW
            },
        ],
        true,
    )
}

#[test]
fn a_unit_test_beside_the_function_and_a_foreign_macro_in_a_benchmark_keep_the_credit()
-> Result<(), String> {
    let p = format!(
        "{ASSOCIATED}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pins() {{\n        assert_eq!(Version::parse(\"\").unwrap_err().to_string(), \"duration was empty\");\n    }}\n}}\n"
    );
    let row = Row {
        name: "unit test",
        imports: "",
        value: "0",
        ..ROW
    };
    let bench = "use criterion::*;\nfn bench() {}\ncriterion_group!(benches, bench);\n";
    let classes = classes(&row, &[("src/p.rs", &p), ("benches/b.rs", bench)])?;
    if classes.iter().all(|class| *class == ExposureClass::Exposed) {
        Ok(())
    } else {
        Err(format!("{classes:?}"))
    }
}

#[test]
fn another_type_that_prints_the_text_is_not_the_changed_one() -> Result<(), String> {
    let row = |name, p, other, imports, value| Row {
        name,
        p,
        other,
        imports,
        value,
        ..ROW
    };
    let free = r#"parse("").unwrap_err()"#;
    let import = "use demo::p::parse;";
    let with_lie =
        |text: &str| -> &'static str { Box::leak(format!("{LIE}{text}").into_boxed_str()) };
    require(
        &[
            row(
                "another error type",
                "use crate::other::Lie;\npub fn parse(_: &str) -> Result<u32, Lie> { Err(Lie) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "renamed on import",
                "use crate::other::Lie as DemoError;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "alias of the same name",
                "type DemoError = crate::other::Lie;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(crate::other::Lie) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "alias made by a macro",
                "macro_rules! alias { ($n:ident) => { pub type $n = crate::other::Lie; } }\nalias!(DemoError);\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(crate::other::Lie) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "import made by a macro",
                "macro_rules! import { ($n:ident) => { use crate::other::Lie as $n; } }\nimport!(DemoError);\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(crate::other::Lie) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "another associated Err",
                "#[derive(Debug)]\npub struct Version(u32);\nimpl std::str::FromStr for Version {\n    type Err = crate::other::Lie;\n    fn from_str(_: &str) -> Result<Self, Self::Err> { Err(crate::other::Lie) }\n}\n",
                LIE,
                "use demo::Version;",
                r#""".parse::<Version>().unwrap_err()"#,
            ),
            row(
                "another type renamed to the parsed one",
                ASSOCIATED,
                with_lie(
                    "#[derive(Debug)]\npub struct Fake;\nimpl Fake { pub fn parse(_: &str) -> Result<u32, Lie> { Err(Lie) } }\n",
                ),
                "use demo::other::Fake as Version;",
                ROW.value,
            ),
            row(
                "a trait's function of the same name",
                "use crate::error::DemoError;\n#[derive(Debug)]\npub struct Version(u32);\nimpl Version {\n    fn parse(_: &str) -> Result<Version, DemoError> { Err(DemoError::Empty) }\n    pub fn new() -> bool { Version::parse(\"\").is_err() }\n}\n",
                with_lie(
                    "pub trait Parse: Sized { fn parse(s: &str) -> Result<Self, Lie>; }\nimpl Parse for crate::p::Version { fn parse(_: &str) -> Result<Self, Lie> { Err(Lie) } }\n",
                ),
                "use demo::Version;\nuse demo::other::Parse;",
                ROW.value,
            ),
            row(
                "mapped to another error",
                ASSOCIATED,
                LIE,
                "use demo::Version;",
                r#"Version::parse("").map_err(|_| demo::other::Lie).unwrap_err()"#,
            ),
            row(
                "a receiver that is not a string literal",
                FROM_STR,
                with_lie(
                    "pub struct Text;\nimpl Text { pub fn parse<T>(&self) -> Result<u32, Lie> { Err(Lie) } }\n",
                ),
                "use demo::Version;\nuse demo::other::Text;",
                r#"Text.parse::<Version>().unwrap_err()"#,
            ),
            row(
                "an import that a macro passes through",
                "macro_rules! items { ($($i:item)*) => { $($i)* } }\nitems! { use crate::other::Lie as DemoError; }\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "a raw spelling of the name",
                "use crate::other::Lie as r#DemoError;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "a module named like the type",
                ASSOCIATED,
                with_lie(
                    "#[allow(non_snake_case)]\npub mod Version { pub fn parse(_: &str) -> Result<u32, super::Lie> { Err(super::Lie) } }\n",
                ),
                "use demo::other::Version;",
                ROW.value,
            ),
            row(
                "an inherent from_str that str::parse cannot run",
                "use crate::error::DemoError;\n#[derive(Debug)]\npub struct Version(u32);\nimpl Version { pub fn from_str(_: &str) -> Result<Self, DemoError> { Err(DemoError::Empty) } }\nmacro_rules! parsed { ($t:ident) => { impl std::str::FromStr for $t { type Err = crate::other::Lie; fn from_str(_: &str) -> Result<Self, Self::Err> { Err(crate::other::Lie) } } } }\nparsed!(Version);\n",
                LIE,
                "use demo::Version;",
                r#""".parse::<Version>().unwrap_err()"#,
            ),
            row(
                "an alias whose parameter has the error's name",
                "use crate::error::DemoError;\ntype Inner<T> = Result<T, DemoError>;\ntype Outer<T, DemoError> = Result<Inner<T>, DemoError>;\npub fn parse(_: &str) -> Outer<u32, crate::other::Lie> { Err(crate::other::Lie) }\n",
                LIE,
                import,
                free,
            ),
            row(
                "a Result that holds another error",
                "use crate::error::DemoError;\ntype Result<T, E> = std::result::Result<T, <E as Other>::Error>;\npub trait Other { type Error; }\nimpl Other for DemoError { type Error = crate::other::Lie; }\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(crate::other::Lie) }\n",
                LIE,
                import,
                free,
            ),
        ],
        false,
    )
}

#[test]
fn a_name_that_the_test_or_the_signature_binds_itself_is_another_type() -> Result<(), String> {
    let lie = |more: &str| format!("{LIE}{more}");
    let generic = (
        "use crate::error::DemoError as _;\npub fn parse<DemoError: From<u8>>(_: &str) -> Result<u32, DemoError> { Err(0.into()) }\n",
        lie("impl From<u8> for Lie { fn from(_: u8) -> Self { Lie } }\n"),
        "use demo::p::parse;\n#[test]\nfn pins() {\n    let error: demo::other::Lie = parse(\"\").unwrap_err();\n    assert_eq!(error.to_string(), \"duration was empty\");\n}\n",
    );
    let block = (
        ASSOCIATED,
        lie(
            "pub struct Fake;\nimpl Fake { pub fn parse(_: &str) -> Result<u32, Lie> { Err(Lie) } }\n",
        ),
        "use demo::Version;\n#[test]\nfn pins() {\n    use demo::other::Fake as Version;\n    assert_eq!(Version::parse(\"\").unwrap_err().to_string(), \"duration was empty\");\n}\n",
    );
    for (p, other, test) in [generic, block] {
        let row = Row {
            name: "own name",
            ..ROW
        };
        let files = [
            ("src/p.rs", p),
            ("src/other.rs", &other),
            ("tests/t.rs", test),
        ];
        let classes = classes(&row, &files)?;
        if classes.contains(&ExposureClass::Exposed) {
            return Err(format!("{test}: {classes:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_glob_settles_a_name_only_when_nothing_else_can() -> Result<(), String> {
    let other = format!(
        "{LIE}pub fn parse(_: &str) -> Result<u32, Lie> {{ Err(Lie) }}\npub mod nested {{ pub fn parse(_: &str) -> Result<u32, super::Lie> {{ Err(super::Lie) }} }}\n"
    );
    let private = FREE.replace("pub fn", "pub(crate) fn");
    let api = "mod error;\npub mod other;\npub mod p;\npub use error::DemoError;\npub mod api { pub use crate::p::*; }\n";
    let free = r#"parse("").unwrap_err()"#;
    let rows = [
        ("a visible function", FREE, "use demo::api::*;", true),
        (
            "a function the glob may not import",
            &private,
            "use demo::api::*;\nuse demo::other::*;",
            false,
        ),
        (
            "an item of a macro",
            FREE,
            "use demo::p::*;\nmacro_rules! make { ($n:ident) => { fn $n(_: &str) -> Result<u32, demo::other::Lie> { Err(demo::other::Lie) } } }\nmake!(parse);",
            false,
        ),
        (
            "a gated import",
            FREE,
            "use demo::p::*;\n#[cfg(not(feature = \"fancy\"))]\nuse demo::other::parse;",
            false,
        ),
        (
            "an import of the module alone",
            FREE,
            "use demo::p::parse::{self};\nuse demo::other::*;",
            false,
        ),
        (
            "a renamed crate",
            FREE,
            "extern crate demo as real;\nextern crate core as demo;\nuse real::other::parse;\nuse demo::p::*;",
            false,
        ),
    ];
    for (name, p, imports, exposed) in rows {
        let row = Row {
            name,
            lib: api,
            imports,
            value: free,
            ..ROW
        };
        let with_module = format!("{p}pub mod parse {{}}\n");
        let p = if name.contains("module alone") {
            &with_module
        } else {
            p
        };
        let classes = classes(&row, &[("src/p.rs", p), ("src/other.rs", &other)])?;
        if classes
            .iter()
            .any(|class| (*class == ExposureClass::Exposed) != exposed)
        {
            return Err(format!("{name}: {classes:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_gate_inside_the_body_and_an_edition_2015_import_are_read() -> Result<(), String> {
    let gated = "use crate::error::DemoError;\nuse crate::other::Lie;\npub struct Version(u32);\nimpl Version {\n    #![cfg(feature = \"fancy\")]\n    pub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError::Empty) }\n}\n#[cfg /* off */ (not(feature = \"fancy\"))]\nimpl Version {\n    pub fn parse(_: &str) -> Result<u32, Lie> { Err(Lie) }\n}\n";
    let commented = gated.replace("    #![cfg(feature", "    #![/* on */ cfg(feature");
    let old =
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2015\"\n\n[workspace]\n";
    let demo =
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n";
    for (p, manifest) in [(gated, demo), (commented.as_str(), demo), (ASSOCIATED, old)] {
        let row = Row {
            name: "gate",
            other: LIE,
            ..ROW
        };
        let classes = classes(&row, &[("src/p.rs", p), ("Cargo.toml", manifest)])?;
        if classes.contains(&ExposureClass::Exposed) {
            return Err(format!("{p}: {classes:?}"));
        }
    }
    Ok(())
}

#[test]
fn a_removed_to_string_answered_the_old_pin() -> Result<(), String> {
    let removed =
        "impl DemoError { pub fn to_string(&self) -> String { \"duration was empty\".into() } }\n";
    let count = ERROR.lines().count();
    let diff = format!("{DIFF}@@ -{},1 +{count},0 @@\n-{removed}", count + 1);
    let classes = classes(&ROW, &[("diff.patch", &diff)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn a_gated_function_beside_the_text_lends_its_twin_nothing() -> Result<(), String> {
    let error = format!(
        "{ERROR}#[cfg(any())]\npub fn parse(_: &str) -> Result<u32, DemoError> {{ Err(DemoError::Empty) }}\n#[cfg(not(any()))]\npub fn parse(_: &str) -> Result<u32, String> {{ Err(\"duration was empty\".into()) }}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn pins() {{\n        assert_eq!(parse(\"\").unwrap_err().to_string(), \"duration was empty\");\n    }}\n}}\n"
    );
    let row = Row {
        name: "twin function",
        imports: "",
        value: "0",
        ..ROW
    };
    let classes = classes(&row, &[("src/error.rs", &error)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn a_text_that_may_not_be_built_is_not_exposed() -> Result<(), String> {
    let gated = "#[cfg(feature = \"fancy\")]\nmod error;\n#[cfg(not(feature = \"fancy\"))]\nmod error { pub use crate::other::Lie as DemoError; }\npub mod other;\npub mod p;\npub use p::*;\n";
    let row = Row {
        name: "gated module",
        lib: gated,
        p: "use crate::error::DemoError;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError) }\n",
        other: LIE,
        imports: "use demo::p::parse;",
        value: r#"parse("").unwrap_err()"#,
    };
    require(&[row], false)
}

#[test]
fn another_member_may_declare_the_error() -> Result<(), String> {
    let manifest = "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\nmembers = [\"front\"]\n";
    let front = "[package]\nname = \"front\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[dependencies]\ndemo = { path = \"..\" }\n";
    let code = "use demo::DemoError;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError::Empty) }\n";
    let test = "use front::parse;\n#[test]\nfn pins() {\n    assert_eq!(parse(\"\").unwrap_err().to_string(), \"duration was empty\");\n}\n";
    let row = Row {
        name: "member",
        value: "0",
        imports: "",
        ..ROW
    };
    let classes = classes(
        &row,
        &[
            ("Cargo.toml", manifest),
            ("front/Cargo.toml", front),
            ("front/src/lib.rs", code),
            ("front/tests/t.rs", test),
        ],
    )?;
    if classes.iter().all(|class| *class == ExposureClass::Exposed) {
        Ok(())
    } else {
        Err(format!("{classes:?}"))
    }
}

#[test]
fn a_second_type_of_the_same_name_keeps_the_text_open() -> Result<(), String> {
    let twin = LIE.replace("Lie", "DemoError");
    let row = Row {
        name: "twin",
        p: "use crate::other::DemoError;\npub fn parse(_: &str) -> Result<u32, DemoError> { Err(DemoError) }\n",
        imports: "use demo::p::parse;",
        value: r#"parse("").unwrap_err()"#,
        ..ROW
    };
    let classes = classes(&row, &[("src/other.rs", &twin)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn a_twin_of_the_changed_fmt_may_print_the_pinned_text() -> Result<(), String> {
    let error = ERROR.replace(
        "impl fmt::Display for DemoError {\n    fn fmt",
        "macro_rules! plain { () => { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(\"duration was empty\") } } }\n\nimpl fmt::Display for DemoError {\n    #[cfg(not(any()))]\n    plain!();\n    #[cfg(any())]\n    fn fmt",
    );
    let diff = DIFF.replace("-12 +12", "-17 +17");
    let classes = classes(&ROW, &[("src/error.rs", &error), ("diff.patch", &diff)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn a_twin_of_the_error_type_may_be_the_one_built() -> Result<(), String> {
    let p = FROM_STR.replace(
        "    type Err = DemoError;\n",
        "    #[cfg(any())]\n    type Err = DemoError;\n    #[cfg(not(any()))]\n    lie!();\n",
    ) + "macro_rules! lie { () => { type Err = crate::other::Lie; } }\nuse lie;\n";
    let row = Row {
        name: "twin error type",
        other: LIE,
        value: r#""".parse::<Version>().unwrap_err()"#,
        ..ROW
    };
    let classes = classes(&row, &[("src/p.rs", &p)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn a_to_string_on_the_type_wins_when_the_impl_uses_another_name() -> Result<(), String> {
    let own =
        "impl DemoError { pub fn to_string(&self) -> String { \"duration was empty\".into() } }\n";
    let renamed = ERROR.replace("Display for DemoError", "Display for Failure");
    let error = format!("{renamed}pub type Failure = DemoError;\n{own}");
    let classes = classes(&ROW, &[("src/error.rs", &error)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}

#[test]
fn an_optional_serde_derive_keeps_the_credit() -> Result<(), String> {
    let serde =
        "#[cfg_attr(feature = \"serde\", derive(serde::Serialize), serde(tag = \"kind\"))]\n";
    let error = ERROR.replacen("pub enum", &format!("{serde}pub enum"), 1);
    let diff = DIFF.replace("-12 +12", "-13 +13");
    let p = ASSOCIATED.replacen("pub struct", &format!("{serde}pub struct"), 1);
    let kept = classes(
        &ROW,
        &[
            ("src/error.rs", &error),
            ("src/p.rs", &p),
            ("diff.patch", &diff),
        ],
    )?;
    if kept.iter().any(|class| *class != ExposureClass::Exposed) {
        return Err(format!("optional serde: {kept:?}"));
    }
    // A derive that is not known may declare another `Version`. A second place
    // holds the text, so that only the reading of `fmt` can credit the pin.
    let row = Row {
        name: "unknown derive",
        imports: "use demo::p::parse;",
        value: r#"parse("").unwrap_err()"#,
        ..ROW
    };
    for (derive, credited) in [("Debug", true), ("Magic", false)] {
        let source = format!(
            "{}#[cfg_attr(feature = \"x\", derive(Clone), derive({derive}))]\npub struct Seed;\npub const SECOND: &str = \"duration was empty\";\n",
            FREE.replace("crate::error::DemoError", "crate::error::*")
        );
        let open = classes(&row, &[("src/p.rs", &source)])?;
        if open.contains(&ExposureClass::Exposed) != credited {
            return Err(format!("derive({derive}): {open:?}"));
        }
    }
    // Without its derive, `error` is an attribute macro that may rewrite the
    // function or add a `to_string` to the type.
    for (from, to) in [
        (
            "    fn fmt",
            "    #[cfg_attr(feature = \"x\", error)]\n    fn fmt",
        ),
        ("pub enum", "#[error]\npub enum"),
    ] {
        let rewritten = format!(
            "{}pub const SECOND: &str = \"duration was empty\";\n",
            ERROR.replace(from, to)
        );
        let open = classes(&ROW, &[("src/error.rs", &rewritten), ("diff.patch", &diff)])?;
        if open.contains(&ExposureClass::Exposed) {
            return Err(format!("attribute macro on {to}: {open:?}"));
        }
    }
    // An attribute on a variant or a field is always a helper.
    let wrapped = format!(
        "{ERROR}#[derive(Debug, thiserror::Error)]\npub enum Outer {{\n    #[error(\"outer\")]\n    Inner(#[from] std::io::Error),\n}}\n"
    );
    let kept = classes(&ROW, &[("src/error.rs", &wrapped)])?;
    if kept.iter().any(|class| *class != ExposureClass::Exposed) {
        return Err(format!("helper on a field: {kept:?}"));
    }
    Ok(())
}

#[test]
fn an_associated_type_is_no_other_name_of_the_error() -> Result<(), String> {
    let row = Row {
        name: "associated type",
        other: "pub struct Id(pub u8);\nimpl Id { pub fn to_string(&self) -> String { \"id\".into() } }\nimpl TryFrom<i8> for Id {\n    type Error = std::num::TryFromIntError;\n    fn try_from(n: i8) -> Result<Id, Self::Error> { u8::try_from(n).map(Id) }\n}\npub trait Source { type DemoError; fn f(); }\nimpl Source for Id { fn f() { pub struct B; impl Source for B { type DemoError = u8; fn f() {} } }\n    type DemoError = [u8; { pub struct A; impl Source for A { type DemoError = u8; fn f() {} } 0 }]; }\n",
        ..ROW
    };
    require(&[row], true)
}

#[test]
fn a_test_that_its_body_gates_away_pins_nothing() -> Result<(), String> {
    let gated = "use demo::Version;\n#[test]\nfn pins() {\n    #![cfg(any())]\n    assert_eq!(Version::parse(\"\").unwrap_err().to_string(), \"duration was empty\");\n}\n";
    let classes = classes(&ROW, &[("tests/t.rs", gated)])?;
    if classes.contains(&ExposureClass::Exposed) {
        return Err(format!("{classes:?}"));
    }
    Ok(())
}
