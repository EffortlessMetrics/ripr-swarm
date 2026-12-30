//! End-to-end witness for #19638: a boundary input passed to a same-named
//! function that is not the changed associated function (the test file's own
//! `fn check`, or `L::check` on a test-file type) is no input of the owner, so
//! it cannot turn a non-discriminating call of the owner into an `exposed`
//! predicate. A boundary input passed to the owner itself still is.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The owner `C::check`; `qty >= 10` replaces `qty > 10`.
const LIB: &str = "pub struct C;\n\nimpl C {\n    pub fn check(qty: u32) -> bool {\n        qty >= 10\n    }\n}\n";

/// A free function a test file declares with the owner's name.
const FREE: &str = "fn check(q: u32) -> bool {\n    q > 10\n}\n\n";

/// A method of a test-file type with the owner's name.
const METHOD: &str =
    "struct L;\n\nimpl L {\n    fn check(q: u32) -> bool {\n        q > 10\n    }\n}\n\n";

/// A test that runs the owner off the boundary (50 is on the same side of
/// `> 10` and `>= 10`), so it passes on both versions.
const OFF_BOUNDARY: &str = "#[test]\nfn t() {\n    assert_eq!(demo::C::check(50), true);\n}\n\n";

/// The class of the predicate finding on the changed line of [`LIB`] with
/// the integration test files `tests`.
fn predicate_class(tests: &[(&str, String)]) -> Result<ExposureClass, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let repo = TempRepo {
        root: std::env::temp_dir().join(format!(
            "ripr-rival-name-boundary-{}-{sequence}",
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
    write("src/lib.rs", LIB)?;
    for (path, text) in tests {
        write(path, text)?;
    }
    let lines = LIB.lines().collect::<Vec<_>>();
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
fn a_boundary_input_to_a_same_named_test_file_function_is_not_owner_input() -> Result<(), String> {
    // The issue's shape: the boundary call is the test file's own `fn check`,
    // in another test. Ground truth (rustc --test): both tests pass on the
    // old and the new source.
    let class = predicate_class(&one_file(format!(
        "{FREE}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "local fn in another test"
    );
    // The same call in the test that runs the owner.
    let class = predicate_class(&one_file(format!(
        "{FREE}#[test]\nfn t() {{\n    assert_eq!(demo::C::check(50), true);\n    assert_eq!(check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "local fn in the same test"
    );
    // A method of a test-file type with the owner's name.
    let class = predicate_class(&one_file(format!(
        "{METHOD}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(L::check(10), false);\n}}\n"
    )))?;
    assert_eq!(class, ExposureClass::WeaklyExposed, "test-file type method");
    // Method syntax on a test-file type: an owner without `self` is never
    // reached by a method call.
    let class = predicate_class(&one_file(format!(
        "struct L;\n\nimpl L {{\n    fn check(&self, q: u32) -> bool {{\n        q > 10\n    }}\n}}\n\n{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(L.check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "method syntax on a test-file type"
    );
    // The boundary call in a second test file.
    let class = predicate_class(&[
        ("tests/t.rs", OFF_BOUNDARY.to_string()),
        (
            "tests/u.rs",
            format!("{FREE}#[test]\nfn other() {{\n    assert_eq!(check(10), false);\n}}\n"),
        ),
    ])?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "local fn in another file"
    );
    Ok(())
}

#[test]
fn a_boundary_input_to_the_owner_itself_still_exposes() -> Result<(), String> {
    // Controls: the boundary input reaches the owner through its spelled
    // path, an import of its type, or a table row, beside a rival `fn check`.
    for call in ["demo::C::check(10)", "C::check(10)"] {
        let class = predicate_class(&one_file(format!(
            "use demo::C;\n\n{FREE}{OFF_BOUNDARY}#[test]\nfn good() {{\n    assert_eq!({call}, false);\n}}\n"
        )))?;
        assert_eq!(class, ExposureClass::Exposed, "{call} beside a rival");
    }
    let class = predicate_class(&one_file(format!(
        "{FREE}#[test]\nfn rows() {{\n    for (q, want) in [(10, false), (11, true)] {{\n        assert_eq!(demo::C::check(q), want);\n    }}\n}}\n"
    )))?;
    assert_eq!(class, ExposureClass::Exposed, "table rows beside a rival");
    Ok(())
}

/// A test-file module `m` with a type named like the owner's.
const SAME_NAMED: &str = "mod m {\n    pub struct C;\n\n    impl C {\n        pub fn check(q: u32) -> bool {\n            q > 10\n        }\n    }\n}\n\n";

#[test]
fn a_same_named_test_file_type_withholds_a_bare_type_path_input() -> Result<(), String> {
    // `use m::C;` binds the test file's type, so the bare `C::check(10)` in
    // another test is no owner input.
    let class = predicate_class(&one_file(format!(
        "use m::C;\n\n{SAME_NAMED}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(C::check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "bare call bound to the test-file type"
    );
    // A module path that names the test-file type.
    let class = predicate_class(&one_file(format!(
        "{SAME_NAMED}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(m::C::check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "module path to the test-file type"
    );
    // Accepted lost credit (RIPR-SPEC-0186): with the crate type imported the
    // bare call is the owner's, but the reader does not resolve imports, so
    // any same-named test-file type with the method withholds the input.
    let class = predicate_class(&one_file(format!(
        "use demo::C;\n\n{SAME_NAMED}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(C::check(10), false);\n}}\n"
    )))?;
    assert_eq!(
        class,
        ExposureClass::WeaklyExposed,
        "bare call beside a same-named test-file type"
    );
    // Control: the spelled crate path still settles.
    let class = predicate_class(&one_file(format!(
        "{SAME_NAMED}{OFF_BOUNDARY}#[test]\nfn other() {{\n    assert_eq!(demo::C::check(10), false);\n}}\n"
    )))?;
    assert_eq!(class, ExposureClass::Exposed, "spelled crate path");
    Ok(())
}
