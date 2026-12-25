//! #6979: repo-scoped analysis gives no credit to a test in a file that no
//! Cargo target compiles, on both repo paths: the seam inventory behind
//! `ripr pilot` and the repo formats, and `check_workspace_repo` findings.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ripr::{CheckInput, OutputFormat};

const LIB: &str = "pub fn discount(amount: u32) -> u32 {
    if amount >= 100 {
        amount - 10
    } else {
        amount
    }
}

#[cfg(test)]
mod tests;
";

const TEST: &str = "use super::super::discount;

#[test]
fn discount_at_boundary() {
    assert_eq!(discount(100), 90);
    assert_eq!(discount(99), 99);
}
";

const TEST_FILE: &str = "src/tests/discount_cases.rs";

struct Crate(PathBuf);

impl Crate {
    /// `tests_mod` is the text of `src/tests/mod.rs`, which decides whether
    /// rustc compiles [`TEST_FILE`].
    fn new(tests_mod: &str) -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-repo-unbuilt-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let fixture = Self(root);
        fixture.write(
            "Cargo.toml",
            "[package]\nname = \"p\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        fixture.write("src/lib.rs", LIB)?;
        fixture.write("src/tests/mod.rs", tests_mod)?;
        fixture.write(TEST_FILE, TEST)?;
        Ok(fixture)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let full = self.0.join(path);
        let parent = full.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        std::fs::write(full, text).map_err(|error| error.to_string())
    }

    fn input(&self) -> CheckInput {
        CheckInput {
            root: self.0.clone(),
            format: OutputFormat::RepoExposureJson,
            ..CheckInput::default()
        }
    }

    /// The seam-inventory report's seam count, and whether it names the test.
    fn seam_report(&self) -> Result<(u64, bool), String> {
        let output = ripr::app::repo_seam_inventory_input(self.input());
        let rendered = ripr::render_check(&output, &OutputFormat::RepoExposureJson)
            .map_err(|error| error.to_string())?;
        let report: serde_json::Value =
            serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
        let total = report["metrics"]["seams_total"]
            .as_u64()
            .ok_or("no seams_total")?;
        Ok((total, rendered.contains("discount_at_boundary")))
    }

    /// The finding count, and how many findings relate the test.
    fn findings(&self) -> Result<(usize, usize), String> {
        let output =
            ripr::app::check_workspace_repo(self.input()).map_err(|error| error.to_string())?;
        let related = output
            .findings
            .iter()
            .filter(|finding| {
                finding
                    .related_tests
                    .iter()
                    .any(|test| test.name == "discount_at_boundary")
            })
            .count();
        Ok((output.findings.len(), related))
    }
}

impl Drop for Crate {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_undeclared_test_file_gets_no_repo_credit() -> Result<(), String> {
    let fixture = Crate::new("")?;

    let (seams, credited) = fixture.seam_report()?;
    assert!(seams > 0, "the owner still seeds seams");
    assert!(!credited, "seam inventory credited an uncompiled test");

    let (findings, related) = fixture.findings()?;
    assert!(findings > 0, "the owner still has findings");
    assert_eq!(related, 0, "repo findings related an uncompiled test");
    Ok(())
}

#[test]
fn a_declared_test_file_keeps_its_repo_credit() -> Result<(), String> {
    let fixture = Crate::new("mod discount_cases;\n")?;

    let (_, credited) = fixture.seam_report()?;
    assert!(credited, "seam inventory lost a compiled test");

    let (_, related) = fixture.findings()?;
    assert!(related > 0, "repo findings lost a compiled test");
    Ok(())
}
