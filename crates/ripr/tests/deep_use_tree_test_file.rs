//! #20789: a test file holding a deeply nested `use` tree aborted
//! `ripr check` with a stack overflow in a classify worker, after the
//! expected `rust_nesting_budget` parse refusal. The `use` reader walked one
//! stack frame per brace level. The run now finishes and reports the
//! nesting limit. In an in-process debug build the old reader did not
//! overflow but spent over two minutes on these two files (quadratic
//! rescans); the walker takes about a second, so a generous time budget
//! also guards the rescans.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1 +1 @@
-pub fn f(x: u32) -> bool { x >= 1 }
+pub fn f(x: u32) -> bool { x > 1 }
";

struct TempRepo {
    root: PathBuf,
}

impl TempRepo {
    fn with_use_tree(tree: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-deep-use-tree-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let write = |path: &str, text: &str| -> Result<(), String> {
            let path = root.join(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("create {} failed: {error}", parent.display()))?;
            }
            std::fs::write(&path, text)
                .map_err(|error| format!("write {} failed: {error}", path.display()))
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        )?;
        write("src/lib.rs", "pub fn f(x: u32) -> bool { x > 1 }\n")?;
        write(
            "tests/t.rs",
            &format!("#[test]\nfn t() {{\n    assert!(p::f(1));\n}}\nuse {tree};\n"),
        )?;
        write("diff.patch", PATCH)?;
        Ok(Self { root })
    }

    fn finding_count(&self) -> Result<usize, String> {
        let output = check_workspace(CheckInput {
            root: self.root.clone(),
            base: None,
            diff_file: Some(self.root.join("diff.patch")),
            mode: Mode::Ready,
            format: OutputFormat::Json,
            include_unchanged_tests: true,
            ..CheckInput::default()
        })?;
        Ok(output.findings.len())
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_deeply_nested_use_tree_in_a_test_file_does_not_abort_the_check() -> Result<(), String> {
    let depth = 20_000;
    let started = std::time::Instant::now();
    for tree in [
        format!("{}b{}", "{".repeat(depth), "}".repeat(depth)),
        format!("{}b{}", "a::{".repeat(depth), "}".repeat(depth)),
    ] {
        let repo = TempRepo::with_use_tree(&tree)?;
        assert!(
            repo.finding_count()? > 0,
            "premise: the changed comparison still yields findings"
        );
    }
    let spent = started.elapsed();
    assert!(
        spent < std::time::Duration::from_secs(60),
        "two deep use trees took {spent:?}; the linear reader takes about a second"
    );
    Ok(())
}
