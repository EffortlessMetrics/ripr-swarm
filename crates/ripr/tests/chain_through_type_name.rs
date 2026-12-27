//! #21301: a test that calls `Type::name(..)` reaches what that associated
//! function calls, however the test's file takes the type from the workspace.
//! A type of the same name from anywhere else does not carry it.
use ripr::domain::Finding;
use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;

const OLD: &str = "x + 1";
const NEW: &str = "x + 2";
const TYPE: &str = "pub struct Unit(pub u32);\nimpl Unit {\n    pub fn outer(x: u32) -> u32 {\n        inner(x)\n    }\n}\n";
const INNER: &str = "pub(crate) fn inner(x: u32) -> u32 {\n    x + 1\n}\n";
const CASE: &str = "#[test]\nfn four() {\n    assert_eq!(Unit::outer(3), 4);\n}\n";

/// `lib.rs` gives the name `Parser` to a type of another name, and the test
/// uses that one. The only declaration of the name is the entry's, so the test
/// is taken to reach the changed line; it must earn no credit.
#[test]
fn a_type_matched_by_name_alone_earns_no_credit() -> Result<(), String> {
    let findings = findings(
        "renamed_reexport",
        &[
            (
                "src/lib.rs",
                "mod imp;\npub mod legacy;\npub use imp::NewParser as Parser;\n#[derive(Debug, PartialEq)]\npub enum E {\n    Big,\n    Neg,\n}\n".to_string(),
            ),
            (
                "src/imp.rs",
                "pub struct NewParser;\nimpl NewParser {\n    pub fn parse(_: u32) -> Result<u32, crate::E> {\n        Err(crate::E::Big)\n    }\n}\n".to_string(),
            ),
            (
                "src/legacy.rs",
                "pub struct Parser;\nimpl Parser {\n    pub fn parse(x: u32) -> Result<u32, crate::E> {\n        inner(x)\n    }\n}\nfn inner(x: u32) -> Result<u32, crate::E> {\n    if x + 1 > 9 {\n        return Err(crate::E::Big);\n    }\n    Ok(x)\n}\n".to_string(),
            ),
            (
                "tests/q.rs",
                "use subject::{E, Parser};\n#[test]\nfn big() {\n    assert_eq!(Parser::parse(40), Err(E::Big));\n    assert_eq!(Parser::parse(8), Err(E::Big));\n    assert_eq!(Parser::parse(7), Err(E::Big));\n}\n".to_string(),
            ),
        ],
    )?;
    for finding in &findings {
        assert_ne!(finding.class.as_str(), "exposed", "{finding:?}");
    }
    Ok(())
}

/// The unit test calls the changed function and compares nothing. The other
/// test compares the caller's error exactly, but an earlier exit returns that
/// error, so it never runs the changed line.
#[test]
fn a_check_on_the_caller_lends_nothing_beside_a_weak_direct_test() -> Result<(), String> {
    const TYPES: &str = "#[derive(Debug, PartialEq)]\npub enum E {\n    Bad,\n    Worse,\n}\n#[derive(Debug, PartialEq)]\npub struct P(pub u32);\n";
    const PARSE: &str = "pub fn parse(x: u32) -> Result<P, E> {\n    if x > 90 {\n        return Err(E::Bad);\n    }\n    Ok(P(CALL(x)?))\n}\n";
    const CHECK: &str = "fn check(x: u32) -> Result<u32, E> {\n    if x + 1 > 9 {\n        return Err(E::Bad);\n    }\n    Ok(x)\n}\n";
    let library = |functions: String, check: &str| {
        format!(
            "{TYPES}{functions}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn rejects() {{\n        assert!({check}(40).is_err());\n    }}\n}}\n"
        )
    };
    let method = library(
        format!(
            "impl P {{\n{}{CHECK}}}\n",
            PARSE.replace("CALL", "Self::check")
        ),
        "P::check",
    );
    let free = library(
        format!("{}{CHECK}", PARSE.replace("CALL", "check")),
        "check",
    );
    let written = "use subject::{E, P};\n#[test]\nfn bad() {\n    assert_eq!(P::parse(91), Err(E::Bad));\n}\n";
    let by_macro = "use subject::{E, parse};\nmacro_rules! rejects {\n    ($name:ident, $input:expr) => {\n        #[test]\n        fn $name() {\n            assert_eq!(parse($input), Err(E::Bad));\n        }\n    };\n}\nrejects!(bad, 91);\n";
    // The direct test is the macro's here, and the other one sits in a file
    // that imports something else of its crate.
    let direct_by_macro = format!(
        "pub mod more;\n{}",
        free.replace("    #[test]\n    fn rejects() {\n        assert!(check(40).is_err());\n    }\n", "    macro_rules! rejects {\n        ($name:ident, $input:expr) => {\n            #[test]\n            fn $name() {\n                assert!(check($input).is_err());\n            }\n        };\n    }\n    rejects!(big, 40);\n")
    );
    assert_ne!(direct_by_macro, format!("pub mod more;\n{free}"));
    let beside_import = "pub fn other() {}\n#[cfg(test)]\nmod tests {\n    use crate::more::other;\n    use crate::{E, parse};\n    #[test]\n    fn bad() {\n        other();\n        assert_eq!(parse(91), Err(E::Bad));\n    }\n}\n";
    for (name, lib, file, tests) in [
        ("weak_direct", method, "tests/q.rs", written),
        ("weak_direct_macro", free, "tests/q.rs", by_macro),
        (
            "macro_direct",
            direct_by_macro,
            "src/more.rs",
            beside_import,
        ),
    ] {
        let findings = findings(name, &[("src/lib.rs", lib), (file, tests.to_string())])?;
        for finding in &findings {
            assert_ne!(finding.class.as_str(), "exposed", "{name}: {finding:?}");
        }
    }
    Ok(())
}

