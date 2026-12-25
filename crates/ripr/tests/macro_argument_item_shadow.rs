//! An item declared inside a macro argument can give the owner's name another
//! meaning for the calls beside it (#20180; RIPR-SPEC-0175). A macro argument
//! is a token tree, so `assert_eq!({ fn owner(..) -> i32 { 777 } owner(100, 100)
//! }, 777)` holds no `fn` node: the shadow facts read the tokens instead.
//!
//! Static evidence only: no case here claims a runtime mutation outcome.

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
    "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";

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
        "ripr-macro-argument-item-shadow-{}-{}",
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

const LIBRARY: &str = "pub fn owner(a: i32, t: i32) -> i32 {\n    if a >= t {\n        a - 10\n    } else {\n        a\n    }\n}\n\npub mod rival {\n    pub fn other(_a: i32, _t: i32) -> i32 {\n        777\n    }\n}\n";

const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn owner(a: i32, t: i32) -> i32 {\n-    if a > t {\n+    if a >= t {\n         a - 10\n";

fn class_with(imports: &str, body: &str) -> Result<ExposureClass, String> {
    let test = format!("{imports}\n#[test]\nfn t() {{\n{body}}}\n");
    class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)
}

/// The call runs the block's own item, so the test passes on both versions.
#[test]
fn an_item_named_like_the_owner_inside_a_macro_argument_is_not_the_owner() -> Result<(), String> {
    for (imports, body) in [
        (
            "use demo::owner;\n",
            "    assert_eq!({ fn owner(_: i32, _: i32) -> i32 { 777 } owner(100, 100) }, 777);\n",
        ),
        (
            "",
            "    assert_eq!({ fn owner(_: i32, _: i32) -> i32 { 777 } owner(100, 100) }, 777);\n",
        ),
        (
            "",
            "    assert_eq!({ use demo::rival::other as owner; owner(100, 100) }, 777);\n",
        ),
        (
            "use demo::owner;\n",
            "    assert!({ fn owner(_: i32, _: i32) -> i32 { 777 } owner(100, 100) } == 777);\n",
        ),
        // The declaration and the call on separate lines of the argument.
        (
            "use demo::owner;\n",
            "    assert_eq!(\n        {\n            fn owner(_: i32, _: i32) -> i32 {\n                777\n            }\n            owner(100, 100)\n        },\n        777\n    );\n",
        ),
    ] {
        assert_ne!(
            class_with(imports, body)?,
            ExposureClass::Exposed,
            "the block's own item runs, not the owner:\n{imports}{body}"
        );
    }
    // The rename covers its whole block, a call written before it too.
    assert_ne!(
        class_with(
            "use demo::owner;\n",
            "    assert_eq!({ let got = owner(100, 100); use demo::rival::other as owner; got }, 777);\n"
        )?,
        ExposureClass::Exposed,
        "the block's rename covers the earlier call"
    );
    // The rename at the end of a long import list is still the same `use`.
    let names = (0..120)
        .map(|index| format!("other as x{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    let body = format!(
        "    assert_eq!({{ use demo::rival::{{{names}, other as owner}}; owner(100, 100) }}, 777);\n"
    );
    assert_ne!(
        class_with("use demo::owner;\n", &body)?,
        ExposureClass::Exposed,
        "the rename ends a long import list:\n{body}"
    );
    Ok(())
}

/// A rename to the name of a local is not a second binding of that local:
/// the assertion on a field the owner did not write stays as it reads
/// without the rename.
#[test]
fn a_macro_argument_rename_to_a_locals_name_does_not_raise_the_reading() -> Result<(), String> {
    let test = |rename: &str| {
        format!(
            "use demo::owner;\n\nstruct P {{\n    v: i32,\n    w: i32,\n}}\n\n#[test]\nfn t() {{\n    let p = P {{\n        v: owner(100, 100),\n        w: 7,\n    }};\n{rename}    assert_eq!(p.w, 7);\n}}\n"
        )
    };
    let plain = class_of(LIBRARY, DIFF, &test(""), ProbeFamily::Predicate)?;
    assert_ne!(
        plain,
        ExposureClass::Exposed,
        "the field is not the owner's"
    );
    for rename in [
        "    assert!({ use std::fmt::Write as p; true });\n",
        "    assert!({ { use std::fmt::Write as p; } true });\n",
    ] {
        assert_eq!(
            class_of(LIBRARY, DIFF, &test(rename), ProbeFamily::Predicate)?,
            plain,
            "the rename binds no local:\n{rename}"
        );
    }
    Ok(())
}

/// The owner still runs: nothing in the argument takes its name.
#[test]
fn an_unrelated_item_inside_a_macro_argument_keeps_the_owner_call() -> Result<(), String> {
    // History-sync join (#17712): the joined oracle-identity gate leaves the
    // rows listed here below exposed. Main reads every row exposed.
    const UNDER_CREDITED: &[(usize, ExposureClass)] = &[
        (1, ExposureClass::WeaklyExposed),
        (2, ExposureClass::WeaklyExposed),
        (3, ExposureClass::StaticUnknown),
        (4, ExposureClass::WeaklyExposed),
        (5, ExposureClass::WeaklyExposed),
    ];
    let mut under_credited = Vec::new();
    for (row, (imports, body)) in [
        (
            "use demo::owner;\n",
            "    assert_eq!(owner(100, 100), 90);\n",
        ),
        (
            "use demo::owner;\n",
            "    assert_eq!({ fn helper(x: i32) -> i32 { x } helper(owner(100, 100)) }, 90);\n",
        ),
        // The real owner imported inside the argument, under its own name.
        (
            "",
            "    assert_eq!({ use demo::owner; owner(100, 100) }, 90);\n",
        ),
        // The real owner renamed to its own name.
        (
            "",
            "    assert_eq!({ use demo::owner as owner; owner(100, 100) }, 90);\n",
        ),
        // `stringify!` declares nothing.
        (
            "use demo::owner;\n",
            "    assert_eq!({ let _s = stringify!(fn owner() {}); owner(100, 100) }, 90);\n",
        ),
        // Another item renamed to another name.
        (
            "use demo::owner;\n",
            "    assert_eq!({ use demo::rival::other as rival; rival(1, 1) - 777 + owner(100, 100) }, 90);\n",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        match class_with(imports, body)? {
            ExposureClass::Exposed => {}
            other => under_credited.push((row, other)),
        }
    }
    assert_eq!(under_credited, UNDER_CREDITED);
    // A rename in one assertion's block ends with that block: the later call
    // is the owner's.
    // History-sync join (#17712): the two rows that rename the std trait to
    // the owner's name stay unknown here. Main reads all four exposed.
    let mut readings = Vec::new();
    for body in [
        "    assert!({ use std::fmt::Write as owner; true });\n    assert_eq!(owner(100, 100), 90);\n",
        "    assert!({ use demo::rival as owner; true });\n    assert_eq!(owner(100, 100), 90);\n",
        // The renamed name called in the block, and the owner after it.
        "    assert!({ use demo::rival::other as owner; owner(1, 1) == 777 });\n    assert_eq!(owner(100, 100), 90);\n",
        // Text under `stringify!` calls nothing.
        "    assert!({ use std::fmt::Write as owner; !stringify!(owner()).is_empty() });\n    assert_eq!(owner(100, 100), 90);\n",
    ] {
        readings.push(class_with("use demo::owner;\n", body)?);
    }
    assert_eq!(
        readings,
        [
            ExposureClass::StaticUnknown,
            ExposureClass::Exposed,
            ExposureClass::Exposed,
            ExposureClass::StaticUnknown,
        ]
    );
    // An unrelated rename in a macro argument of a parameterised test: the
    // case values still bind, as they do with the rename as a statement.
    for rename in [
        "    assert_eq!({ use std::fmt::Write as W; 1 }, 1);\n",
        "    use std::fmt::Write as W;\n    assert_eq!({ 1 }, 1);\n",
        "    assert_eq!({ use demo::owner as owner; 1 }, 1);\n",
    ] {
        let test = format!(
            "use demo::owner;\nuse rstest::rstest;\n\n#[rstest]\n#[case(100, 100, 90)]\nfn t(#[case] a: i32, #[case] t: i32, #[case] e: i32) {{\n{rename}    assert_eq!(owner(a, t), e);\n}}\n"
        );
        assert_eq!(
            class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate)?,
            ExposureClass::Exposed,
            "an unrelated rename does not unbind the case values:\n{test}"
        );
    }
    Ok(())
}

/// A same-file helper reaches the owner only when its call names the owner:
/// an item inside a macro argument that takes the owner's name in the helper,
/// or the helper's name in the test, breaks the path.
#[test]
fn an_item_inside_a_macro_argument_breaks_a_helper_path_to_the_owner() -> Result<(), String> {
    const HELPER: &str =
        "use demo::owner;\n\nfn call(a: i32, t: i32) -> i32 {\n    owner(a, t)\n}\n\n";
    let class = |test: String| class_of(LIBRARY, DIFF, &test, ProbeFamily::Predicate);
    assert_eq!(
        class(format!(
            "{HELPER}#[test]\nfn t() {{\n    assert_eq!(call(100, 100), 90);\n}}\n"
        ))?,
        ExposureClass::Exposed,
        "the helper calls the owner"
    );
    for test in [
        "fn call() -> i32 {\n    dbg!({ use demo::rival::other as owner; owner(100, 100) })\n}\n\n#[test]\nfn t() {\n    assert_eq!(call(), 777);\n}\n".to_string(),
        format!(
            "{HELPER}#[test]\nfn t() {{\n    assert_eq!({{ fn call(_: i32, _: i32) -> i32 {{ 777 }} call(100, 100) }}, 777);\n}}\n"
        ),
    ] {
        assert_eq!(
            class(test.clone())?,
            ExposureClass::NoStaticPath,
            "no call reaches the owner:\n{test}"
        );
    }
    Ok(())
}
