//! An assertion that calls the owner's method name on a value of another
//! type does not observe the owner (#17875; RIPR-SPEC-0197). With
//! `m.discount(5); assert_eq!(f.discount(100), 100);` the test reaches
//! `Meta::discount` but pins `Flag::discount`, which the change does not
//! touch, so the test passes on both sides of the change.

use ripr::domain::StageState;
use ripr::{CheckInput, ExposureClass, Finding, Mode, OutputFormat, ProbeFamily, check_workspace};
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
    Ok(finding_of(library, diff, test, family)?.class)
}

/// The one changed-line finding [`class_of`] reads.
fn finding_of(
    library: &str,
    diff: &str,
    test: &str,
    family: ProbeFamily,
) -> Result<Finding, String> {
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
    Ok(finding)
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
    for (extra, body) in [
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
    ] {
        assert_eq!(
            number_class_with(extra, body)?,
            ExposureClass::Exposed,
            "the assertion reads the changed owner:\n{body}"
        );
    }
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

/// #21039: an exact assertion on the owner far from the boundary, beside an
/// assertion on another type's same-named method whose argument is the
/// boundary value. The second call never runs the owner, so its argument is
/// no boundary input: both tests pass before and after the change.
#[test]
fn another_types_same_named_call_cannot_lend_its_argument_as_the_boundary_input()
-> Result<(), String> {
    for body in [
        "    let real = Buffer::new();\n    assert_eq!(real.wrapping_add(9), 10);\n    assert_eq!(5u32.wrapping_add(5), 10);\n",
        "    let real = Buffer::new();\n    assert_eq!(real.wrapping_add(9), 10);\n    let b = 5u32;\n    assert_eq!(b.wrapping_add(5), 10);\n",
    ] {
        assert_eq!(
            number_class_with("", body)?,
            ExposureClass::WeaklyExposed,
            "`u32::wrapping_add(5)` is not a boundary input of the owner:\n{body}"
        );
    }
    for body in [
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(150), 141);\n    let f = Flag::new(0);\n    assert_eq!(f.discount(100), 100);\n",
        "    let m = Meta::new(1);\n    assert_eq!(m.discount(150), 141);\n    assert_eq!(Flag::new(0).discount(100), 100);\n",
    ] {
        assert_eq!(
            class_with(body)?,
            ExposureClass::WeaklyExposed,
            "`Flag::discount(100)` is not a boundary input of the owner:\n{body}"
        );
    }
    // The owner's own call at the boundary still pairs.
    assert_eq!(
        number_class_with(
            "",
            "    let real = Buffer::new();\n    assert_eq!(real.wrapping_add(9), 10);\n    assert_eq!(real.wrapping_add(5), 10);\n    assert_eq!(5u32.wrapping_add(5), 10);\n",
        )?,
        ExposureClass::Exposed,
    );
    assert_eq!(
        class_with(
            "    let m = Meta::new(1);\n    assert_eq!(m.discount(150), 141);\n    assert_eq!(m.discount(100), 91);\n    assert_eq!(Flag::new(0).discount(100), 100);\n",
        )?,
        ExposureClass::Exposed,
    );
    Ok(())
}

/// #21039 review: the other type's result is compared with the owner's at the
/// boundary, so the test does notice the change (`Flag::discount` stays
/// `price > 100`: 100 there, 91 from the changed owner).
#[test]
fn another_types_result_compared_with_the_owners_still_pairs() -> Result<(), String> {
    const FAR: &str = "    let m = Meta::new(1);\n    assert_eq!(m.discount(150), 141);\n";
    for rest in [
        "    let f = Flag::new(0);\n    let got = m.discount(100);\n    assert_eq!(got, f.discount(100));\n",
        "    let f = Flag::new(0);\n    let got = m.discount(100);\n    assert_eq!(f.discount(100), got);\n",
        "    let f = Flag::new(0);\n    let got;\n    got = m.discount(100);\n    assert_eq!(got, f.discount(100));\n",
        "    let f = Flag::new(0);\n    let got = [m.discount(100)];\n    assert_eq!(got[0], f.discount(100));\n",
        "    let f = Flag::new(0);\n    let run = |x| m.discount(x);\n    assert_eq!(run(100), f.discount(100));\n",
        "    let f = Flag::new(0);\n    let got = m.discount(100);\n    assert_eq!(f.discount(got), 91);\n",
    ] {
        assert_eq!(
            class_with(&format!("{FAR}{rest}"))?,
            ExposureClass::Exposed,
            "the owner's result at the boundary is compared:\n{rest}"
        );
    }
    for rest in [
        "    let f = Flag::new(0);\n    let got = 100;\n    assert_eq!(got, f.discount(100));\n",
        "    let f = Flag::new(0);\n    let got = f.discount(100);\n    assert_eq!(got, 100);\n",
        "    let f = Flag::new(0);\n    let far = m.discount(150);\n    assert_eq!(f.discount(100), 100);\n    assert_eq!(far, 141);\n",
    ] {
        assert_eq!(
            class_with(&format!("{FAR}{rest}"))?,
            ExposureClass::WeaklyExposed,
            "nothing reads the owner at the boundary:\n{rest}"
        );
    }
    Ok(())
}

