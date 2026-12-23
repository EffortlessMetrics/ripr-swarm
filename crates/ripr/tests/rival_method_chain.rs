//! A depth-2 helper chain whose middle and owner methods share their names
//! with other types' methods (#18010). The chain climbs by impl type, so each
//! changed `unit` is reached through its own type's `go`, and a test that only
//! enters another type's chain gains no link.

use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const MANIFEST: &str = r###"[package]
name = "rival-chain"
version = "0.0.0"
edition = "2021"

[workspace]
"###;

const LIB: &str = r###"pub struct A {
    s: u64,
}

impl A {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 1000
    }
}

pub struct B {
    s: u64,
}

impl B {
    pub fn go(&self) -> u64 {
        let r=self.unit();
        r
    }

    fn unit(&self) -> u64 {
        self.s * 2000
    }
}

pub struct C {
    s: u64,
}

impl C {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3000
    }
}

pub fn top_a(n: u64) -> u64 {
    A { s: n }.go()
}

pub fn top_b(n: u64) -> u64 {
    B { s: n }.go()
}

pub fn top_c(n: u64) -> u64 {
    C {
        s: n,
    }
    .go()
}
"###;

const TESTS_ALL: &str = r###"use rival_chain::*;

#[test]
fn a_exact() {
    assert_eq!(top_a(2), 2000);
}

#[test]
fn b_exact() {
    assert_eq!(top_b(2), 4000);
}

#[test]
fn c_exact() {
    assert_eq!(top_c(2), 6000);
}
"###;

const TESTS_ONLY_C: &str = r###"use rival_chain::*;

#[test]
fn c_exact() {
    assert_eq!(top_c(2), 6000);
}
"###;

const DIFF_A: &str = r###"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@
     }

     fn unit(&self) -> u64 {
-        self.s * 1000
+        self.s * 1001
     }
 }

"###;

const DIFF_B: &str = r###"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -23,7 +23,7 @@
     }

     fn unit(&self) -> u64 {
-        self.s * 2000
+        self.s * 2001
     }
 }

"###;

const DIFF_C: &str = r###"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -37,7 +37,7 @@
     }

     fn unit(&self) -> u64 {
-        self.s * 3000
+        self.s * 3001
     }
 }

"###;

const LIB_WITH_UNTYPED_CALLER: &str = r###"pub struct A {
    s: u64,
}

impl A {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 1000
    }
}

pub struct B {
    s: u64,
}

impl B {
    pub fn go(&self) -> u64 {
        let r=self.unit();
        r
    }

    fn unit(&self) -> u64 {
        self.s * 2000
    }
}

pub struct C {
    s: u64,
}

impl C {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3000
    }
}

pub fn top_a(n: u64) -> u64 {
    A { s: n }.go()
}

pub fn top_b(n: u64) -> u64 {
    B { s: n }.go()
}

pub fn top_c(n: u64) -> u64 {
    C {
        s: n,
    }
    .go()
}

pub fn other(a: &A) -> u64 {
    a.unit()
}
"###;

const DIFF_A_WITH_UNTYPED_CALLER: &str = r###"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,7 +8,7 @@
     }

     fn unit(&self) -> u64 {
-        self.s * 1000
+        self.s * 1001
     }
 }

"###;

/// `P::into_q(P { .. })` has the receiver text `P::into_q(..)` but its value
/// is a `Q`, so `.unit()` here is `Q::unit`, never `P::unit` (#18010 review).
const LIB_UPPERCASE_FN_OTHER_TYPE: &str = r###"pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn raw(&self) -> u64 {
        self.s
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 1
    }
}

impl Q {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

#[allow(non_snake_case)]
pub fn P(s: u64) -> Q {
    Q { s }
}

pub fn top(n: u64) -> u64 {
    P(n).unit()
}
"###;

const LIB_PATH_CALL_OTHER_TYPE: &str = r###"pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn into_q(self) -> Q {
        Q { s: self.s }
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 1
    }
}

impl Q {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top(n: u64) -> u64 {
    P::into_q(P { s: n }).unit()
}
"###;

/// The same shape where the path call returns `Self`: the receiver is a `P`.
const LIB_PATH_CALL_SAME_TYPE: &str = r###"pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn make(s: u64) -> Self {
        P { s }
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 1
    }
}

