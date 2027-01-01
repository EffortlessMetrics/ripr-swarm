//! End-to-end witness that naming the error type is not comparing a variant
//! (#21698).
//!
//! The change turns `return Err(Error::Bad)` into `Err(Error::Empty)` in the
//! empty-input branch. `assert_eq!(level("abc"), Ok::<u64, Error>(3))` never
//! enters that branch, yet read `exposed` because the turbofish names `Error`.

use ripr::{CheckInput, CheckOutput, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const SOURCE: &str = r#"#[derive(Debug, PartialEq)]
pub enum Error { Empty, Bad }
pub fn level(text: &str) -> Result<u64, Error> {
    if text.is_empty() {
        return Err(Error::Empty);
    }
    Ok(text.len() as u64)
}
"#;

const DIFF: &str = r#"diff --git a/src/lib.rs b/src/lib.rs
index 70a45ae..89345c2 100644
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -2,7 +2,7 @@
 pub enum Error { Empty, Bad }
 pub fn level(text: &str) -> Result<u64, Error> {
     if text.is_empty() {
-        return Err(Error::Bad);
+        return Err(Error::Empty);
     }
     Ok(text.len() as u64)
 }
"#;

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(assertion: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ripr-error-type-argument-{}-{sequence}",
            std::process::id()
        ));
        let repo = Self { root };
        let root = &repo.root;
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create test directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        std::fs::write(root.join("src/lib.rs"), SOURCE)
            .map_err(|error| format!("write source failed: {error}"))?;
        std::fs::write(
            root.join("tests/it.rs"),
            format!(
                "use demo::Error;\nuse demo::level;\n\n#[test]\nfn t() {{\n    {assertion}\n}}\n"
            ),
        )
        .map_err(|error| format!("write test failed: {error}"))?;
        std::fs::write(root.join("diff.patch"), DIFF)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(repo)
    }

    fn check(&self) -> Result<CheckOutput, String> {
        check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// `(family, class)` of the `error_path` and `return_value` rows on the
/// changed line, after asserting that both rows exist.
fn readings(assertion: &str) -> Result<Vec<(&'static str, String)>, String> {
    let repo = TempRepo::create(assertion)?;
    let output = repo.check()?;
    let mut found = Vec::new();
    for (family, name) in [
        (ProbeFamily::ErrorPath, "error_path"),
        (ProbeFamily::ReturnValue, "return_value"),
    ] {
        let finding = output
            .findings
            .iter()
            .find(|finding| finding.probe.family == family && finding.probe.location.line == 5)
            .ok_or_else(|| format!("`{assertion}`: no {name} finding on line 5"))?;
        found.push((name, finding.class.as_str().to_string()));
    }
    Ok(found)
}

#[test]
fn a_pin_of_the_changed_variant_keeps_its_credit() -> Result<(), String> {
    for assertion in [
        r#"assert_eq!(level(""), Err(Error::Empty));"#,
        r#"assert_eq!(level(""), Err::<u64, Error>(Error::Empty));"#,
        r#"assert_eq!(level(""), Err::<u64, _>(Error::Empty));"#,
        r#"assert_eq!(level(""), Result::<u64, Error>::Err(Error::Empty));"#,
        r#"assert!(matches!(level(""), Err::<u64, Error>(Error::Empty)));"#,
        r#"assert_eq!(level("").unwrap_err(), Error::Empty);"#,
        r#"assert_eq!(level("").unwrap_err(), (0, Error::Empty).1);"#,
        r#"assert_eq!(level("").err(), Option::<Error>::Some(Error::Empty));"#,
        "let want = Error::Empty;\n    assert_eq!(level(\"\"), Err::<u64, Error>(want));",
        // A qualified path's generic comma does not split a tuple element.
        "struct W;\n    trait C<A, B> { fn conv() -> u8 { 1 } }\n    impl C<u8, u16> for W {}\n    assert!((<W as C<u8, u16>>::conv(), matches!(level(\"\"), Err(Error::Empty))).1);",
        // A comparison after a variant named like a std type is no type list.
        "#[derive(PartialEq, PartialOrd)]\n    enum Kind { Box, Vec, Other }\n    let k = Kind::Other;\n    assert!(Kind::Vec < k && matches!(level(\"\"), Err(Error::Empty)) && k > Kind::Box);",
        "#[derive(PartialEq, PartialOrd)]\n    enum Kind { Box, Vec, Other }\n    let k = Kind::Other;\n    assert!(Kind::Vec < k && matches!(level(\"\"), Err(e) if e == Error::Empty) && k > Kind::Vec);",
    ] {
        for (family, class) in readings(assertion)? {
            assert_eq!(class, "exposed", "`{assertion}` {family}");
        }
    }
    Ok(())
}

#[test]
fn an_assertion_that_only_names_the_error_type_is_not_exposed() -> Result<(), String> {
    let plain = readings(r#"assert_eq!(level("abc"), Ok(3));"#)?;
    for (family, class) in &plain {
        assert_eq!(class, "weakly_exposed", "plain Ok(3) {family}");
    }
    for assertion in [
        r#"assert_eq!(level("abc"), Ok::<u64, Error>(3));"#,
        r#"assert_eq!(level("abc"), Ok::<_, Error>(3));"#,
        r#"assert_eq!(level("abc"), Ok :: < _ , demo::Error > (3));"#,
        r#"assert_eq!(level("abc"), Result::<u64, Error>::Ok(3));"#,
        r#"assert_eq!(level("abc"), <Result<u64, Error>>::Ok(3));"#,
        r#"assert!(matches!(level("abc"), Ok::<u64, Error>(3)));"#,
        r#"assert_eq!(level("abc").unwrap(), (3, Error::Empty).0);"#,
        r#"assert_eq!(level("abc").unwrap(), [(3, Error::Empty)][0].0);"#,
        r#"assert_eq!(level("äβ").unwrap(), ("é".len() as u64 + 2, Error::Empty).0);"#,
        r#"assert_eq!(level("abc").unwrap(), size_of::<Error>() as u64 + 2);"#,
        r#"assert_eq!(level("abc").err(), None::<Error>);"#,
    ] {
        assert_eq!(readings(assertion)?, plain, "`{assertion}`");
    }
    Ok(())
}

/// #23363: a literal behind grouping parentheses, a struct literal read for
/// another field, and an array literal read only for its length still name
/// the error without comparing it.
#[test]
fn a_discarded_field_or_counted_element_is_not_exposed() -> Result<(), String> {
    let plain = readings(r#"assert_eq!(level("abc"), Ok(3));"#)?;
    for assertion in [
        r#"assert_eq!(level("abc").unwrap(), ((3, Error::Empty,)).0);"#,
        r#"assert_eq!(level("abc").unwrap(), (((3, Error::Empty))).0);"#,
        "struct P { n: u64, _e: Error }\n    assert_eq!(level(\"abc\").unwrap(), P { n: 3, _e: Error::Empty }.n);",
        "struct P { n: u64, _e: Error }\n    let n = 3;\n    assert_eq!(level(\"abc\").unwrap(), P { _e: Error::Empty, n }.n);",
        "mod m { pub struct P { pub n: u64, pub _e: demo::Error } }\n    assert_eq!(level(\"abc\").unwrap(), m::P { n: 3, _e: Error::Empty }.n);",
        r#"assert_eq!(level("abc").unwrap(), [Error::Empty].len() as u64 + 2);"#,
        r#"assert_eq!(level("abc").unwrap(), vec![Error::Empty, Error::Bad].len() as u64 + 1);"#,
        r#"assert_eq!(level("abc").unwrap(), [3, (4, Error::Empty).0][0usize]);"#,
        // A negation and a match arm start a new expression.
        r#"assert_eq!(level("abc").unwrap(), u64::from(![Error::Empty].is_empty()) + 2);"#,
        r#"assert_eq!(level("abc").unwrap(), match 1 { _ => [Error::Empty].len() as u64 + 2 });"#,
    ] {
        assert_eq!(readings(assertion)?, plain, "`{assertion}`");
    }
    Ok(())
}

/// #23363 controls: the same spellings keep their credit when the element,
/// field or index they keep is the changed variant.
#[test]
fn a_kept_field_or_element_keeps_its_credit() -> Result<(), String> {
    for assertion in [
        r#"assert_eq!(level("").unwrap_err(), ((3, Error::Empty,)).1);"#,
        r#"assert_eq!(level("").unwrap_err(), (((3, Error::Empty))).1);"#,
        "struct P { _n: u64, e: Error }\n    assert_eq!(level(\"\").unwrap_err(), P { _n: 3, e: Error::Empty }.e);",
        "mod m { pub struct P { pub _n: u64, pub e: demo::Error } }\n    assert_eq!(level(\"\").unwrap_err(), m::P { e: Error::Empty, _n: 3 }.e);",
        // A raw field name is not cut short at its `#`.
        "struct R { r: u64, r#type: Error }\n    assert_eq!(level(\"\").unwrap_err(), R { r: 3, r#type: Error::Empty }.r#type);",
        // A macro's bracket is not an array literal.
        r#"assert_eq!(level("").unwrap_err(), vec![Error::Bad, Error::Empty][1]);"#,
        // A block or a match body is not a struct literal.
        "struct P { _n: u64, e: Error }\n    assert_eq!(level(\"\").unwrap_err(), match 1 { _ => P { _n: 3, e: Error::Empty } }.e);",
        r#"assert_eq!(level(""), [Err(Error::Empty), Ok(3)][0usize]);"#,
        r#"assert_eq!(level("").unwrap_err(), [Error::Empty][0usize]);"#,
        // The counted literal picks the index of the kept element.
        r#"assert_eq!(level("").unwrap_err(), [Error::Bad, Error::Empty][[0u8].len()]);"#,
        "assert_eq!([level(\"\")].len(), 1);\n    assert_eq!(level(\"\"), Err(Error::Empty));",
    ] {
        for (family, class) in readings(assertion)? {
            assert_eq!(class, "exposed", "`{assertion}` {family}");
        }
    }
    Ok(())
}