const FLAG: &str = "\npub struct Flag {\n    k: u32,\n}\n\n\
impl Flag {\n    pub fn new(k: u32) -> Self {\n        Flag { k }\n    }\n\n    \
pub fn wrapping_add(&self, x: u32) -> u32 {\n        x + 5 + self.k\n    }\n}\n";

/// Assertions that run `Flag`'s or `u32`'s method, never `Buffer`'s.
const OTHER_RECEIVER_ASSERTIONS: [&str; 3] = [
    "    let f = Flag::new(0);\n    assert_eq!(f.wrapping_add(5), 10);\n",
    "    assert_eq!(5u32.wrapping_add(5), 10);\n",
    "    let f = Flag::new(0);\n    assert_eq!(f.wrapping_add(5), 10);\n    assert_eq!(5u32.wrapping_add(5), 10);\n",
];

/// #20176: the refused assertion leaves the `unwrap` on the owner's result
/// the reading it has without that assertion, not a lower one.
#[test]
fn an_assertion_on_another_receiver_does_not_lower_the_owners_unwrap() -> Result<(), String> {
    for observer in [
        "    let real = Buffer::new();\n    15u32.checked_sub(real.wrapping_add(5)).unwrap();\n",
        "    let real = Buffer::new();\n    let got = real.wrapping_add(5);\n    15u32.checked_sub(got).unwrap();\n",
    ] {
        assert_eq!(
            number_class_with(FLAG, observer)?,
            ExposureClass::WeaklyExposed,
            "the observer alone:\n{observer}"
        );
        for other in OTHER_RECEIVER_ASSERTIONS {
            let body = format!("{observer}{other}");
            assert_eq!(
                number_class_with(FLAG, &body)?,
                ExposureClass::WeaklyExposed,
                "beside another receiver's assertion:\n{body}"
            );
        }
    }
    Ok(())
}

/// #20176: only an observer of the owner's result gets the count without the
/// refused assertion. A dropped result, or a `.unwrap()` that reads something
/// else, gains nothing from it.
#[test]
fn an_assertion_on_another_receiver_raises_nothing_without_an_owner_observer() -> Result<(), String>
{
    for setup in [
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(5);\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(5);\n    \"1\".parse::<u32>().unwrap();\n",
        "    let real = Buffer::new();\n    let _ = real.wrapping_add(5);\n    let f = Flag::new(0);\n    Some(f.wrapping_add(5)).unwrap();\n",
    ] {
        for other in OTHER_RECEIVER_ASSERTIONS {
            let body = format!("{setup}{other}");
            assert_eq!(
                number_class_with(FLAG, &body)?,
                ExposureClass::ReachableUnrevealed,
                "nothing observes the owner's result:\n{body}"
            );
        }
    }
    Ok(())
}

/// #22871: whether the infection stage says that a test gives the changed
/// comparison its boundary input.
#[test]
fn only_a_call_on_the_owners_type_gives_the_boundary_input() -> Result<(), String> {
    let meta = "    let m = Meta::new(1);\n    let f = Flag::new(1);\n";
    for (body, given) in [
        (
            "    assert_eq!(m.discount(5), 5);\n    assert_eq!(f.discount(100), 100);\n",
            false,
        ),
        (
            "    assert_eq!(m.discount(5), 5);\n    let got = f.discount(100);\n    assert_eq!(got, 100);\n",
            false,
        ),
        (
            "    assert_eq!(m.discount(5), 5);\n    assert_eq!(Flag::new(1).discount(100), 100);\n",
            false,
        ),
        (
            "    assert_eq!(m.discount(100), 91);\n    assert_eq!(f.discount(5), 5);\n",
            true,
        ),
        (
            "    let got = m.discount(100);\n    assert_eq!(got, 91);\n    assert_eq!(f.discount(100), 100);\n",
            true,
        ),
        (
            "    assert_eq!(Meta::new(1).discount(100), 91);\n    assert_eq!(f.discount(5), 5);\n",
            true,
        ),
        // The closure gives the owner a value its call does not show.
        (
            "    let run = |x| m.discount(x);\n    assert_eq!(run(100), 91);\n    assert_eq!(f.discount(100), 100);\n",
            true,
        ),
        // One line that calls both keeps its arguments.
        (
            "    assert_eq!((m.discount(100), f.discount(5)), (91, 5));\n",
            true,
        ),
    ] {
        let test =
            format!("use chan::{{Flag, Meta}};\n\n#[test]\nfn method_call() {{\n{meta}{body}}}\n");
        let finding = finding_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)?;
        assert_eq!(
            finding.ripr.infect.state == StageState::Yes,
            given,
            "{}:\n{body}",
            finding.ripr.infect.summary
        );
    }
    for (call, given) in [
        ("5u32.wrapping_add(5)", false),
        ("real.wrapping_add(5)", true),
    ] {
        let test = format!(
            "use chan::Buffer;\n\n#[test]\nfn method_call() {{\n    let real = Buffer::new();\n    assert_eq!(real.wrapping_add(9), 10);\n    assert_eq!({call}, 10);\n}}\n"
        );
        let finding = finding_of(NUMBER_LIBRARY, NUMBER_DIFF, &test, ProbeFamily::Predicate)?;
        assert_eq!(
            finding.ripr.infect.state == StageState::Yes,
            given,
            "{call}: {}",
            finding.ripr.infect.summary
        );
    }
    Ok(())
}
