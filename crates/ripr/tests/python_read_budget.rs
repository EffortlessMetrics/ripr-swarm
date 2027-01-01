//! #21307: when the byte budget cannot cover a Python workspace, the changed
//! file and its test are read before files that merely sort earlier.

#![cfg(feature = "lang-python")]

use std::path::PathBuf;

const SOURCE: &str = "def discount(amount):
    if amount >= 100:
        return amount - 10
    return amount
";

const TEST: &str = "from shop.discount import discount


def test_threshold():
    assert discount(100) == 90
";

const DIFF: &str = "diff --git a/shop/discount.py b/shop/discount.py
index 0000000..1111111 100644
--- a/shop/discount.py
+++ b/shop/discount.py
@@ -1,4 +1,4 @@
 def discount(amount):
-    if amount > 100:
+    if amount >= 100:
         return amount - 10
     return amount
";

const SMALL_BUDGET: u64 = 512;
const LARGE_BUDGET: u64 = 65_536;

struct Workspace(PathBuf);

impl Workspace {
    fn new(name: &str) -> Result<Self, String> {
        let root = std::env::temp_dir().join(format!(
            "ripr-python-read-budget-{name}-{}",
            std::process::id()
        ));
        let workspace = Self(root);
        workspace.write("ripr.toml", "[languages]\nenabled = [\"python\"]\n")?;
        workspace.write("shop/discount.py", SOURCE)?;
        workspace.write("tests/test_discount.py", TEST)?;
        workspace.write("diff.patch", DIFF)?;
        Ok(workspace)
    }

    fn write(&self, path: &str, text: &str) -> Result<(), String> {
        let file = self.0.join(path);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| format!("mkdir {path}: {error}"))?;
        }
        std::fs::write(&file, text).map_err(|error| format!("write {path}: {error}"))
    }

    fn check(&self, budget: u64) -> Result<serde_json::Value, String> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("diff.patch"))
            .args(["--mode", "fast", "--format", "json"])
            .env("RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES", budget.to_string())
            .output()
            .map_err(|error| format!("run ripr: {error}"))?;
        serde_json::from_slice(&output.stdout).map_err(|error| {
            format!(
                "parse json: {error}\nstderr:\n{}",
                String::from_utf8_lossy(&output.stderr)
            )
        })
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_spent_budget_still_reads_the_changed_file_and_its_test() -> Result<(), String> {
    let workspace = Workspace::new("padding")?;
    let padding = format!("# {}\n", "padding".repeat(64));
    assert!((padding.len() as u64) < SMALL_BUDGET);
    assert!((padding.len() + SOURCE.len()) as u64 > SMALL_BUDGET);
    assert!((SOURCE.len() + TEST.len()) as u64 <= SMALL_BUDGET);
    workspace.write("aaa/padding.py", &padding)?;

    let complete = workspace.check(LARGE_BUDGET)?;
    assert_eq!(complete["analysis_outcome"]["analysis_complete"], true);
    let findings = complete["findings"]
        .as_array()
        .ok_or("findings is not an array")?;
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["classification"], "exposed", "{findings:?}");

    let partial = workspace.check(SMALL_BUDGET)?;
    assert_eq!(partial["analysis_outcome"]["analysis_complete"], false);
    let limitations = partial["analysis_outcome"]["outcome"]["limitations"]
        .as_array()
        .ok_or("limitations is not an array")?;
    assert!(
        limitations
            .iter()
            .any(|limit| limit["path"] == "aaa/padding.py"),
        "{limitations:?}"
    );
    assert_eq!(partial["findings"], complete["findings"]);
    Ok(())
}

/// An unread `conftest.py` leaves every test below it unknown, so it is read
/// before a file that merely sits beside the change.
#[test]
fn a_spent_budget_still_reads_the_conftest_above_the_test() -> Result<(), String> {
    let workspace = Workspace::new("conftest")?;
    let conftest = format!("X = 1\n# {}\n", "c".repeat(100));
    let neighbour = format!("# {}\n", "n".repeat(300));
    let needed = SOURCE.len() + TEST.len();
    assert!((needed + conftest.len()) as u64 <= SMALL_BUDGET);
    assert!((needed + neighbour.len()) as u64 <= SMALL_BUDGET);
    assert!((needed + conftest.len() + neighbour.len()) as u64 > SMALL_BUDGET);
    workspace.write("conftest.py", &conftest)?;
    workspace.write("shop/zbig.py", &neighbour)?;

    let complete = workspace.check(LARGE_BUDGET)?;
    assert_eq!(
        complete["findings"][0]["classification"], "exposed",
        "{complete}"
    );
    let partial = workspace.check(SMALL_BUDGET)?;
    assert_eq!(partial["analysis_outcome"]["analysis_complete"], false);
    assert_eq!(partial["findings"], complete["findings"]);
    Ok(())
}

/// #20754: a literal of a million digits in the changed file kept the check
/// busy for over half a minute, once per reader that lexes the file. Each
/// place ends in a named limitation instead: beside the change, inside the
/// changed function, and on the changed line itself.
#[test]
fn a_very_long_number_in_the_changed_file_is_a_named_limitation() -> Result<(), String> {
    let long = "7".repeat(1_000_000);
    let started = std::time::Instant::now();
    for (label, source, diff) in [
        (
            "beside",
            format!("{SOURCE}\n\nLIMIT = {long}\n"),
            DIFF.to_string(),
        ),
        (
            "inside",
            SOURCE.replace(
                "    return amount\n",
                &format!("    return amount or {long}\n"),
            ),
            DIFF.replace(
                "     return amount\n",
                &format!("     return amount or {long}\n"),
            ),
        ),
        (
            "changed",
            SOURCE.replace(">= 100", &format!(">= {long}")),
            DIFF.replace(">= 100", &format!(">= {long}")),
        ),
    ] {
        let workspace = Workspace::new(&format!("long-{label}"))?;
        workspace.write("shop/discount.py", &source)?;
        workspace.write("diff.patch", &diff)?;
        let read = workspace.check(64 * 1024 * 1024)?;
        assert_eq!(
            read["analysis_outcome"]["analysis_complete"], false,
            "{label}"
        );
        let limitations = read["analysis_outcome"]["outcome"]["limitations"].to_string();
        assert!(
            limitations.contains("shop/discount.py"),
            "{label}: {limitations:.2000}"
        );
    }
    // Three runs took about two minutes before; the bound only tells a return
    // of the quadratic lexer from a slow machine.
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "{:?}",
        started.elapsed()
    );
    Ok(())
}
