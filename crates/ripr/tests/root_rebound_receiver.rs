//! A receiver typed by a factory call or an annotation is the owner only when
//! the test file's own root does not rebind that spelling (#17874;
//! RIPR-SPEC-0197). `use chan::alt::make_rx as sender;` makes `sender()`
//! another function, `use std::iter::*;` may supply a name nothing of the
//! workspace is imported under, and `type Sender<T> = Receiver<T>;` makes a
//! `Sender` annotation spell another type. Each test below passes on both
//! sides of the change, so none of them may read `exposed`.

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
        "ripr-root-rebound-receiver-{}-{}",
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

/// `Sender::send` is the changed owner. `Receiver::send` spells a similar
/// comparison and is not changed.
const LIBRARY: &str = "pub struct Sender<T> {\n    cap: u32,\n    items: Vec<T>,\n}\n\
pub struct Receiver<T> {\n    cap: u32,\n    items: Vec<T>,\n}\n\
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {\n    \
(Sender { cap: 1, items: Vec::new() }, Receiver { cap: 1, items: Vec::new() })\n}\n\
impl<T> Sender<T> {\n    pub fn send(&self, price: u32) -> Result<(), u32> {\n        \
if price >= 100 {\n            Err(price + self.cap + self.items.len() as u32)\n        \
} else {\n            Ok(())\n        }\n    }\n}\n\
impl<T> Receiver<T> {\n    pub fn send(&self, price: u32) -> Result<(), u32> {\n        \
if price > 200 {\n            Err(price + self.cap + self.items.len() as u32)\n        \
} else {\n            Ok(())\n        }\n    }\n}\n\
pub fn sender<T>() -> Sender<T> {\n    channel().0\n}\n\
pub mod alt {\n    pub fn make_rx<T>() -> super::Receiver<T> {\n        super::channel().1\n    }\n    \
pub fn make<T>() -> (super::Receiver<T>, super::Sender<T>) {\n        \
let (s, r) = super::channel();\n        (r, s)\n    }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -13,3 +13,3 @@ impl<T> Sender<T> {\n     pub fn send(&self, price: u32) -> Result<(), u32> {\n-        if price > 100 {\n+        if price >= 100 {\n             Err(price + self.cap + self.items.len() as u32)\n";

fn class_with(test: &str) -> Result<ExposureClass, String> {
    if LIBRARY.lines().nth(13) != Some("        if price >= 100 {") {
        return Err("the library does not spell the changed line where the diff says".to_string());
    }
    class_of(LIBRARY, DIFF, test, ProbeFamily::Predicate)
}

