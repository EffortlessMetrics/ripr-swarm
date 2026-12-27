//! End-to-end witness for #19619: a test that calls `Type::name(..)` on a type
//! its own file declares (or imports from an inline module of the file) runs
//! that type, so it is not credited to the changed crate type's `name`, but
//! only in the closed form: a plain `#[test]` fn whose body is nothing but
//! assertion macros over such calls, and a test-file method whose parameters
//! and return are primitives and whose body is literals, parameters and
//! operators. Every other shape keeps the reading it had before. The `type`
//! alias of a test-file type is not read.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `qty > 10` on line 5 changes to `qty >= 10`.
const LIB: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

const OTHER: &str = "mod other {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n";

const TEST: &str = "#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n";

fn predicate_class(lib: &str, test: &str) -> Result<ExposureClass, String> {
    predicate_class_files(lib, &[("tests/t.rs", test)])
}

fn predicate_class_files(lib: &str, files: &[(&str, &str)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-test-file-type-{}-{sequence}",
            std::process::id()
        )),
    };
    let root = &repo.root;
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("src dir: {error}"))?;
    std::fs::create_dir_all(root.join("tests")).map_err(|error| format!("tests dir: {error}"))?;
    let write = |path: &str, text: &str| {
        if let Some(parent) = root.join(path).parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path}: {error}"))?;
        }
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    for (path, text) in files {
        write(path, text)?;
    }
    let lines = lib.lines().collect::<Vec<_>>();
    let new = lines
        .get(4)
        .ok_or_else(|| "lib has a fifth line".to_string())?;
    let old = new.replace(">= 10", "> 10");
    let before = lines.iter().take(4).fold(String::new(), |mut text, line| {
        text.push_str(&format!(" {line}\n"));
        text
    });
    let after = lines.iter().skip(5).fold(String::new(), |mut text, line| {
        text.push_str(&format!(" {line}\n"));
        text
    });
    let count = lines.len();
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{before}-{old}\n+{new}\n{after}"
        ),
    )?;
    let output = check_workspace(CheckInput {
        root: root.clone(),
        base: None,
        diff_file: Some(root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check failed: {error}"))?;
    let findings: Vec<Finding> = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family.as_str() == "predicate")
        .collect();
    match findings.as_slice() {
        [only] => Ok(only.class.clone()),
        other => Err(format!("one predicate finding expected: {other:?}")),
    }
}

/// Whether the test stays related to the owner: a kept reading is `exposed`,
/// or `weakly_exposed` when a same-named test-file type with the method
/// withholds the bare `C::check(10)` boundary input (#19638, RIPR-SPEC-0186).
/// A withheld test leaves the owner with no related test.
fn stays_related(class: &ExposureClass) -> bool {
    matches!(class, ExposureClass::Exposed | ExposureClass::WeaklyExposed)
}

fn withheld(name: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(LIB, test)?;
    if stays_related(&class) {
        return Err(format!(
            "{name}: a test-file type's call was credited\n{test}"
        ));
    }
    Ok(())
}

fn kept(name: &str, lib: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(lib, test)?;
    if !stays_related(&class) {
        return Err(format!(
            "{name}: a real call lost its credit ({class:?})\n{test}"
        ));
    }
    Ok(())
}

fn t(body: &str) -> String {
    format!("#[test]\nfn t() {{\n{body}}}\n")
}

#[test]
fn a_type_the_test_file_brings_into_scope_is_not_the_crate_type() -> Result<(), String> {
    let cases: Vec<(&str, String)> = vec![
        ("explicit use", format!("use other::C;\n\n{OTHER}\n{TEST}")),
        (
            "struct at the file root",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n".to_string(),
        ),
        ("glob of an inline module (plain pub)", format!("use other::*;\n\n{OTHER}\n{TEST}")),
        ("self path", format!("use self::other::C;\n\n{OTHER}\n{TEST}")),
        (
            "super path from a test module",
            format!("{OTHER}\nmod tests {{\n    use super::other::C;\n\n    #[test]\n    fn t() {{\n        assert_eq!(C::check(10), false);\n    }}\n}}\n"),
        ),
        (
            "root type through a super glob",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\nmod tests {\n    use super::*;\n\n    #[test]\n    fn t() {\n        assert_eq!(C::check(10), false);\n    }\n}\n".to_string(),
        ),
        (
            "root type in a cfg(test) module",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn t() {\n        assert_eq!(C::check(10), false);\n    }\n}\n".to_string(),
        ),
        (
            "a boolean assertion and a second call",
            format!(
                "use other::C;\n\n{OTHER}\n{}",
                t("    assert!(!C::check(10));\n    assert_ne!(C::check(3), true);\n")
            ),
        ),
    ];
    for (name, test) in &cases {
        withheld(name, test)?;
    }
    Ok(())
}

#[test]
fn a_call_that_reaches_the_crate_type_keeps_its_credit() -> Result<(), String> {
    let call = "    assert_eq!(C::check(10), false);\n";
    let cases: Vec<(&str, String)> = vec![
        (
            "explicit crate import",
            format!("use demo::C;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "fully qualified",
            format!(
                "use other::C;\n\n{OTHER}\n{}",
                t("    assert_eq!(demo::C::check(10), false);\n")
            ),
        ),
        (
            "rival module never imported, glob",
            format!("use demo::*;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "explicit crate import beats a rival glob",
            format!("use demo::C;\nuse other::*;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "rival glob before an explicit crate import",
            format!("use other::*;\nuse demo::C;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "renamed rival import is not the bound name",
            format!("use demo::C;\nuse other::C as C2;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "a call of each type in one test",
            format!(
                "use other::C;\n\n{OTHER}\n{}",
                t(&format!(
                    "{call}    assert_eq!(demo::C::check(10), false);\n"
                ))
            ),
        ),
        (
            "a rival test beside a real test",
            format!(
                "use other::C;\n\n{OTHER}\n{TEST}\n#[test]\nfn real() {{\n    assert_eq!(demo::C::check(10), false);\n}}\n"
            ),
        ),
        (
            "alias of the crate type",
            format!("type C = demo::C;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "type alias of a test-file type is not read",
            format!(
                "use demo::*;\n\nmod other {{\n    pub struct D;\n\n    impl D {{\n        pub fn check(q: u32) -> bool {{\n            q > 10\n        }}\n    }}\n}}\n\ntype C = other::D;\n\n{TEST}"
            ),
        ),
        (
            "an unrelated sibling declaration",
            format!("use demo::C;\n\nmod sib {{\n    pub struct C;\n}}\n\n{OTHER}\n{TEST}"),
        ),
        (
            "inner crate import over an outer rival import",
            format!(
                "use other::C;\n\n{OTHER}\n{}",
                t(&format!("    use demo::C;\n{call}"))
            ),
        ),
        (
            "underscore rename of the rival",
            format!("use demo::C;\nuse other::C as _;\n\n{OTHER}\n{TEST}"),
        ),
        (
            "pub(self) rival behind a glob beside a crate glob",
            format!(
                "use demo::*;\nuse other::*;\n\nmod other {{\n    pub(self) struct C;\n\n    impl C {{\n        pub fn check(q: u32) -> bool {{\n            q > 10\n        }}\n    }}\n}}\n\n{TEST}"
            ),
        ),
        (
            "pub(crate) rival behind a glob beside a crate glob",
            format!(
                "use demo::*;\nuse other::*;\n\nmod other {{\n    pub(crate) struct C;\n\n    impl C {{\n        pub fn check(q: u32) -> bool {{\n            q > 10\n        }}\n    }}\n}}\n\n{TEST}"
            ),
        ),
        (
            "more than 32 declarations of the type name",
            format!(
                "use other::C;\n\n{OTHER}\n{}\n{TEST}",
                (0..33)
                    .map(|n| format!("mod sib{n} {{\n    pub struct C;\n}}\n"))
                    .collect::<String>()
            ),
        ),
    ];
    for (name, test) in &cases {
        kept(name, LIB, test)?;
    }
    // The cap row's control: a few sibling declarations still withhold.
    withheld(
        "a few sibling declarations",
        &format!(
            "use other::C;\n\n{OTHER}\n{}\n{TEST}",
            (0..3)
                .map(|n| format!("mod sib{n} {{\n    pub struct C;\n}}\n"))
                .collect::<String>()
        ),
    )?;
    Ok(())
}

#[test]
fn a_test_outside_the_closed_form_keeps_the_credit() -> Result<(), String> {
    let call = "    assert_eq!(C::check(10), false);\n";
    let with_other = |test: String| format!("use other::C;\n\n{OTHER}\n{test}");
    let cases: Vec<(&str, String)> = vec![
        (
            "use in the test fn under a crate glob",
            format!("use demo::*;\n\n{OTHER}\n{}", t(&format!("    use other::C;\n{call}"))),
        ),
        (
            "use in a nested block under a crate glob",
            format!(
                "use demo::*;\n\n{OTHER}\n{}",
                t(&format!("    {{\n        use other::C;\n    {call}    }}\n"))
            ),
        ),
        (
            "block-local struct",
            format!("use demo::*;\n\n{}", t("    struct C;\n\n    impl C {\n        fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n    assert_eq!(C::check(10), false);\n")),
        ),
        (
            "inner import of the test-file type over an outer crate import",
            format!("use demo::C;\n\n{OTHER}\n{}", t(&format!("    use other::C;\n{call}"))),
        ),
        (
            "a let binding in the test",
            with_other(t("    let r = C::check(10);\n    assert_eq!(r, false);\n")),
        ),
        (
            "a second assertion through a helper that reaches the crate",
            with_other(format!(
                "fn real() -> bool {{\n    demo::C::check(10)\n}}\n\n{}",
                t(&format!("{call}    assert_eq!(real(), false);\n"))
            )),
        ),
        (
            "a fn item of the crate used as a value beside the rival call",
            with_other(t(&format!(
                "    let f = demo::C::check;\n{call}    assert_eq!(f(10), false);\n"
            ))),
        ),
        (
            "a call of a crate fn through a qualified path beside the rival call",
            with_other(t(&format!("{call}    assert_eq!(demo::C::check(10), false);\n"))),
        ),
        (
            "a test returning a result",
            with_other("#[test]\nfn t() -> Result<(), String> {\n    assert_eq!(C::check(10), false);\n    Ok(())\n}\n".to_string()),
        ),
        (
            "a method call in the assertion",
            with_other(t("    assert_eq!(C::check(10).clone(), false);\n")),
        ),
        (
            "a format capture in the assertion",
            with_other(t("    assert_eq!(C::check(10), false, \"{LIMIT}\");\n")),
        ),
    ];
    // #19523: a nested block's `use other::C` rebinds `C`, so the pin refuses.
    for (name, test) in cases.iter().filter(|c| !c.0.contains("nested")) {
        kept(name, LIB, test)?;
    }
    Ok(())
}

/// A lib with items a rival body could reach: `W` (an operator and a `Drop`)
/// and `LIMIT`, appended below the changed line.
fn lib_with_reachable_items() -> String {
    format!(
        "{LIB}\n#[derive(Clone, Copy)]\npub struct W;\n\nimpl std::ops::Add for W {{\n    type Output = bool;\n\n    fn add(self, _other: W) -> bool {{\n        true\n    }}\n}}\n\nimpl Drop for W {{\n    fn drop(&mut self) {{}}\n}}\n\npub const LIMIT: u32 = 10;\n"
    )
}

#[test]
fn a_rival_body_that_can_run_crate_code_keeps_the_credit() -> Result<(), String> {
    let lib = lib_with_reachable_items();
    let rival = |imports: &str, body: &str| {
        format!(
            "use other::C;\n\nmod other {{\n{imports}    pub struct C;\n\n    impl C {{\n        pub fn check(q: u32) -> bool {{\n            {body}\n        }}\n    }}\n}}\n\n{TEST}"
        )
    };
    let cases: Vec<(&str, String)> = vec![
        (
            "an operator on a crate type",
            rival("    use demo::W;\n", "W + W"),
        ),
        (
            "a Drop of a crate type",
            rival("    use demo::W;\n", "let _w = W; false"),
        ),
        (
            "a const read",
            rival("    use demo::LIMIT;\n", "q > LIMIT"),
        ),
        ("a method call", rival("", "q.pow(2) > 10")),
        ("a cast", rival("", "(q as u64) > 10")),
        ("a let binding", rival("", "let r = q > 10; r")),
        (
            "an attribute on the method",
            "use other::C;\n\nmod other {\n    pub struct C;\n\n    impl C {\n        #[inline]\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n".to_string(),
        ),
        (
            "a primitive name rebound in the file",
            format!("use other::C;\n\n{OTHER}\nmod shadow {{\n    pub struct u32;\n}}\n\n{TEST}"),
        ),
    ];
    for (name, test) in &cases {
        kept(name, &lib, test)?;
    }
    // The same shapes with the plain rival body withhold.
    withheld(
        "a rival body of parameters and operators",
        &format!("use other::C;\n\n{OTHER}\n{TEST}"),
    )?;
    Ok(())
}

#[test]
fn a_shape_the_reader_stands_down_on_reads_exactly_as_before() -> Result<(), String> {
    let with_other = |test: &str| format!("use other::C;\n\n{OTHER}\n{test}");
    // The classes below are the ones the unmodified analyzer gives these
    // files (the candidate's base): standing down must not move them.
    let cases: Vec<(&str, String, ExposureClass)> = vec![
        // A crate macro of an assertion macro's name can call the crate.
        (
            "an import spelled like an assertion macro",
            "use demo::assert;\n\npub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert!(!C::check(10));\n}\n".to_string(),
            ExposureClass::WeaklyExposed,
        ),
        (
            "a macro_use extern crate",
            "#[macro_use]\nextern crate demo;\n\npub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert!(!C::check(10));\n}\n".to_string(),
            ExposureClass::WeaklyExposed,
        ),
        (
            "a rival call inside a nested fn",
            with_other(&t(
                "    fn k() {\n        assert_eq!(C::check(10), false);\n    }\n    k();\n",
            )),
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "a cfg_attr on the test",
            with_other(
                "#[test]\n#[cfg_attr(test, allow(unused))]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n",
            ),
            ExposureClass::StaticUnknown,
        ),
        // `use pm::test;` makes `#[test]` a proc macro that can rewrite the fn.
        (
            "an imported `test` attribute",
            format!("use other::test;\n\n{}", with_other(TEST)),
            ExposureClass::StaticUnknown,
        ),
        (
            "an extra #[ignore] attribute on the test",
            with_other(
                "#[test]\n#[ignore]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n",
            ),
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "an async test",
            with_other(
                "#[test]\nasync fn t() {\n    assert_eq!(C::check(10), false);\n}\n",
            ),
            ExposureClass::StaticUnknown,
        ),
        (
            "a generic rival method",
            "use other::C;\n\nmod other {\n    pub struct C;\n\n    impl C {\n        pub fn check<T>(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check::<u8>(10), false);\n}\n"
                .to_string(),
            ExposureClass::ReachableUnrevealed,
        ),
        (
            "a rival method with a self receiver",
            "use other::C;\n\nmod other {\n    pub struct C;\n\n    impl C {\n        pub fn check(&self, q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(&C, 10), false);\n}\n"
                .to_string(),
            ExposureClass::WeaklyExposed,
        ),
        (
            "a rival method with a reference parameter",
            "use other::C;\n\nmod other {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: &u32) -> bool {\n            *q > 10\n        }\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(&10), false);\n}\n"
                .to_string(),
            ExposureClass::WeaklyExposed,
        ),
    ];
    for (name, test, expected) in &cases {
        let class = predicate_class(LIB, test)?;
        if class != *expected {
            return Err(format!(
                "{name}: expected the earlier reading {expected:?}, got {class:?}\n{test}"
            ));
        }
    }
    Ok(())
}

#[test]
fn an_unreadable_binding_keeps_the_credit() -> Result<(), String> {
    // Each rival binding is one the reader does not settle, so the credit
    // stays as before (stand-down, not a claim that the call is the crate's).
    let cases: Vec<(&str, String)> = vec![
        ("cfg on the rival module", format!("use other::C;\n\n#[cfg(test)]\n{OTHER}\n{TEST}")),
        (
            "macro-generated rival",
            "use demo::*;\n\nmacro_rules! make {\n    () => {\n        pub struct C;\n\n        impl C {\n            pub fn check(q: u32) -> bool {\n                q > 10\n            }\n        }\n    };\n}\n\nmake!();\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n".to_string(),
        ),
        (
            "re-exported rival",
            format!("use other::C;\n\nmod other {{\n    pub use self::inner::C;\n\n    mod inner {{\n        pub struct C;\n\n        impl C {{\n            pub fn check(q: u32) -> bool {{\n                q > 10\n            }}\n        }}\n    }}\n}}\n\n{TEST}"),
        ),
    ];
    for (name, test) in &cases {
        kept(name, LIB, test)?;
    }
    Ok(())
}

#[test]
fn a_test_file_type_that_forwards_to_the_crate_keeps_the_credit() -> Result<(), String> {
    let call = "#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n";
    let rival = |body: &str| {
        format!(
            "pub struct C;\n\nimpl C {{\n    pub fn check(q: u32) -> bool {{\n        {body}\n    }}\n}}\n"
        )
    };
    let cases: Vec<(&str, String)> = vec![
        (
            "direct forward",
            format!("{}\n{call}", rival("demo::C::check(q)")),
        ),
        (
            "forward through a helper fn",
            format!(
                "fn helper(q: u32) -> bool {{\n    demo::C::check(q)\n}}\n\n{}\n{call}",
                rival("helper(q)")
            ),
        ),
        (
            "forward through a renamed import",
            format!(
                "use demo::C as Real;\n\n{}\n{call}",
                rival("Real::check(q)")
            ),
        ),
        (
            "forward from a rival module",
            format!(
                "use other::C;\n\nmod other {{\n    pub struct C;\n\n    impl C {{\n        pub fn check(q: u32) -> bool {{\n            demo::C::check(q)\n        }}\n    }}\n}}\n\n{call}"
            ),
        ),
        (
            "forward by a method call",
            format!("{}\n{call}", rival("(q as u64).max(0) > 10 && demo::C::check(q)")),
        ),
        (
            "wrapper struct behind a type alias",
            "struct W;\n\nimpl W {\n    fn check(q: u32) -> bool {\n        demo::C::check(q)\n    }\n}\n\ntype C = W;\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "two inherent methods are not one candidate",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 11\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "a trait impl of the rival providing the name",
            "pub struct C;\n\ntrait Check {\n    fn check(q: u32) -> bool;\n}\n\nimpl Check for C {\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "a block-local import inside macro arguments",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!({ use demo::C; C::check(10) }, false);\n}\n"
                .to_string(),
        ),
        (
            "a block-local import over a rival import, inside macro arguments",
            "mod other {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\nuse other::C;\n\n#[test]\nfn t() {\n    assert_eq!({ use demo::C; C::check(10) }, false);\n}\n"
                .to_string(),
        ),
    ];
    for (name, test) in &cases {
        kept(name, LIB, test)?;
    }
    Ok(())
}

#[test]
fn a_rival_the_compiler_may_not_see_keeps_the_credit() -> Result<(), String> {
    let cases: Vec<(&str, String)> = vec![
        (
            "an inner cfg in the rival impl removes the method; a trait default forwards",
            "pub struct C;\n\nimpl C {\n    #![cfg(any())]\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\npub trait Tr {\n    fn check(q: u32) -> bool {\n        demo::C::check(q)\n    }\n}\n\nimpl Tr for C {}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "a private rival method is skipped for a trait default that forwards",
            "mod a {\n    pub struct C;\n\n    impl C {\n        fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\nuse a::C;\n\npub trait Tr {\n    fn check(q: u32) -> bool {\n        demo::C::check(q)\n    }\n}\n\nimpl Tr for C {}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "a cfg-gated module holding the rival impl; a trait default forwards",
            "pub struct C;\n\n#[cfg(any())]\nmod extra {\n    use super::C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\npub trait Tr {\n    fn check(q: u32) -> bool {\n        demo::C::check(q)\n    }\n}\n\nimpl Tr for C {}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "the rival impl inside a const block",
            "pub struct C;\n\nconst _: () = {\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n};\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
        (
            "an imported `derive` attribute may rewrite the rival module",
            "use other::derive;\n\n#[derive(Debug)]\nmod inner {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\nuse inner::C;\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n"
                .to_string(),
        ),
    ];
    for (name, test) in &cases {
        kept(name, LIB, test)?;
    }
    Ok(())
}

#[test]
fn crate_paths_keep_the_credit() -> Result<(), String> {
    // `tests/common/mod.rs` is a module of `tests/t.rs`, so its `crate::other`
    // is `t.rs`'s re-export of the crate type, not the module file's own
    // `other`.
    let common = "use crate::other::C;\n\nmod other {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), true);\n}\n";
    let class = predicate_class_files(
        LIB,
        &[
            (
                "tests/t.rs",
                "mod common;\n\nmod other {\n    pub use demo::C;\n}\n",
            ),
            ("tests/common/mod.rs", common),
        ],
    )?;
    if !stays_related(&class) {
        return Err(format!(
            "a real call from tests/common lost its credit ({class:?})"
        ));
    }
    // A root that another test file mounts with `mod t;` is compiled again
    // there, with `crate::other` naming that file's re-export.
    let root_test = common.replace("true", "false");
    let class = predicate_class_files(
        LIB,
        &[
            ("tests/t.rs", &root_test),
            (
                "tests/y.rs",
                "mod t;\n\nmod other {\n    pub use demo::C;\n}\n",
            ),
        ],
    )?;
    if !stays_related(&class) {
        return Err(format!(
            "a root mounted by another test lost its credit ({class:?})"
        ));
    }
    // `crate::` is not read even in an unmounted root: `#[path]` from `src/`
    // or `include!` can compile the same text under another root.
    let class = predicate_class_files(LIB, &[("tests/t.rs", common)])?;
    if !stays_related(&class) {
        return Err(format!("a `crate::` binding was read ({class:?})"));
    }
    Ok(())
}

#[test]
fn a_test_file_another_file_may_mount_keeps_the_credit() -> Result<(), String> {
    // The mounting file compiles the same text under its own macros (a
    // `macro_rules! assert` before `mod t;` calls the crate), crate root and
    // edition, so the reader stands down.
    let test = format!("use other::C;\n\n{OTHER}\n{TEST}");
    let mounts = [
        ("a `mod t;` in another test", "mod t;\n"),
        (
            "a macro-built `mod $n;`",
            "macro_rules! m {\n    ($n:ident) => {\n        mod $n;\n    };\n}\n\nm!(t);\n",
        ),
        (
            "include! imported under another name",
            "mod z {\n    use std::include as inc;\n\n    inc!(\"t.rs\");\n}\n",
        ),
        (
            "a macro-built path attribute",
            "macro_rules! at {\n    ($a:meta) => {\n        #[$a]\n        mod q;\n    };\n}\n\nat!(path = \"t.rs\");\n",
        ),
        ("a `macro_use` anywhere", "#[macro_use]\nmod helpers {}\n"),
        (
            "an assertion-named `macro_rules!` anywhere",
            "macro_rules! assert_ne {\n    ($a:expr, $b:expr) => {\n        ::std::assert!(!::demo::C::check(10))\n    };\n}\n",
        ),
        (
            "a `mod T;` on a case-insensitive file system",
            "#[allow(non_snake_case)]\nmod T;\n",
        ),
        (
            "an include! of the file",
            "mod inner {\n    include!(\"t.rs\");\n}\n",
        ),
    ];
    for (name, mount) in mounts {
        let class = predicate_class_files(LIB, &[("tests/t.rs", &test), ("tests/y.rs", mount)])?;
        if !stays_related(&class) {
            return Err(format!(
                "{name}: a mounted test file lost its credit ({class:?})"
            ));
        }
    }
    // A `mod tests;` elsewhere names `tests/` only as a directory: a file
    // there is mounted by it only as `tests/mod.rs`.
    let class = predicate_class_files(
        LIB,
        &[
            ("tests/t.rs", &test),
            ("tests/y.rs", "#[cfg(test)]\nmod tests;\n"),
        ],
    )?;
    if stays_related(&class) {
        return Err("a `mod tests;` elsewhere switched the reader off".to_string());
    }
    // `include_str!` reads data, not items: the reader still withholds.
    let class = predicate_class_files(
        LIB,
        &[
            ("tests/t.rs", &test),
            (
                "tests/y.rs",
                "#[test]\nfn y() {\n    assert!(!include_str!(\"t.rs\").is_empty());\n}\n",
            ),
        ],
    )?;
    if stays_related(&class) {
        return Err("an include_str! elsewhere switched the reader off".to_string());
    }
    Ok(())
}

#[test]
fn an_edition_2015_package_keeps_the_credit() -> Result<(), String> {
    // The reader does not model edition 2015 paths (`use a::C` inside a
    // module reads from the crate root), so it stands down for the whole
    // package, here even where the root-level reading would agree.
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2015\"\n\n[workspace]\n";
    let test = format!("use other::C;\n\n{OTHER}\n{TEST}");
    let class = predicate_class_files(LIB, &[("Cargo.toml", manifest), ("tests/t.rs", &test)])?;
    if !stays_related(&class) {
        return Err(format!(
            "an edition 2015 package lost its credit ({class:?})"
        ));
    }
    // An edition 2015 member can mount the file (even through a macro of an
    // unindexed crate) and read it from its own crate root, so any indexed
    // file in such a package stands the reader down.
    let root = "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\nmembers = [\"old\"]\n";
    let old = "[package]\nname = \"old\"\nversion = \"0.0.0\"\nedition = \"2015\"\n";
    let class = predicate_class_files(
        LIB,
        &[
            ("Cargo.toml", root),
            ("old/Cargo.toml", old),
            ("old/src/lib.rs", "pub fn f() {}\n"),
            ("tests/t.rs", &test),
        ],
    )?;
    if !stays_related(&class) {
        return Err(format!(
            "an edition 2015 member lost the credit ({class:?})"
        ));
    }
    Ok(())
}
