//! Public-API controls for a method-entry call made inside a same-file
//! assertion helper (#19010, RIPR-SPEC-0159).
//!
//! `fn assert_match(req: &Req, v: u32) { assert!(req.matches(v)) }` carries the
//! receiver call; the test only passes a value in. The helper's call relates
//! the test to the owner below `Req::matches` by entity identity (the
//! receiver typed in the helper body), as reach only: the class is the one
//! the same call written in the test body reads, never `exposed` from this
//! alone. A helper parameter of another type that shares the method name, and
//! helpers that cannot be tied to the entry, stay `no_static_path`.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const LIB: &str = "mod eval;\npub struct Req { pub v: u32 }\nimpl Req {\n    pub fn matches(&self, x: u32) -> bool { eval::matches_req(self, x) }\n}\n";
const CMP: &str = "pub struct Cmp { pub v: u32 }\nimpl Cmp {\n    pub fn matches(&self, x: u32) -> bool { x == self.v }\n}\n";
const EVAL: &str = "use crate::Req;\npub(crate) fn matches_req(r: &Req, x: u32) -> bool { matches_impl(r, x) }\nfn matches_impl(r: &Req, x: u32) -> bool { matches_caret(r, x) }\nfn matches_caret(r: &Req, x: u32) -> bool {\n    if x >= r.v { return true; }\n    false\n}\n";
const HELPER_TEST: &str = "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(req.matches(v), \"no {}\", v); }\n#[test]\nfn test_basic() { let r = Req { v: 1 }; assert_match(&r, 2); }\n";
const DIRECT_TEST: &str =
    "use hb::Req;\n#[test]\nfn test_basic() { let r = Req { v: 1 }; assert!(r.matches(2)); }\n";
const OTHER_TYPE_TEST: &str = "use hb::{Cmp, Req};\nfn assert_match(c: &Cmp, v: u32) { assert!(c.matches(v)); }\n#[test]\nfn test_basic() { let c = Cmp { v: 1 }; assert_match(&c, 2); let _ = Req { v: 1 }; }\n";
const NO_ENTRY_TEST: &str = "use hb::Req;\nfn assert_match(req: &Req, v: u32) { assert!(v > req.v, \"req.matches(v) fails\"); }\n#[test]\nfn test_basic() { let r = Req { v: 1 }; assert_match(&r, 2); }\n";
const GENERIC_TEST: &str = "use hb::Req;\nfn assert_match<T: Sized>(req: &T, v: u32) { assert!(req.matches(v)); }\n#[test]\nfn test_basic() { let r = Req { v: 1 }; assert_match(&r, 2); }\n";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    /// Writes the post-change tree and a diff that turns line 5 of
    /// `src/eval.rs` from `x > r.v` into the file's `x >= r.v`.
    fn create(lib_extra: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-helper-borne-it-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let this = Self { root };
        for (relative, source) in [
            (
                "Cargo.toml",
                "[package]\nname = \"hb\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n"
                    .to_string(),
            ),
            ("src/lib.rs", format!("{LIB}{lib_extra}")),
            ("src/eval.rs", EVAL.to_string()),
            ("tests/t.rs", test.to_string()),
        ] {
            let path = this.root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {relative} parent failed: {error}"))?;
            }
            std::fs::write(&path, source)
                .map_err(|error| format!("write {relative} failed: {error}"))?;
        }
        let mut diff = String::from(
            "diff --git a/src/eval.rs b/src/eval.rs\nindex 1111111..2222222 100644\n--- a/src/eval.rs\n+++ b/src/eval.rs\n@@ -1,7 +1,7 @@\n",
        );
        for (at, line) in EVAL.lines().enumerate() {
            if at + 1 == 5 {
                diff.push_str(
                    "-    if x > r.v { return true; }\n+    if x >= r.v { return true; }\n",
                );
            } else {
                diff.push_str(&format!(" {line}\n"));
            }
        }
        std::fs::write(this.root.join("diff.patch"), diff)
            .map_err(|error| format!("write diff failed: {error}"))?;
        Ok(this)
    }

    fn finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut predicates = output
            .findings
            .into_iter()
            .filter(|finding| finding.probe.family == ProbeFamily::Predicate);
        match (predicates.next(), predicates.next()) {
            (Some(finding), None) => Ok(finding),
            other => Err(format!(
                "premise: exactly one predicate finding, got {other:?}"
            )),
        }
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn related_names(finding: &Finding) -> Vec<&str> {
    finding
        .related_tests
        .iter()
        .map(|test| test.name.as_str())
        .collect()
}

#[test]
fn helper_borne_receiver_call_relates_the_owner_below_the_method_as_reach_only()
-> Result<(), String> {
    let borne = TempRepo::create("", HELPER_TEST)?.finding()?;
    assert_eq!(borne.probe.before.as_deref(), Some("x > r.v"));
    assert_eq!(borne.probe.after.as_deref(), Some("x >= r.v"));
    assert_eq!(borne.class, ExposureClass::InfectionUnknown, "{borne:?}");
    assert_eq!(related_names(&borne), vec!["test_basic"], "{borne:?}");
    // The reference: the same call written in the test body.
    let written = TempRepo::create("", DIRECT_TEST)?.finding()?;
    assert_eq!(written.class, borne.class, "{written:?}");
    assert_eq!(related_names(&written), related_names(&borne));
    Ok(())
}

#[test]
fn shared_method_name_does_not_stop_a_receiver_declared_as_the_entry_type() -> Result<(), String> {
    for (label, test) in [("helper", HELPER_TEST), ("test body", DIRECT_TEST)] {
        let finding = TempRepo::create(CMP, test)?.finding()?;
        assert_eq!(
            finding.class,
            ExposureClass::InfectionUnknown,
            "{label}: {finding:?}"
        );
        assert_eq!(related_names(&finding), vec!["test_basic"], "{label}");
    }
    Ok(())
}

#[test]
fn helper_parameter_of_the_other_type_keeps_the_owner_unrelated() -> Result<(), String> {
    // (a) `&Cmp` calls `Cmp::matches`; the owner is under `Req::matches`.
    let finding = TempRepo::create(CMP, OTHER_TYPE_TEST)?.finding()?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
    Ok(())
}

#[test]
fn helpers_that_do_not_establish_the_entry_keep_the_owner_unrelated() -> Result<(), String> {
    for (label, test) in [
        ("never calls the entry", NO_ENTRY_TEST),
        ("generic parameter", GENERIC_TEST),
    ] {
        let finding = TempRepo::create("", test)?.finding()?;
        assert_eq!(
            finding.class,
            ExposureClass::NoStaticPath,
            "{label}: {finding:?}"
        );
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    Ok(())
}
