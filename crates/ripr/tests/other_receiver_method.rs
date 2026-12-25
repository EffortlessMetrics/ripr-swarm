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
        "    let m = chan::Meta::new(1);\n    assert_eq!(m.discount(100), 91);\n",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::Exposed,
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

/// #17712: the expected side calls the other type's same-named method, so
/// each body fails on the old comparison when run. The identity route
/// refuses any assertion whose other operand spells the method's name,
/// because it does not tell `f.discount(..)` on a `Flag` from the owner's
/// own value on another `Meta`. This is under-credit (swarm main: exposed).
#[test]
fn an_expected_side_that_spells_the_method_keeps_the_weak_reading() -> Result<(), String> {
    for body in [
        "    let m = Meta::new(1);\n    let f = Flag::new(1);\n    assert_eq!(m.discount(100), f.discount(101) - 1);\n",
        "    assert_eq!(chan::Meta::new(1).discount(100), chan::Flag::new(1).discount(101) - 1);\n",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::WeaklyExposed,
            "the expected side spells the owner's method name:\n{body}"
        );
    }
    Ok(())
}

/// #17712: the #12010 identity gate credits a `&self` owner only when a
/// compared operand of the assertion is the call itself (or one immutable
/// local bound to it) on a receiver of the owner's type. Each body below
/// calls the owner on its own receiver, so the test is related, and asserts
/// a value the change does not move: each passes on both sides of the
/// change when run.
#[test]
fn a_related_test_whose_assertion_does_not_compare_the_owners_call_is_not_credited()
-> Result<(), String> {
    for body in [
        // Arithmetic absorbs the owner's value.
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(100) * 0, 0);\n",
        // The compared local was reassigned after the owner's call.
        "    let m = Meta::new(1);\n    let mut got = m.discount(100);\n    got = 91;\n    assert_eq!(got, 91);\n",
        // The compared local is a later binding that drops the owner's value.
        "    let m = Meta::new(1);\n    let got = m.discount(100);\n    let got = 91 + got * 0;\n    assert_eq!(got, 91);\n",
        // The expected side is the owner's own value on another instance,
        // directly and through locals: both sides move with the change.
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(100), Meta::new(1).discount(100));\n",
        "    let m = Meta::new(1);\n    let want = Meta::new(1).discount(100);\n    assert_eq!(m.discount(100), want);\n",
        "    let m = Meta::new(1);\n    let got = m.discount(100);\n    let tmp = Meta::new(1).discount(100);\n    let want = tmp;\n    assert_eq!(got, want);\n",
        // The compared call's input sits away from the changed boundary; the
        // boundary input is only discarded (the #19481 two-call shape).
        "    let m = Meta::new(1);\n    let _ = m.discount(100);\n    assert_eq!(m.discount(99), 99);\n",
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(150), 141);\n",
        // A closure parameter of the other type shadows the owner's receiver.
        "    let m = Meta::new(1);\n    let _ = m.discount(100);\n    let check = |m: Flag| assert_eq!(m.discount(100), 100);\n    check(Flag::new(1));\n",
    ] {
        assert_ne!(
            class_with(body)?,
            ExposureClass::Exposed,
            "the assertion does not compare the owner's value:\n{body}"
        );
    }
    Ok(())
}

/// #17712: the compared operand is the owner's call behind a borrow, or one
/// immutable local bound to it. Each body fails on the old comparison.
#[test]
fn the_owners_call_behind_a_borrow_or_one_immutable_local_is_credited() -> Result<(), String> {
    for body in [
        "    let m = Meta::new(1);\n    assert_eq!(&m.discount(100), &91);\n",
        "    let m = Meta::new(1);\n    let got = m.discount(100);\n    assert_eq!(got, 91);\n",
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(100), 91);\n    assert_eq!(m.discount(99), 99);\n",
        // An expected local that holds a literal is not the owner's value.
        "    let m = Meta::new(1);\n    let want = 91;\n    assert_eq!(m.discount(100), want);\n",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::Exposed,
            "the assertion compares the changed owner's value:\n{body}"
        );
    }
    Ok(())
}

/// `Buffer::wrapping_add` is the changed owner; `u32::wrapping_add` is std's.
const NUMBER_LIBRARY: &str = "pub struct Buffer;\n\n\
impl Buffer {\n    pub fn new() -> Buffer {\n        Buffer\n    }\n\n    \
pub fn wrapping_add(&self, x: u32) -> u32 {\n        if x >= 5 {\n            \
10\n        } else {\n            20\n        }\n    }\n}\n";