/// `s.send(100)` is a `&self` method call, which this composed tree's identity
/// gate keeps at `weakly_exposed` once the receiver is typed (under-credit
/// tracked in #17712; the typed rows in this file are `exposed` without it).
#[test]
fn a_factory_or_annotation_the_root_imports_plainly_types_the_receiver() -> Result<(), String> {
    for test in [
        "use chan::sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
        "use chan::*;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
        "use chan::*;\n\n#[test]\nfn sends() {\n    let (s, _r) = channel::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
        // A foreign glob beside a workspace import leaves the name with the
        // workspace: two globs that both supplied it would not compile.
        "use chan::*;\nuse std::collections::*;\n\n#[test]\nfn sends() {\n    let (s, _r) = channel::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
        "use chan::{channel, Receiver, Sender};\n\n#[test]\nfn sends() {\n    let (s, _r): (Sender<u32>, Receiver<u32>) = channel();\n    assert_eq!(s.send(100), Err(101));\n}\n",
    ] {
        assert_eq!(
            class_with(test)?,
            ExposureClass::WeaklyExposed,
            "the receiver is the changed owner's type:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn a_factory_the_root_renames_or_a_foreign_glob_may_supply_types_nothing() -> Result<(), String> {
    for test in [
        // `sender` is `alt::make_rx`, which returns a `Receiver`.
        "use chan::alt::make_rx as sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        // `channel` is `alt::make`, whose first element is the `Receiver`.
        "use chan::alt::make as channel;\n\n#[test]\nfn sends() {\n    let (s, _r) = channel::<u32>();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        // `channel` is `std::sync::mpsc::channel`, whose `Sender::send`
        // always accepts; nothing of the workspace is imported.
        "use std::sync::mpsc::*;\n\n#[test]\nfn sends() {\n    let (s, _r) = channel::<u32>();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
    ] {
        assert_ne!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the call is not the workspace factory:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn an_annotation_the_test_file_aliases_or_renames_types_nothing() -> Result<(), String> {
    for test in [
        "use chan::*;\n\n#[test]\nfn sends() {\n    type Sender<T> = Receiver<T>;\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        "use chan::*;\n\n#[test]\nfn sends() {\n    type Sender<T> = Receiver<T>;\n    let (_a, s): (chan::Sender<u32>, Sender<u32>) = channel();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        "use chan::*;\ntype Sender<T> = Receiver<T>;\n\n#[test]\nfn sends() {\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        "use chan::channel;\nuse chan::Receiver as Sender;\n\n#[test]\nfn sends() {\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n",
    ] {
        assert_ne!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the annotation spells another type:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn a_tuple_struct_the_root_declares_beside_a_foreign_glob_types_the_receiver() -> Result<(), String>
{
    // The root's own declaration wins over any glob, so `Meter(1)` is the
    // changed owner's type although `use std::ops::*;` sits beside it.
    let library = "use std::ops::*;\n\npub struct Meter(pub u32);\n\nimpl Meter {\n    \
pub fn over(&self, price: u32) -> bool {\n        price >= 100 && self.0 == 0\n    }\n}\n\n\
pub fn span() -> Range<u32> {\n    0..1\n}\n\n\
#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[test]\n    fn boundary() {\n        \
assert!(Meter(0).over(100));\n        assert!(!Meter(0).over(99));\n    }\n}\n";
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -5,3 +5,3 @@ impl Meter {\n     pub fn over(&self, price: u32) -> bool {\n-        price > 100 && self.0 == 0\n+        price >= 100 && self.0 == 0\n     }\n";
    if library.lines().nth(6) != Some("        price >= 100 && self.0 == 0") {
        return Err("the library does not spell the changed line where the diff says".to_string());
    }
    // Without the root's own declaration winning, the receiver relation is
    // withheld and the finding reads `reachable_unrevealed`. The compound
    // predicate keeps the class at `weakly_exposed`.
    assert_eq!(
        class_of(
            library,
            diff,
            "// no integration test\n",
            ProbeFamily::Predicate
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_crate_alias_or_a_rename_the_test_build_drops_still_types_the_receiver() -> Result<(), String> {
    // #19509: each spelling names `chan::sender` in a test build, so the
    // receiver is the changed owner's type.
    for test in [
        // `sut` is the workspace crate under another name.
        "use chan as sut;\nuse sut::sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
        // The rename is gone from every test build.
        "#[cfg(test)]\nuse chan::sender;\n#[cfg(not(test))]\nuse chan::alt::make_rx as sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Err(101));\n}\n",
    ] {
        assert_eq!(
            class_with(test)?,
            ExposureClass::WeaklyExposed,
            "the receiver is the changed owner's type:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn a_rename_through_a_crate_alias_or_under_an_unknown_cfg_still_refuses() -> Result<(), String> {
    for test in [
        // `sut::make_rx` renamed to `sender` returns a `Receiver`.
        "use chan::alt as sut;\nuse sut::make_rx as sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        // A foreign crate under an alias stays foreign.
        "use std::sync::mpsc as sut;\nuse sut::*;\n\n#[test]\nfn sends() {\n    let (s, _r) = channel::<u32>();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        // A feature ripr cannot settle may keep the rename in a test build.
        "#[cfg(not(feature = \"alt\"))]\nuse chan::sender;\n#[cfg(feature = \"alt\")]\nuse chan::alt::make_rx as sender;\n\n#[test]\nfn sends() {\n    let s = sender::<u32>();\n    assert!(s.send(100).is_ok() || s.send(100).is_err());\n}\n",
    ] {
        assert_ne!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the call may not be the workspace factory:\n{test}"
        );
    }
    Ok(())
}

#[test]
fn an_alias_inside_a_sibling_test_leaves_this_annotation_alone() -> Result<(), String> {
    // #19509 shape 3: a `type` alias in another test's body is block-scoped
    // there, so this test's `Sender` annotation still names the workspace
    // type.
    let sibling_alias = "use chan::*;\n\n#[test]\nfn other() {\n    type Sender<T> = Receiver<T>;\n    let (_a, b) = channel::<u32>();\n    let r: Sender<u32> = b;\n    assert_eq!(r.send(100), Ok(()));\n}\n\n#[test]\nfn sends() {\n    let (s, _r): (Sender<u32>, Receiver<u32>) = channel();\n    assert_eq!(s.send(100), Err(101));\n}\n";
    assert_eq!(
        class_with(sibling_alias)?,
        ExposureClass::WeaklyExposed,
        "the sibling's alias cannot reach this annotation"
    );
    // Controls: the same alias in this test's own body, at the root, or in
    // a helper whose body the test runs (and whose annotation is read with
    // the helper's own lines) still reaches the annotation.
    for test in [
        "use chan::*;\n\nfn helper() {\n    type Sender<T> = Receiver<T>;\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n\n#[test]\nfn sends() {\n    helper();\n}\n",
        "use chan::*;\n\n#[test]\nfn other() {\n    type Sender<T> = Receiver<T>;\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n\n#[test]\nfn sends() {\n    other();\n}\n",
        "use chan::*;\n\n#[test]\nfn other() {\n    let (s, _r) = channel::<u32>();\n    assert!(s.send(1).is_ok());\n}\n\n#[test]\nfn sends() {\n    type Sender<T> = Receiver<T>;\n    let (_a, s): (chan::Sender<u32>, Sender<u32>) = channel();\n    assert_eq!(s.send(100), Ok(()));\n}\n",
        "use chan::*;\ntype Sender<T> = Receiver<T>;\n\n#[test]\nfn other() {\n    let (_a, b) = channel::<u32>();\n    assert!(b.send(1).is_ok());\n}\n\n#[test]\nfn sends() {\n    let (_a, b) = channel::<u32>();\n    let s: Sender<u32> = b;\n    assert_eq!(s.send(100), Ok(()));\n}\n",
    ] {
        assert_ne!(
            class_with(test)?,
            ExposureClass::Exposed,
            "the alias reaches this annotation:\n{test}"
        );
    }
    Ok(())
}
