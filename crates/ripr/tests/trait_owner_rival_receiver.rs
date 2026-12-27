//! End-to-end witness for #19647: for a method owner (a trait impl, a trait
//! default or an inherent method), a method call whose receiver names another
//! type with its own `self` method of the owner's name (`L.check(10)`) runs
//! that type's method, so its arguments are no boundary input of the owner.
//! A method call on the owner's own self type still is.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// The trait-impl owner `<C as Tr>::check`.
const TRAIT_IMPL: &str = "pub trait Tr {\n    fn check(&self, qty: u32) -> bool;\n}\n\npub struct C;\n\nimpl Tr for C {\n    fn check(&self, qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

/// The same owner beside a second library type that implements the trait.
const TRAIT_IMPL_WITH_E: &str = "pub trait Tr {\n    fn check(&self, qty: u32) -> bool;\n}\n\npub struct C;\n\nimpl Tr for C {\n    fn check(&self, qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\npub struct E;\n\nimpl Tr for E {\n    fn check(&self, qty: u32) -> bool {\n        qty > 10\n    }\n}\n";

/// The trait default owner `Tr::check`, used by `C`.
const TRAIT_DEFAULT: &str = "pub trait Tr {\n    fn check(&self, qty: u32) -> bool {\n        qty >= 10\n    }\n}\n\npub struct C;\n\nimpl Tr for C {}\n";

/// A test that runs the owner off the boundary (50 is on the same side of
/// `> 10` and `>= 10`), so it passes on both versions.
const OFF_BOUNDARY: &str = "#[test]\nfn t() {\n    assert_eq!(C.check(50), true);\n}\n\n";

/// A test-file type with its own inherent `check`.
const INHERENT_L: &str =
    "struct L;\n\nimpl L {\n    fn check(&self, q: u32) -> bool {\n        q > 10\n    }\n}\n\n";

/// A test-file type with its own impl of the trait.
const TRAIT_L: &str = "struct L;\n\nimpl Tr for L {\n    fn check(&self, q: u32) -> bool {\n        q > 10\n    }\n}\n\n";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The class of the predicate finding on the changed line of `lib` (its
/// `qty >= 10` line was `qty > 10`) with the integration test files `tests`.
fn predicate_class(lib: &str, tests: &[(&str, String)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-trait-rival-receiver-{}-{sequence}",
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
    for (path, text) in tests {
        write(path, text)?;
    }
    let lines = lib.lines().collect::<Vec<_>>();
    let hunk = lines
        .iter()
        .map(|line| {
            if line.contains("qty >= 10") {
                format!("-{}\n+{line}\n", line.replace(">= 10", "> 10"))
            } else {
                format!(" {line}\n")
            }
        })
        .collect::<String>();
    let count = lines.len();
    write(
        "diff.patch",
        &format!(
            "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,{count} +1,{count} @@\n{hunk}"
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
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.family.as_str() == "predicate")
        .map(|finding| finding.class)
        .ok_or_else(|| "no predicate finding".to_string())
}

fn one_file(text: String) -> Vec<(&'static str, String)> {
    vec![("tests/t.rs", text)]
}

#[test]
fn a_method_call_on_another_type_is_no_boundary_input_of_a_trait_owner() -> Result<(), String> {
    // The issue's shapes. Ground truth (cargo test): every test passes on
    // the old and the new source, since nothing runs the owner at 10.
    let cases = [
        (
            "test-file inherent rival",
            TRAIT_IMPL,
            INHERENT_L,
            "L.check(10)",
        ),
        (
            "test-file trait impl rival",
            TRAIT_IMPL,
            TRAIT_L,
            "L.check(10)",
        ),
        (
            "second library impl",
            TRAIT_IMPL_WITH_E,
            "",
            "demo::E.check(10)",
        ),
        (
            "trait default owner",
            TRAIT_DEFAULT,
            INHERENT_L,
            "L.check(10)",
        ),
    ];
    for (label, lib, rival, call) in cases {
        let class = predicate_class(
            lib,
            &one_file(format!(
                "use demo::{{C, Tr}};\n\n{rival}{OFF_BOUNDARY}#[test]\nfn o() {{\n    assert_eq!({call}, false);\n}}\n"
            )),
        )?;
        assert_eq!(class, ExposureClass::WeaklyExposed, "{label}");
    }
    // The rival call in the test that also runs the owner.
    let class = predicate_class(
        TRAIT_IMPL,
        &one_file(format!(
            "use demo::{{C, Tr}};\n\n{INHERENT_L}#[test]\nfn t() {{\n    assert_eq!(C.check(50), true);\n    assert_eq!(L.check(10), false);\n}}\n"
        )),
    )?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "rival in the same test"
    );
    Ok(())
}

#[test]
fn a_method_call_on_the_owner_type_still_supplies_the_boundary_input() -> Result<(), String> {
    // Controls: the boundary call's receiver is the owner's type, beside the
    // same rivals.
    let cases = [
        ("beside an inherent rival", TRAIT_IMPL, INHERENT_L),
        ("beside a trait impl rival", TRAIT_IMPL, TRAIT_L),
        ("beside a second library impl", TRAIT_IMPL_WITH_E, ""),
        ("trait default owner", TRAIT_DEFAULT, INHERENT_L),
        ("no rival", TRAIT_IMPL, ""),
    ];
    for (label, lib, rival) in cases {
        let class = predicate_class(
            lib,
            &one_file(format!(
                "use demo::{{C, Tr}};\n\n{rival}{OFF_BOUNDARY}#[test]\nfn o() {{\n    assert_eq!(C.check(10), false);\n}}\n"
            )),
        )?;
        // A `&self` method call: this composed tree's identity gate keeps it
        // weak (under-credit tracked in #17712; `exposed` without the gate).
        assert_eq!(class, ExposureClass::WeaklyExposed, "{label}");
    }
    Ok(())
}