/// A unit test linked by the type's name alone takes nothing from a test whose
/// import leads to the entry's own declaration.
#[test]
fn a_test_that_imports_the_entry_by_path_keeps_its_credit() -> Result<(), String> {
    let lib = "fn limit(x: u32) -> u32 {\n    if x + 1 > 4 {\n        return 1;\n    }\n    0\n}\npub struct P;\nimpl P {\n    pub fn a(x: u32) -> u32 {\n        limit(x)\n    }\n}\n";
    let unit = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn small() {\n        assert_eq!(P::a(0), 0);\n    }\n}\n";
    let integration = "use subject::P;\n#[test]\nfn at_limit() {\n    assert_eq!(P::a(2), 0);\n    assert_eq!(P::a(3), 1);\n}\n";
    for (name, lib) in [("alone", lib.to_string()), ("both", format!("{lib}{unit}"))] {
        let findings = findings(
            &format!("path_{name}"),
            &[("src/lib.rs", lib), ("tests/q.rs", integration.to_string())],
        )?;
        assert!(
            findings.iter().any(|f| f.class.as_str() == "exposed"),
            "{name}: {findings:?}"
        );
    }
    Ok(())
}

fn unit_tests(imports: &str) -> String {
    format!("#[cfg(test)]\nmod tests {{\n{imports}\n{CASE}}}\n")
}

/// Whether a related test is seen reaching the changed line of `inner`.
fn reached(name: &str, files: &[(&str, String)]) -> Result<bool, String> {
    Ok(findings(name, files)?
        .iter()
        .any(|finding| finding.ripr.reach.state.as_str() == "yes"))
}