impl Q {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top(n: u64) -> u64 {
    P::make(n).unit()
}
"###;

/// `top`'s `P` is its generic parameter, not `struct P`: `P::make(n).unit()`
/// calls `Q::unit` when the test passes a `Q`, so `P::unit`'s change has no path from
/// `top` (#18010 review).
const LIB_GENERIC_PARAM_NAMED_LIKE_TYPE: &str = r###"pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn make(s: u64) -> Self {
        P { s }
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 1
    }
}

pub trait Maker {
    fn make(s: u64) -> Self;
    fn unit(&self) -> u64;
}

impl Maker for Q {
    fn make(s: u64) -> Self {
        Q { s }
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top<P: Maker>(_like: P, n: u64) -> u64 {
    P::make(n).unit()
}
"###;

const TESTS_TOP_Q: &str = r###"use rival_chain::*;

#[test]
fn top_exact() {
    assert_eq!(top(Q::make(0), 2), 6);
}
"###;

const TESTS_TOP: &str = r###"use rival_chain::*;

#[test]
fn top_exact() {
    assert_eq!(top(2), 5);
}
"###;

const DIFF_P: &str = r###"diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -12,7 +12,7 @@
     }

     fn unit(&self) -> u64 {
-        self.s * 2 + 1
+        self.s * 2 + 2
     }
 }

"###;

/// The diffs above write an empty context line as an empty line so the
/// source carries no trailing whitespace; unified diff syntax spells it as
/// one space.
fn unified_blank_context(diff: &str) -> String {
    diff.lines()
        .map(|line| if line.is_empty() { " " } else { line })
        .map(|line| format!("{line}\n"))
        .collect()
}

struct Fixture(PathBuf);

impl Fixture {
    /// The checkout holds the edited source and `diff` is the edit's patch.
    fn create(tests: &str, diff: &str, edit: (&str, &str)) -> Result<Self, String> {
        Self::with_lib(LIB, tests, diff, edit)
    }

