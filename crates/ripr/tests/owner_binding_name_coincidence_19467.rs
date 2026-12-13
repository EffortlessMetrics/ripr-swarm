//! #19467: a changed `return_value` expression read `exposed` when the
//! related test spelled a word the owner uses for its parameter:
//! `let ages = vec![40; 3]; assert_eq!(count_adults(&ages), 3);` for
//! `fn count_adults(ages: &[u32])`. The test's `ages` is its own local. The
//! same test with the local renamed read `weakly_exposed`, and neither
//! fails `cargo test` on the mutant `a > 18`.
//!
//! A name the owner binds (a parameter or a `let` local) now confirms
//! observation only where the test's word is a local holding an owner
//! result. An owner-bound assertion is credited by the owner-return pin,
//! which reads the call and the owner's return paths.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const COUNT_BEFORE: &str = "    ages.iter().filter(|a| **a >= 18).count()";
const COUNT_AFTER: &str = "    ages.iter().filter(|&&a| a >= 18).count()";
const COUNT_OWNER: &str = "pub fn count_adults(ages: &[u32]) -> usize {\n    ages.iter().filter(|&&a| a >= 18).count()\n}\n";

const TAX_BEFORE: &str = "    subtotal * 9 / 100";
const TAX_AFTER: &str = "    subtotal * 8 / 100";
const TAX_OWNER: &str = "pub fn tax(subtotal: u32) -> u32 {\n    subtotal * 8 / 100\n}\n";

const MAKE_BEFORE: &str = "    User { name: name.to_string(), age: age + 1 }";
const MAKE_AFTER: &str = "    User { name: name.to_string(), age: age + 2 }";
const MAKE_OWNER: &str = "pub fn make(name: &str, age: u32) -> User {\n    User { name: name.to_string(), age: age + 2 }\n}\npub struct User { pub name: String, pub age: u32 }\n";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn create(owner: &str, before: &str, after: &str, body: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-name-coincidence-19467-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src"))
            .map_err(|error| format!("create source directory failed: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"name-coincidence\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        )
        .map_err(|error| format!("write Cargo.toml failed: {error}"))?;
        let lib = format!(
            "{owner}\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn pins() {{\n        {body}\n    }}\n}}\n"
        );
        if lib.lines().nth(1) != Some(after) {
            return Err(format!("premise: line 2 of the owner reads `{after}`"));
        }
        std::fs::write(root.join("src/lib.rs"), lib)
            .map_err(|error| format!("write source failed: {error}"))?;
        let patch = format!(
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-{before}\n+{after}\n"
        );
        std::fs::write(root.join("diff.patch"), patch)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(Self { root })
    }

    /// The class of the one `return_value` finding on the changed line.
    fn return_class(&self) -> Result<ExposureClass, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut found = output.findings.into_iter().filter(|finding| {
            finding.probe.family == ProbeFamily::ReturnValue && finding.probe.location.line == 2
        });
        match (found.next(), found.next()) {
            (Some(finding), None) => Ok(finding.class),
            other => Err(format!(
                "premise: exactly one return_value finding on line 2, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn count_class(body: &str) -> Result<ExposureClass, String> {
    TempRepo::create(COUNT_OWNER, COUNT_BEFORE, COUNT_AFTER, body)?.return_class()
}

fn tax_class(body: &str) -> Result<ExposureClass, String> {
    TempRepo::create(TAX_OWNER, TAX_BEFORE, TAX_AFTER, body)?.return_class()
}

fn make_class(body: &str) -> Result<ExposureClass, String> {
    TempRepo::create(MAKE_OWNER, MAKE_BEFORE, MAKE_AFTER, body)?.return_class()
}

#[test]
fn the_changed_field_read_off_the_owner_result_keeps_credit() -> Result<(), String> {
    // `age` is a parameter and the key of the changed initializer. Read as a
    // field of the owner's result it names the field; both tests fail on
    // `age + 2`.
    let inline = make_class("assert_eq!(make(\"a\", 3).age, 4);")?;
    let bound = make_class("let user = make(\"a\", 3); assert_eq!(user.age, 4);")?;
    assert_eq!(inline, ExposureClass::Exposed);
    assert_eq!(bound, ExposureClass::Exposed);
    // Controls: the same word as a field of the test's own value, or as a
    // test local, is another entity, and a sibling field read does not see
    // the changed initializer. None fails on `age + 2`.
    let other_value = make_class(
        "struct P { age: u32 } let p = P { age: 4 }; let _ = make(\"a\", 3); assert_eq!(p.age, 4);",
    )?;
    let local = make_class("let age = 4; let _ = make(\"a\", 3); assert_eq!(age, 4);")?;
    let sibling = make_class("assert_eq!(make(\"a\", 3).name, \"a\");")?;
    assert_eq!(other_value, ExposureClass::WeaklyExposed);
    assert_eq!(local, ExposureClass::WeaklyExposed);
    assert_eq!(sibling, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn a_test_local_named_like_the_owner_parameter_reads_as_the_renamed_local() -> Result<(), String> {
    // Every element is 40, so neither test fails on `a > 18`.
    let same_name = count_class("let ages = vec![40; 3]; assert_eq!(count_adults(&ages), 3);")?;
    let renamed = count_class("let group = vec![40; 3]; assert_eq!(count_adults(&group), 3);")?;
    assert_eq!(renamed, ExposureClass::WeaklyExposed);
    assert_eq!(same_name, renamed);
    Ok(())
}

#[test]
fn the_parameter_name_as_a_field_of_a_test_type_confirms_nothing() -> Result<(), String> {
    let field = count_class(
        "struct Group { ages: Vec<u32> } let g = Group { ages: vec![40; 3] }; assert_eq!(count_adults(&g.ages), 3);",
    )?;
    assert_eq!(field, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn the_name_on_the_expected_side_reads_as_the_renamed_expected_value() -> Result<(), String> {
    // Both are credited by the owner-return pin on the literal call.
    let same_name = count_class("let ages = 3; assert_eq!(count_adults(&[40, 40, 40]), ages);")?;
    let renamed = count_class("let want = 3; assert_eq!(count_adults(&[40, 40, 40]), want);")?;
    assert_eq!(same_name, renamed);
    Ok(())
}

#[test]
fn the_owner_return_pin_still_credits_an_exact_pin_whatever_the_local_is_called()
-> Result<(), String> {
    for body in [
        "assert_eq!(tax(300), 24);",
        "let subtotal = 300; assert_eq!(tax(subtotal), 24);",
        "let amount = 300; assert_eq!(tax(amount), 24);",
    ] {
        assert_eq!(tax_class(body)?, ExposureClass::Exposed, "{body}");
    }
    // A smoke check stays below `exposed` under either name.
    for body in [
        "let subtotal = 300; assert!(tax(subtotal) > 0);",
        "let amount = 300; assert!(tax(amount) > 0);",
    ] {
        assert_ne!(tax_class(body)?, ExposureClass::Exposed, "{body}");
    }
    Ok(())
}