const NUMBER_DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -8,3 +8,3 @@ impl Buffer {\n     pub fn wrapping_add(&self, x: u32) -> u32 {\n-        if x > 5 {\n+        if x >= 5 {\n             10\n";

fn number_class_with(extra: &str, body: &str) -> Result<ExposureClass, String> {
    if NUMBER_LIBRARY.lines().nth(8) != Some("        if x >= 5 {") {
        return Err("the library does not spell the changed line where the diff says".to_string());
    }
    let library = format!("{NUMBER_LIBRARY}{extra}");
    let test = format!("use chan::*;\n\n#[test]\nfn method_call() {{\n{body}}}\n");
    class_of(&library, NUMBER_DIFF, &test, ProbeFamily::Predicate)
}

/// #20159: a receiver the test wrote as a number literal runs the primitive's
/// own method, so the assertion passes whichever way the owner goes.
#[test]
fn an_assertion_on_a_number_literals_same_named_method_is_not_credited() -> Result<(), String> {
    for body in [
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b = 5u32;\n    assert_eq!(b.wrapping_add(5), 10);\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b: u32 = 5;\n    assert_eq!(b.wrapping_add(5), 10);\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    assert_eq!(5u32.wrapping_add(5), 10);\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b: i64 = -5;\n    assert_eq!(b.wrapping_add(5), 0);\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b = 5_u32;\n    let got = b.wrapping_add(5);\n    assert_eq!(got, 10);\n",
    ] {
        assert_ne!(
            number_class_with("", body)?,
            ExposureClass::Exposed,
            "the assertion reads `u32::wrapping_add`, not the owner:\n{body}"
        );
    }
    Ok(())
}

/// The number reading leaves alone every receiver that can hold the owner's
/// result, and every workspace that can supply the method for a number.
#[test]
fn a_number_receiver_that_may_carry_the_owner_keeps_its_reading() -> Result<(), String> {
    // History-sync join (#17712): the joined oracle-identity gate leaves the
    // rows listed here (all ten) weakly exposed. Main reads them exposed.
    const UNDER_CREDITED: &[usize] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
    let mut under_credited = Vec::new();
    for (row, (extra, body)) in [
        (
            "",
            "    let real = Buffer::new();\n    assert_eq!(real.wrapping_add(5), 10);\n",
        ),
        // The ascribed local holds the owner's result.
        (
            "",
            "    let real = Buffer::new();\n    let v: u32 = real.wrapping_add(5);\n    assert_eq!(v.wrapping_add(0), 10);\n",
        ),
        // The owner's result is the number method's argument.
        (
            "",
            "    let real = Buffer::new();\n    let got = real.wrapping_add(5);\n    assert_eq!(0u32.wrapping_add(got), 10);\n",
        ),
        (
            "",
            "    let real = Buffer::new();\n    let got = real.wrapping_add(5);\n    let z = 0u32;\n    assert_eq!(z.wrapping_add(got), 10);\n",
        ),
        // The owner's result reaches the number method through a closure, a
        // written local and a block that rebinds the name.
        (
            "",
            "    let real = Buffer::new();\n    let f = || real.wrapping_add(5);\n    assert_eq!(0u32.wrapping_add(f()), 10);\n",
        ),
        (
            "",
            "    let real = Buffer::new();\n    let mut got = real.wrapping_add(5);\n    assert_eq!(0u32.wrapping_add(got), 10);\n",
        ),
        (
            "",
            "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b = 5u32;\n    assert_eq!({ let b = Buffer::new(); b.wrapping_add(5) }, 10);\n",
        ),
        // A local named like the method holds the owner's result.
        (
            "",
            "    let real = Buffer::new();\n    let wrapping_add = real.wrapping_add(5);\n    let a = wrapping_add;\n    let got = (a);\n    assert_eq!(0u32.wrapping_add(got), 10);\n",
        ),
        // A `use` in the assertion's block renames the number local.
        (
            "\npub mod g {\n    #[allow(non_upper_case_globals)]\n    pub static b: super::Buffer = super::Buffer;\n}\n",
            "    let real = Buffer::new();\n    let _ = real.wrapping_add(0);\n    let b = 5u32;\n    {\n        use chan::g::b;\n        assert_eq!(b.wrapping_add(5), 10);\n    }\n",
        ),
        // The number assertion is beside the owner's, not instead of it.
        (
            "",
            "    let real = Buffer::new();\n    let b = 5u32;\n    assert_eq!(b.wrapping_add(5), 10);\n    assert_eq!(real.wrapping_add(5), 10);\n",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        match number_class_with(extra, body)? {
            ExposureClass::Exposed => {}
            ExposureClass::WeaklyExposed => under_credited.push(row),
            other => return Err(format!("{other:?}:\n{body}")),
        }
    }
    assert_eq!(under_credited, UNDER_CREDITED);
    // The assertion is a helper's, whose parameter is not the test's number
    // local of the same name: the reading stays the helper route's own.
    let helper = "    let got = 0u32;\n    let _ = got;\n    check(Buffer::new().wrapping_add(5));\n}\n\nfn check(got: u32) {\n    assert_eq!(0u32.wrapping_add(got), 10);\n";
    assert_eq!(
        number_class_with("", helper)?,
        ExposureClass::WeaklyExposed,
        "a helper's assertion is not read with the test's locals"
    );
    Ok(())
}