    fn with_lib(
        lib: &str,
        tests: &str,
        diff: &str,
        (from, to): (&str, &str),
    ) -> Result<Self, String> {
        let lib = &lib.replace(from, to);
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let fixture = Self(std::env::temp_dir().join(format!(
            "ripr-rival-method-chain-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        )));
        for (relative, text) in [
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", lib),
            ("tests/chain.rs", tests),
            ("diff.patch", &unified_blank_context(diff)),
        ] {
            let path = fixture.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(path, text).map_err(|error| error.to_string())?;
        }
        Ok(fixture)
    }

    fn owner_finding(&self) -> Result<Finding, String> {
        let output = check_workspace(CheckInput {
            root: self.0.clone(),
            diff_file: Some(self.0.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        let mut findings = output.findings.into_iter();
        let finding = findings.next().ok_or("no finding for the changed line")?;
        assert!(findings.next().is_none(), "one changed line, one finding");
        assert!(
            finding
                .probe
                .owner
                .as_ref()
                .is_some_and(|owner| owner.0.contains("unit")),
            "the owner is a `unit` method: {:?}",
            finding.probe.owner
        );
        Ok(finding)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn reaches(finding: &Finding, test: &str) -> bool {
    finding
        .related_tests
        .iter()
        .any(|related| related.name == test)
}

#[test]
fn each_shared_name_chain_reaches_its_own_exact_test() -> Result<(), String> {
    for (label, diff, edit, test) in [
        (
            "A one-line receiver",
            DIFF_A,
            ("* 1000", "* 1001"),
            "a_exact",
        ),
        (
            "B `let r=self.unit()`",
            DIFF_B,
            ("* 2000", "* 2001"),
            "b_exact",
        ),
        (
            "C rustfmt-split receiver",
            DIFF_C,
            ("* 3000", "* 3001"),
            "c_exact",
        ),
    ] {
        let finding = Fixture::create(TESTS_ALL, diff, edit)?.owner_finding()?;
        assert_ne!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(reaches(&finding, test), "{label}: {finding:?}");
        for other in ["a_exact", "b_exact", "c_exact"] {
            if other != test {
                assert!(
                    !reaches(&finding, other),
                    "{label}: `{other}` enters another type's `go`: {finding:?}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_test_entering_only_another_types_chain_gains_no_link() -> Result<(), String> {
    for (label, diff, edit) in [
        ("A", DIFF_A, ("* 1000", "* 1001")),
        ("B", DIFF_B, ("* 2000", "* 2001")),
    ] {
        let finding = Fixture::create(TESTS_ONLY_C, diff, edit)?.owner_finding()?;
        assert_eq!(finding.class, ExposureClass::NoStaticPath, "{label}");
        assert!(finding.related_tests.is_empty(), "{label}: {finding:?}");
    }
    Ok(())
}

#[test]
fn an_untypable_production_caller_keeps_the_stop_and_names_the_failing_edge() -> Result<(), String>
{
    let finding = Fixture::with_lib(
        LIB_WITH_UNTYPED_CALLER,
        TESTS_ALL,
        DIFF_A_WITH_UNTYPED_CALLER,
        ("* 1000", "* 1001"),
    )?
    .owner_finding()?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
    assert!(
        finding.evidence.iter().any(|line| line.contains(
            "-> owner `unit` through a transitive Rust helper path; helper chain from the owner stops at `unit`: callee `unit` is not a unique function in the workspace"
        )),
        "{:?}",
        finding.evidence
    );
    Ok(())
}

#[test]
fn a_path_call_returning_another_type_does_not_bind_to_the_path_type() -> Result<(), String> {
    let finding = Fixture::with_lib(
        LIB_PATH_CALL_OTHER_TYPE,
        TESTS_TOP,
        DIFF_P,
        ("* 2 + 1", "* 2 + 2"),
    )?
    .owner_finding()?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert_eq!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(finding.related_tests.is_empty(), "{finding:?}");
    Ok(())
}

#[test]
fn a_path_call_returning_self_still_binds_to_the_path_type() -> Result<(), String> {
    let finding = Fixture::with_lib(
        LIB_PATH_CALL_SAME_TYPE,
        TESTS_TOP,
        DIFF_P,
        ("* 2 + 1", "* 2 + 2"),
    )?
    .owner_finding()?;
    assert_ne!(finding.class, ExposureClass::NoStaticPath, "{finding:?}");
    assert!(reaches(&finding, "top_exact"), "{finding:?}");
    Ok(())
}

#[test]
fn an_uppercase_fn_named_like_the_type_does_not_type_its_call_as_a_constructor()
-> Result<(), String> {
    let finding = Fixture::with_lib(
        LIB_UPPERCASE_FN_OTHER_TYPE,
        TESTS_TOP,
        DIFF_P,
        ("* 2 + 1", "* 2 + 2"),
    )?
    .owner_finding()?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!reaches(&finding, "top_exact"), "{finding:?}");
    Ok(())
}

#[test]
fn a_generic_parameter_named_like_the_type_does_not_type_its_path_call() -> Result<(), String> {
    let finding = Fixture::with_lib(
        LIB_GENERIC_PARAM_NAMED_LIKE_TYPE,
        TESTS_TOP_Q,
        DIFF_P,
        ("* 2 + 1", "* 2 + 2"),
    )?
    .owner_finding()?;
    assert_ne!(finding.class, ExposureClass::Exposed, "{finding:?}");
    assert!(!reaches(&finding, "top_exact"), "{finding:?}");
    Ok(())
}

/// A lib whose `top` is `top`, with `P` and `Q` above it (`DIFF_P` fits).
fn lib_with_top(top: &str) -> String {
    format!(
        "pub struct P {{\n    s: u64,\n}}\n\nimpl P {{\n    pub fn make(s: u64) -> Self {{\n        P {{ s }}\n    }}\n\n    // The changed owner.\n    //\n    fn unit(&self) -> u64 {{\n        self.s * 2 + 1\n    }}\n}}\n\npub struct Q {{\n    s: u64,\n}}\n\nimpl Q {{\n    pub fn make(s: u64) -> Self {{\n        Q {{ s }}\n    }}\n\n    fn unit(&self) -> u64 {{\n        self.s * 3\n    }}\n}}\n\n{top}\n"
    )
}

const DIFF_P_BARE: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,6 +10,6 @@\n     // The changed owner.\n     //\n     fn unit(&self) -> u64 {\n-        self.s * 2 + 1\n+        self.s * 2 + 2\n     }\n }\n";

/// The caller's `P` means `Q` (#18010 review): each `top(2)` runs only
/// `Q::unit`, so an exact pin on it says nothing about `P::unit`.
#[test]
fn a_type_name_the_caller_may_rebind_does_not_type_its_receiver() -> Result<(), String> {
    for top in [
        "pub fn top(n: u64) -> u64 {\n    type P = Q;\n    P { s: n }.unit()\n}",
        "pub fn top(n: u64) -> u64 {\n    type P = Q;\n    P::make(n).unit()\n}",
        "mod h {\n    pub type P = super::Q;\n}\n\npub fn top(n: u64) -> u64 {\n    use h::*;\n    P::make(n).unit()\n}",
        "mod h {\n    pub use super::Q as P;\n}\n\npub fn top(n: u64) -> u64 {\n    use h::*;\n    P::make(n).unit()\n}",
        "pub use api::top;\n\nmod api {\n    type P = super::Q;\n\n    pub fn top(n: u64) -> u64 {\n        P::make(n).unit()\n    }\n}",
        "pub struct ΩP {\n    s: u64,\n}\n\nimpl ΩP {\n    pub fn unit(&self) -> u64 {\n        6\n    }\n}\n\npub fn top(n: u64) -> u64 {\n    ΩP { s: n }.unit()\n}",
        "pub trait Mk {\n    fn make(n: u64) -> Self;\n    fn unit(&self) -> u64;\n}\n\nimpl Mk for u64 {\n    fn make(n: u64) -> Self {\n        n\n    }\n    fn unit(&self) -> u64 {\n        6\n    }\n}\n\nfn built<r#P: Mk>(_like: P, n: u64) -> u64 {\n    P::make(n).unit()\n}\n\npub fn top(n: u64) -> u64 {\n    built(n, n)\n}",
        "pub fn top(n: u64) -> u64 {\n    type r#P = Q;\n    P::make(n).unit()\n}",
        "pub enum E {\n    P { s: u64 },\n}\n\nimpl E {\n    pub fn unit(&self) -> u64 {\n        6\n    }\n}\n\npub use api::top;\n\nmod api {\n    use super::E::*;\n\n    pub fn top(n: u64) -> u64 {\n        P { s: n }.unit()\n    }\n}",
        "pub fn top(n: u64) -> u64 {\n    let P = Q::make;\n    P(n).unit()\n}",
        "const P: fn(u64) -> Q = Q::make;\n\npub fn top(n: u64) -> u64 {\n    P(n).unit()\n}",
        "fn with(P: fn(u64) -> Q, n: u64) -> u64 {\n    P(n).unit()\n}\n\npub fn top(n: u64) -> u64 {\n    with(Q::make, n)\n}",
    ] {
        let finding = Fixture::with_lib(
            &lib_with_top(top),
            &TESTS_TOP.replace("5", "6"),
            DIFF_P_BARE,
            ("* 2 + 1", "* 2 + 2"),
        )?
        .owner_finding()?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{top}: {finding:?}");
        assert!(!reaches(&finding, "top_exact"), "{top}: {finding:?}");
    }
    Ok(())
}

/// The positive control: the same lib without the rebinding keeps the link.
#[test]
fn an_unambiguous_type_name_still_types_its_receiver() -> Result<(), String> {
    for top in [
        "pub fn top(n: u64) -> u64 {\n    P { s: n }.unit()\n}",
        "pub fn top(n: u64) -> u64 {\n    P::make(n).unit()\n}",
        "pub enum E {\n    P(P),\n}\n\npub fn top(n: u64) -> u64 {\n    P { s: n }.unit()\n}",
        "pub use api::top;\n\nmod api {\n    use super::*;\n\n    pub fn top(n: u64) -> u64 {\n        P::make(n).unit()\n    }\n}",
    ] {
        let finding = Fixture::with_lib(
            &lib_with_top(top),
            &TESTS_TOP.replace("5", "6"),
            DIFF_P_BARE,
            ("* 2 + 1", "* 2 + 2"),
        )?
        .owner_finding()?;
        assert!(reaches(&finding, "top_exact"), "{top}: {finding:?}");
    }
    Ok(())
}
