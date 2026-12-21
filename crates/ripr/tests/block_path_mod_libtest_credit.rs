//! #19920: integration-test files loaded only through a block-level `#[path] mod`
//! must not credit their `#[test]` functions; item-level loaders still do.

use ripr::{CheckInput, ExposureClass, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const OWNER: &str = "pub fn gate(input: u32) -> bool {\n    input >= 10\n}\n";
const STRONG: &str = "#[test]\nfn strong() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n";
const DIFF: &str = "diff --git a/src/lib.rs b/src/lib.rs\nindex 0000000..1111111 100644\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,3 +1,3 @@\n pub fn gate(input: u32) -> bool {\n-    input > 10\n+    input >= 10\n }\n";

struct TempRepo {
    root: PathBuf,
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_no_related_oracle(finding: &ripr::Finding) {
    assert!(
        finding
            .related_tests
            .iter()
            .all(|related| related.oracle.is_none()),
        "unexpected related-test oracle: {:?}",
        finding.related_tests
    );
}

fn gate_finding(repo: &TempRepo) -> Result<ripr::Finding, String> {
    let output = check_workspace(CheckInput {
        root: repo.root.clone(),
        base: None,
        diff_file: Some(repo.root.join("diff.patch")),
        mode: Mode::Ready,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })
    .map_err(|error| format!("check: {error}"))?;
    output
        .findings
        .into_iter()
        .find(|finding| finding.probe.expression.contains("input >= 10"))
        .ok_or_else(|| "no finding for `input >= 10`".to_string())
}

fn repo(files: &[(&str, &str)]) -> Result<TempRepo, String> {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "ripr-block-path-19920-{}-{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |path: &str, text: &str| -> Result<(), String> {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("dir {path:?}: {error}"))?;
        }
        std::fs::write(&path, text).map_err(|error| format!("write {path:?}: {error}"))
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"pkg\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )?;
    write("src/lib.rs", OWNER)?;
    for (path, text) in files {
        write(path, text)?;
    }
    write("diff.patch", DIFF)?;
    Ok(TempRepo { root })
}

#[test]
fn function_body_path_loader_withholds_strong_tests() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn const_block_path_loader_withholds_strong_tests() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "const _: () = {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n};\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn transitive_child_of_block_loaded_file_is_withheld() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/host.rs\"]\n    mod host;\n}\n",
        ),
        ("tests/N/host.rs", "mod child;\n"),
        (
            "tests/N/child.rs",
            "#[test]\nfn leaf() {\n    assert_eq!(pkg::gate(10), true);\n    assert_eq!(pkg::gate(9), false);\n}\n",
        ),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn top_level_path_loader_still_credits() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "#[path = \"N/strong.rs\"]\nmod strong;\n"),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(
        !finding.related_tests.is_empty(),
        "expected a related test oracle"
    );
    Ok(())
}

#[test]
fn wrapper_module_path_loader_still_credits() -> Result<(), String> {
    // rustc resolves `#[path]` inside `mod wrapper` below `tests/wrapper/`,
    // not beside `tests/real.rs` (#19984).
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod wrapper {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/wrapper/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}

const WEAK: &str = "#[test]\nfn weak() {}\n";

#[test]
fn inline_wrapper_path_loader_does_not_credit_unloaded_decoy() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod wrapper {\n    #[path = \"Q/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/wrapper/Q/strong.rs", WEAK),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    // The weak test that does run calls nothing, and the strong decoy is
    // loaded by nothing: no static path, as in the no-`#[path]` control.
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn block_path_loader_inside_inline_module_withholds_strong_tests() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod m {\n    fn f() {\n        #[path = \"strong.rs\"]\n        mod strong;\n    }\n}\n",
        ),
        ("tests/m/strong.rs", STRONG),
        ("tests/strong.rs", WEAK),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn block_path_loader_inside_inline_module_in_subdirectory_file_withholds() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real/main.rs",
            "mod m {\n    fn f() {\n        #[path = \"strong.rs\"]\n        mod strong;\n    }\n}\n",
        ),
        ("tests/real/m/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn block_path_loader_inside_test_fn_in_inline_module_withholds() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod inner {\n    #[test]\n    fn t() {\n        #[path = \"strong.rs\"]\n        mod strong;\n    }\n}\n",
        ),
        ("tests/inner/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn same_literal_item_and_block_loaders_resolving_apart_do_not_hide_block() -> Result<(), String> {
    // Item-level loads `tests/m/x/s.rs` (weak, runs); block-level loads
    // `tests/x/s.rs` (strong, never runs). Same literal, different targets.
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod m {\n    #[path = \"x/s.rs\"]\n    mod a;\n}\nfn f() {\n    #[path = \"x/s.rs\"]\n    mod b;\n}\n",
        ),
        ("tests/m/x/s.rs", WEAK),
        ("tests/x/s.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn same_literal_top_item_and_inline_block_loaders_resolving_apart() -> Result<(), String> {
    // Item-level loads `tests/x/s.rs` (weak, runs); the block inside `m`
    // loads `tests/m/x/s.rs` (strong, never runs). Same literal.
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "#[path = \"x/s.rs\"]\nmod a;\nmod m {\n    fn f() {\n        #[path = \"x/s.rs\"]\n        mod b;\n    }\n}\n",
        ),
        ("tests/x/s.rs", WEAK),
        ("tests/m/x/s.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn non_root_file_inline_path_loader_still_credits() -> Result<(), String> {
    // #20040: `tests/sub/foo.rs` is not a root, so rustc loads the inline
    // `#[path]` below `tests/sub/foo/m/`, not beside it.
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "#[path = \"sub/foo.rs\"]\nmod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    #[path = \"x/strong.rs\"]\n    pub mod strong;\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", STRONG),
        ("tests/sub/m/x/strong.rs", WEAK),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}

#[test]
fn non_root_file_inline_path_loader_does_not_credit_decoy() -> Result<(), String> {
    // The strong decoy sits where the pre-#20040 resolution looked
    // (`tests/sub/m/...`); rustc loads the weak file under `tests/sub/foo/m/...`.
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "#[path = \"sub/foo.rs\"]\nmod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    #[path = \"x/strong.rs\"]\n    pub mod strong;\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", WEAK),
        ("tests/sub/m/x/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::NoStaticPath);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn non_root_file_block_path_inside_inline_withholds() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        ("tests/real.rs", "#[path = \"sub/foo.rs\"]\nmod foo;\n"),
        (
            "tests/sub/foo.rs",
            "pub mod m {\n    pub fn f() {\n        #[path = \"x/strong.rs\"]\n        pub mod strong;\n    }\n}\n",
        ),
        ("tests/sub/foo/m/x/strong.rs", STRONG),
        ("tests/sub/m/x/strong.rs", WEAK),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::ReachableUnrevealed);
    assert_no_related_oracle(&finding);
    Ok(())
}

#[test]
fn dual_loaded_file_still_credits_when_item_level_path_exists() -> Result<(), String> {
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "fn f() {\n    #[path = \"N/strong.rs\"]\n    mod hidden;\n}\n\
             #[path = \"N/strong.rs\"]\nmod strong;\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
    Ok(())
}
