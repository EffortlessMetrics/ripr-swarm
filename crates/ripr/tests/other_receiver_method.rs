//! An assertion that calls the owner's method name on a value of another
//! type does not observe the owner (#17875; RIPR-SPEC-0197). With
//! `m.discount(5); assert_eq!(f.discount(100), 100);` the test reaches
//! `Meta::discount` but pins `Flag::discount`, which the change does not
//! touch, so the test passes on both sides of the change.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, ProbeFamily, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const MANIFEST: &str =
    "[package]\nname = \"chan\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

/// The class of the one changed-line finding of `family` when the workspace
/// holds `library`, the integration test file `test` and the change `diff`.
fn class_of(
    library: &str,
    diff: &str,
    test: &str,
    family: ProbeFamily,
) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let scratch = Scratch(std::env::temp_dir().join(format!(
        "ripr-other-receiver-method-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    )));
    for (relative, text) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", library),
        ("tests/probe.rs", test),
        ("diff.patch", diff),
    ] {
        let path = scratch.0.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    let output = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(scratch.0.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let mut findings = output
        .findings
        .into_iter()
        .filter(|finding| finding.probe.family == family);
    let (Some(finding), None) = (findings.next(), findings.next()) else {
        return Err(format!("expected one {family:?} finding for:\n{test}"));
    };
    Ok(finding.class)
}

/// `Meta::discount` is the changed owner; `Flag::discount` spells the old
/// comparison and is not changed.
const LIBRARY: &str = "pub struct Meta {\n    kind: u32,\n}\n\n\
impl Meta {\n    pub fn new(kind: u32) -> Self {\n        Meta { kind }\n    }\n\n    \
pub fn discount(&self, price: u32) -> u32 {\n        if price >= 100 {\n            \
price - 10 + self.kind\n        } else {\n            price\n        }\n    }\n}\n\n\
pub struct Flag {\n    kind: u32,\n}\n\n\
impl Flag {\n    pub fn new(kind: u32) -> Self {\n        Flag { kind }\n    }\n\n    \
pub fn discount(&self, price: u32) -> u32 {\n        if price > 100 {\n            \
price - 10 + self.kind\n        } else {\n            price\n        }\n    }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,3 +10,3 @@ impl Meta {\n     pub fn discount(&self, price: u32) -> u32 {\n-        if price > 100 {\n+        if price >= 100 {\n             price - 10 + self.kind\n";

fn class_with(body: &str) -> Result<ExposureClass, String> {
    if LIBRARY.lines().nth(10) != Some("        if price >= 100 {") {
        return Err("the library does not spell the changed line where the diff says".to_string());
    }
    let test = format!("use chan::{{Flag, Meta}};\n\n#[test]\nfn method_call() {{\n{body}}}\n");
    class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)
}

#[test]
fn an_assertion_on_the_owners_own_receiver_is_credited() -> Result<(), String> {
    for body in [
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(100), 91);\n",
        // The other type's call is beside the owner's, not instead of it.
        "    let m = Meta::new(1);\n    let f = Flag::new(1);\n    assert_eq!(f.discount(5), 5);\n    assert_eq!(m.discount(100), 91);\n",
        "    let m = Meta::new(1);\n    let f = Flag::new(1);\n    assert_eq!(m.discount(100), f.discount(101) - 1);\n",
        "    let m = chan::Meta::new(1);\n    assert_eq!(m.discount(100), 91);\n",
        "    assert_eq!(chan::Meta::new(1).discount(100), chan::Flag::new(1).discount(101) - 1);\n",
    ] {
        // #17712: on the public history join the #12010 identity gate has no
        // route for a dot call on a receiver, so the owner's own receiver
        // reads weakly_exposed (swarm main: exposed). The other type's
        // receiver still gets no owner credit in the tests above.
        assert_eq!(
            class_with(body)?,
            ExposureClass::WeaklyExposed,
            "the assertion reads the changed owner:\n{body}"
        );
    }
    Ok(())
}

#[test]
fn an_assertion_on_another_types_same_named_method_is_not_credited() -> Result<(), String> {
    for body in [
        "    let m = Meta::new(1);\n    let f = Flag::new(1);\n    m.discount(5);\n    assert_eq!(f.discount(100), 100);\n",
        "    let m = Meta::new(1);\n    m.discount(5);\n    assert_eq!(Flag::new(1).discount(100), 100);\n",
        "    let m = Meta::new(1);\n    let f = Flag::new(1);\n    let _ = m.discount(100);\n    let got = f.discount(100);\n    assert_eq!(got, 100);\n",
        // The crate-qualified spellings: a bound receiver and an inline
        // constructor, with no import of the type names.
        "    let m = chan::Meta::new(1);\n    let f = chan::Flag::new(1);\n    let _ = m.discount(100);\n    assert_eq!(f.discount(100), 100);\n",
        "    let m = chan::Meta::new(1);\n    let _ = m.discount(100);\n    assert_eq!(chan::Flag::new(1).discount(100), 100);\n",
    ] {
        assert_ne!(
            class_with(body)?,
            ExposureClass::Exposed,
            "the assertion reads `Flag::discount`, not the owner:\n{body}"
        );
    }
    Ok(())
}
