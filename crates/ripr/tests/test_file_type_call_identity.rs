//! End-to-end witness for #19619: a test that calls `Type::name(..)` on a type
//! its own file declares (or imports from an inline module of the file) runs
//! that type, so it is not credited to the changed crate type's `name`.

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
        std::fs::write(root.join(path), text).map_err(|error| format!("write {path}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", lib)?;
    write("tests/t.rs", test)?;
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

fn withheld(name: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(LIB, test)?;
    if class == ExposureClass::Exposed {
        return Err(format!(
            "{name}: a test-file type's call was credited\n{test}"
        ));
    }
    Ok(())
}

fn kept(name: &str, lib: &str, test: &str) -> Result<(), String> {
    let class = predicate_class(lib, test)?;
    if class != ExposureClass::Exposed {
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
    let call = "    assert_eq!(C::check(10), false);\n";
    let cases: Vec<(&str, String)> = vec![
        ("explicit use", format!("use other::C;\n\n{OTHER}\n{TEST}")),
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
            "struct at the file root",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n#[test]\nfn t() {\n    assert_eq!(C::check(10), false);\n}\n".to_string(),
        ),
        (
            "type alias of a test-file type",
            format!("use demo::*;\n\nmod other {{\n    pub struct D;\n\n    impl D {{\n        pub fn check(q: u32) -> bool {{\n            q > 10\n        }}\n    }}\n}}\n\ntype C = other::D;\n\n{TEST}"),
        ),
        ("glob of an inline module", format!("use other::*;\n\n{OTHER}\n{TEST}")),
        ("self path", format!("use self::other::C;\n\n{OTHER}\n{TEST}")),
        ("crate path", format!("use crate::other::C;\n\n{OTHER}\n{TEST}")),
        (
            "super path from a test module",
            format!("{OTHER}\nmod tests {{\n    use super::other::C;\n\n    #[test]\n    fn t() {{\n        assert_eq!(C::check(10), false);\n    }}\n}}\n"),
        ),
        (
            "root type through a super glob",
            "pub struct C;\n\nimpl C {\n    pub fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\nmod tests {\n    use super::*;\n\n    #[test]\n    fn t() {\n        assert_eq!(C::check(10), false);\n    }\n}\n".to_string(),
        ),
        (
            "block-local struct",
            format!("use demo::*;\n\n{}", t("    struct C;\n\n    impl C {\n        fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n    assert_eq!(C::check(10), false);\n")),
        ),
        (
            "inner import of the test-file type over an outer crate import",
            format!("use demo::C;\n\n{OTHER}\n{}", t(&format!("    use other::C;\n{call}"))),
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
    ];
    for (name, test) in &cases {
        kept(name, LIB, test)?;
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
