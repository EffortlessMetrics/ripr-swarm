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
    let finding = gate_finding(&repo(&[
        (
            "tests/real.rs",
            "mod wrapper {\n    #[path = \"N/strong.rs\"]\n    mod strong;\n}\n",
        ),
        ("tests/N/strong.rs", STRONG),
    ])?)?;
    assert_eq!(finding.class, ExposureClass::Exposed);
    assert!(!finding.related_tests.is_empty());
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