fn findings(name: &str, files: &[(&str, String)]) -> Result<Vec<Finding>, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("chain_through_type_name")
        .join(name);
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::write(path, text).map_err(|e| e.to_string())
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n[workspace]\n",
    )?;
    let mut diff = String::new();
    for (path, text) in files {
        write(path, &text.replace(OLD, NEW))?;
        if let Some((at, line)) = text
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(OLD))
        {
            let (at, new) = (at + 1, line.replace(OLD, NEW));
            diff = format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -{at},1 +{at},1 @@\n-{line}\n+{new}\n"
            );
        }
    }
    write("diff.patch", &diff)?;
    let report = check_workspace(CheckInput {
        root: root.clone(),
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Draft,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    if report.findings.is_empty() {
        return Err(format!("{name}: no finding on the changed line"));
    }
    Ok(report.findings)
}

fn one_file(name: &str, text: String) -> Result<bool, String> {
    reached(name, &[("src/lib.rs", text)])
}

#[test]
fn a_unit_test_reaches_through_an_associated_function() -> Result<(), String> {
    let glob = unit_tests("use super::*;");
    assert!(one_file("glob", format!("{TYPE}{INNER}{glob}"))?, "glob");
    let named = unit_tests("use super::Unit;");
    assert!(one_file("named", format!("{TYPE}{INNER}{named}"))?, "named");
    let generic = TYPE
        .replace("Unit(pub u32)", "Unit<T>(pub T)")
        .replace("impl Unit", "impl Unit<u8>");
    assert!(
        one_file("generic", format!("{generic}{INNER}{glob}"))?,
        "generic"
    );
    let assoc = "pub struct Unit;\nimpl Unit {\n    pub fn outer(x: u32) -> u32 {\n        Self::inner(x)\n    }\n    fn inner(x: u32) -> u32 {\n        x + 1\n    }\n}\n";
    assert!(one_file("assoc", format!("{assoc}{glob}"))?, "assoc");
    Ok(())
}

#[test]
fn a_test_in_another_file_reaches_through_the_types_module() -> Result<(), String> {
    let split = |name: &str, tests: &str, file: &str| {
        reached(
            name,
            &[
                (
                    "src/lib.rs",
                    "mod part;\nmod value;\npub use value::Unit;\n".to_string(),
                ),
                ("src/part.rs", INNER.to_string()),
                (
                    "src/value/mod.rs",
                    format!("use crate::part::inner;\n#[cfg(test)]\nmod tests;\n{TYPE}"),
                ),
                (file, tests.to_string()),
                ("src/value/tests.rs", String::new()),
            ][..if file == "src/value/tests.rs" { 4 } else { 5 }],
        )
    };
    let child = format!("use super::*;\n{CASE}");
    assert!(split("child_file", &child, "src/value/tests.rs")?, "child");
    let integration = format!("use subject::Unit;\n{CASE}");
    assert!(
        split("integration", &integration, "tests/a.rs")?,
        "integration"
    );
    Ok(())
}

#[test]
fn a_type_of_the_same_name_from_elsewhere_does_not_carry_the_chain() -> Result<(), String> {
    let local = unit_tests(
        "use super::*;\nstruct Unit;\nimpl Unit {\n    fn outer(_: u32) -> u32 {\n        4\n    }\n}",
    );
    assert!(
        !one_file("local", format!("{TYPE}{INNER}{local}"))?,
        "local"
    );
    let foreign = unit_tests("use other_crate::Unit;");
    assert!(
        !one_file("foreign", format!("{TYPE}{INNER}{foreign}"))?,
        "foreign"
    );
    let renamed = unit_tests("use other_crate::Thing as Unit;");
    assert!(
        !one_file("renamed", format!("{TYPE}{INNER}{renamed}"))?,
        "renamed"
    );
    let rival = "pub mod rival {\n    pub struct Unit;\n    impl Unit {\n        pub fn outer(_: u32) -> u32 {\n            4\n        }\n    }\n}\n";
    let rival_test = unit_tests("use crate::rival::*;");
    assert!(
        !one_file("rival", format!("{TYPE}{INNER}{rival}{rival_test}"))?,
        "rival"
    );
    // A glob from another crate alone may bring its own `Unit`.
    let foreign_glob = format!("use other_crate::*;\n{CASE}");
    let found = reached(
        "foreign_glob",
        &[
            ("src/lib.rs", format!("{TYPE}{INNER}")),
            ("tests/a.rs", foreign_glob),
        ],
    )?;
    assert!(!found, "foreign glob");
    // A test of another target reads its own `Unit`; the library cannot.
    let own = format!(
        "struct Unit;\nimpl Unit {{\n    fn outer(_: u32) -> u32 {{\n        4\n    }}\n}}\n{CASE}"
    );
    let library = format!("{TYPE}{INNER}");
    let found = reached(
        "own_type_in_tests",
        &[("src/lib.rs", library.clone()), ("tests/a.rs", own)],
    )?;
    assert!(!found, "the integration test's own type");
    let glob = unit_tests("use super::*;");
    let found = reached(
        "beside_another_targets_type",
        &[
            ("src/lib.rs", format!("{library}{glob}")),
            ("tests/a.rs", "struct Unit;\n".to_string()),
        ],
    )?;
    assert!(found, "the unit test beside it");
    Ok(())
}

const PARSER: &str = "pub struct Parser<'a> {\n    text: &'a str,\n    at: u32,\n}\nimpl<'a> Parser<'a> {\n    pub fn parse(text: &'a str) -> u32 {\n        BUILD\n        parser.run(3)\n    }\n    fn new(text: &'a str) -> Self {\n        Self { text, at: 0 }\n    }\n    fn run(&mut self, x: u32) -> u32 {\n        x + 1\n    }\n}\n";
const PARSED: &str = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn four() {\n        assert_eq!(Parser::parse(\"a\"), 4);\n    }\n}\n";

#[test]
fn a_method_behind_a_value_the_caller_builds_is_reached() -> Result<(), String> {
    for (name, build) in [
        ("literal", "let mut parser = Parser { text, at: 0 };"),
        ("self_literal", "let mut parser = Self { text, at: 0 };"),
        ("constructor", "let mut parser = Self::new(text);"),
    ] {
        let parser = PARSER.replace("BUILD", build);
        assert!(one_file(name, format!("{parser}{PARSED}"))?, "{name}");
    }
    Ok(())
}

#[test]
fn a_method_on_a_value_of_unread_type_is_not_reached() -> Result<(), String> {
    let elsewhere = PARSER.replace("BUILD", "let mut parser = other_crate::build(text);");
    assert!(
        !one_file("elsewhere", format!("{elsewhere}{PARSED}"))?,
        "another crate's value"
    );
    // `Iterator::count` takes the value before the type's own `&self` method.
    let counted = "pub struct P(u32);\nimpl Iterator for P {\n    type Item = u32;\n    fn next(&mut self) -> Option<u32> {\n        None\n    }\n}\nimpl P {\n    pub fn total() -> usize {\n        let p = P(1);\n        p.count()\n    }\n    fn count(&self) -> usize {\n        let x = self.0 as usize;\n        x + 1\n    }\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn none() {\n        assert_eq!(P::total(), 0);\n    }\n}\n";
    assert!(!one_file("iterator", counted.to_string())?, "iterator");
    let parameter = "pub struct Unit;\nimpl Unit {\n    pub fn inner(x: u32) -> u32 {\n        x + 1\n    }\n}\npub trait Other {\n    fn other() -> u32;\n}\npub fn outer<Unit: Other>() -> u32 {\n    Unit::inner(3)\n}\n";
    let tests = "#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn four() {\n        assert_eq!(outer::<Two>(), 4);\n        assert_eq!(outer(), 4);\n    }\n}\n";
    assert!(
        !one_file("parameter", format!("{parameter}{tests}"))?,
        "a type parameter of the name"
    );
    Ok(())
}

/// A workspace type in an inline module may have the name of a prelude type.
/// Outside that module the bare name is the standard type. Declared at the
/// file's root it is the workspace's for a test module with `use super::*`.
#[test]
fn a_prelude_name_outside_the_types_module_is_the_standard_type() -> Result<(), String> {
    let own_file = "pub struct String(pub u32);\nimpl String {\n    pub fn with_capacity(x: u32) -> u32 {\n        crate::inner(x)\n    }\n}\n";
    let own = format!("pub mod own {{\n{own_file}}}\n");
    let standard = "pub fn entry(x: usize) -> usize {\n    String::with_capacity(x).len()\n}\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn empty() {\n        assert_eq!(entry(2), 0);\n    }\n}\n";
    assert!(!one_file("prelude", format!("{INNER}{own}{standard}"))?);
    let root = "pub struct String(pub u32);\nimpl String {\n    pub fn with_capacity(x: u32) -> u32 {\n        inner(x)\n    }\n}\n";
    let tests = "    #[test]\n    fn four() {\n        assert_eq!(String::with_capacity(3), 4);\n    }\n}\n";
    let seen = format!("#[cfg(test)]\nmod tests {{\n    use super::*;\n{tests}");
    assert!(one_file("at_root", format!("{INNER}{root}{seen}"))?);
    let apart = "mod apart {\n    use crate::own::String;\n    fn _f(_: String) {}\n}\n";
    let heads = [
        (apart, false),
        ("use crate::own::String as Own;\n", false),
        (
            "#[cfg(feature = \"off\")]\nuse crate::own::String;\n",
            false,
        ),
        ("use crate::own::String;\n", true),
    ];
    for (at, (head, seen)) in heads.iter().enumerate() {
        let files = [
            (
                "src/lib.rs",
                format!("pub mod own;\n{head}{INNER}{standard}"),
            ),
            ("src/own.rs", own_file.to_string()),
        ];
        assert_eq!(reached(&format!("import_{at}"), &files)?, *seen, "{head}");
    }
    Ok(())
}

/// `parse` names the type's arguments, so ripr does not follow its call. That
/// must not hide the line from a test that enters through `open`.
#[test]
fn a_tested_caller_that_is_not_followed_does_not_hide_the_one_that_is() -> Result<(), String> {
    let library = |tests: &str| {
        format!(
            "pub struct Host<S>(pub S);\nimpl Host<u8> {{\n    pub fn parse(x: u32) -> u32 {{\n        Host::<u8>::narrow(x)\n    }}\n    pub fn open(x: u32) -> u32 {{\n        Self::narrow(x)\n    }}\n    fn narrow(x: u32) -> u32 {{\n        x + 1\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{tests}}}\n"
        )
    };
    let parse = "    #[test]\n    fn parses() {\n        assert_eq!(Host::parse(3), 4);\n    }\n";
    let open = "    #[test]\n    fn opens() {\n        assert_eq!(Host::open(3), 4);\n    }\n";
    assert!(!one_file("not_followed", library(parse))?);
    assert!(one_file("followed", library(open))?);
    assert!(one_file(
        "both_callers",
        library(&format!("{parse}{open}"))
    )?);
    Ok(())
}

/// `run` is now seen running `aaa`, which calls the changed function too. The
/// exact check through `open` keeps the credit it had without that link.
#[test]
fn a_newly_followed_caller_takes_no_credit_from_another() -> Result<(), String> {
    let lib = |body: &str| {
        format!(
            "pub fn open(x: u32) -> u32 {{\n    inner(x)\n}}\npub struct P;\nimpl P {{\n    fn aaa(x: u32) -> u32 {{\n        inner(x)\n    }}\n}}\npub fn run(x: u32) -> u32 {{\n    P::aaa(x)\n}}\n{INNER}#[cfg(test)]\nmod tests {{\n    use super::*;\n    #[test]\n    fn t() {{\n        {body}\n    }}\n}}\n"
        )
    };
    for (name, last, credited) in [
        ("keeps", "assert_eq!(open(3), 4)", true),
        ("weak_only", "assert!(open(3) > 0)", false),
    ] {
        let body = format!("assert!(run(3) > 0);\n        {last};");
        let found = findings(name, &[("src/lib.rs", lib(&body))])?;
        let exposed = found.iter().any(|f| f.class.as_str() == "exposed");
        assert_eq!(exposed, credited, "{name}: {found:?}");
    }
    Ok(())
}

/// The caller holds the call in code that its run may never take.
#[test]
fn a_call_that_does_not_run_with_the_caller_is_not_followed() -> Result<(), String> {
    let lib = |body: &str| {
        format!(
            "pub struct Unit;\nimpl Unit {{\n    pub fn outer(x: u32) -> u32 {{\n        {body}\n        x.max(1) + 1\n    }}\n    fn inner(x: u32) -> u32 {{\n        x + 1\n    }}\n}}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n{CASE}}}\n"
        )
    };
    let bodies = [
        "Self::inner(x);",
        "Some(x).map(|x| Self::inner(x));",
        "let _f = || Self::inner(x);",
        "let _f = Box::new((|| Self::inner(x), 1));",
        "let _f = async move { Self::inner(x) };",
        "#[cfg(not(test))]\n        Self::inner(x);",
        "#[cfg(not(test))]\n        {\n            Self::inner(x);\n        }",
        "if cfg!(feature = \"off\") {\n            Self::inner(x);\n        }",
    ];
    for (at, body) in bodies.iter().enumerate() {
        let seen = one_file(&format!("runs_{at}"), lib(body))?;
        assert_eq!(seen, at < 2, "{body}");
    }
    let sum = "-> u32 {\n        Self::inner(x);\n        x.max(1) + 1";
    for (at, (tail, runs)) in [
        ("move || Self::inner(x)", false),
        ("return Box::new(move || Self::inner(x));", false),
        ("Box::pin(async move { Self::inner(x) })", false),
        ("(move || Self::inner(x))()", true),
    ]
    .iter()
    .enumerate()
    {
        let made = lib(bodies[0]).replace(sum, &format!("-> impl Sized {{\n        {tail}"));
        assert!(made.contains(tail), "{tail}");
        let made = made.replace("assert_eq!(Unit::outer(3), 4)", "drop(Unit::outer(3))");
        assert_eq!(one_file(&format!("returned_{at}"), made)?, *runs, "{tail}");
    }
    Ok(())
}

/// `pub use part::Unit;` starts at the module the file declares.
#[test]
fn a_bare_reexport_from_a_declared_module_is_followed() -> Result<(), String> {
    let part = format!("{TYPE}{INNER}");
    let tests = unit_tests("    use super::*;");
    let heads = [
        "mod part;\npub use part::Unit;\n",
        "#[cfg(feature = \"off\")]\nmod part;\npub use part::Unit;\n",
        "mod part;\nmod a {\n    pub use part::Unit;\n}\n",
    ];
    for (at, head) in heads.iter().enumerate() {
        let files = [
            ("src/lib.rs", format!("{head}{tests}")),
            ("src/part.rs", part.clone()),
        ];
        assert_eq!(reached(&format!("bare_{at}"), &files)?, at == 0, "{head}");
    }
    Ok(())
}
