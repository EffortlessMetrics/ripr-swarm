//! #15274 repro 6: `self.balance += n;` became `self.balance += n.max(0);`.
//! The replacement is a `call_deletion` probe, and the removed line keeps a
//! base-side `static_unknown` twin (#7807). A test that pins the field after
//! a deposit the clamp leaves alone (`deposit(3)` from 5, expecting 8) tells
//! the written statement from its deletion, yet the finding stayed
//! `weakly_exposed`, and `verify` was refused with no way forward.
//!
//! The field read now confirms a `call_deletion` probe as it confirms a
//! `field_construction` one, and a removed line's `static_unknown` twin
//! beside an `exposed` replacement at the same owner, file and line is a
//! stated limit, so `verify` reads `complete_with_limits`. A test that only
//! restates the seeded field cannot tell the statement from its deletion and
//! keeps the refusal.
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

const AFTER: &str = "pub struct Account {
    pub balance: i64,
}

impl Account {
    pub fn deposit(&mut self, n: i64) {
        self.balance += n.max(0);
    }
}
";

const PATCH: &str = "diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -5,5 +5,5 @@ pub struct Account {
 impl Account {
     pub fn deposit(&mut self, n: i64) {
-        self.balance += n;
+        self.balance += n.max(0);
     }
 }
";

const NEGATIVE: &str = "#[test]
fn negative_deposit_is_ignored() {
    let mut account = demo::Account { balance: 5 };
    account.deposit(-3);
    assert_eq!(account.balance, 5);
}
";

const POSITIVE: &str = "#[test]
fn positive_deposit_adds() {
    let mut account = demo::Account { balance: 5 };
    account.deposit(3);
    assert_eq!(account.balance, 8);
}
";

struct Scratch(PathBuf);

impl Scratch {
    fn create(tests: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-compound-assign-verify-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        // CI sets TMPDIR inside the checkout; its own repository keeps the
        // scratch an exact Git top-level (#10683).
        common::fixture_git::fixture_git_ok(&root, &["init", "-q"])
            .map_err(|error| format!("fixture git init: {error}"))?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(root.join("src/lib.rs"), AFTER).map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/deposit.rs"), tests).map_err(|error| error.to_string())?;
        std::fs::write(root.join("diff.patch"), PATCH).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }

    /// The agent format's `#ripr` header and `verify=` line.
    fn agent_summary(&self) -> Result<(String, String), String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(&self.0)
            .arg("--diff")
            .arg(self.0.join("diff.patch"))
            .args(["--format", "agent"])
            .output()
            .map_err(|error| format!("ripr check: {error}"))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let line = |prefix: &str| {
            stdout
                .lines()
                .find(|line| line.starts_with(prefix))
                .map(str::to_owned)
                .ok_or_else(|| format!("no `{prefix}` line in:\n{stdout}"))
        };
        Ok((line("#ripr agent")?, line("verify=")?))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn premise_the_patch_changes_only_the_compound_assignment() {
    assert_eq!(
        AFTER.lines().nth(6),
        Some("        self.balance += n.max(0);")
    );
}

#[test]
fn a_pin_that_tells_the_write_from_its_deletion_completes_with_a_stated_limit() -> Result<(), String>
{
    let (header, verify) = Scratch::create(&format!("{NEGATIVE}{POSITIVE}"))?.agent_summary()?;
    assert!(
        header.contains("findings=2 gaps=0 exposed=1 static_unknown=1"),
        "{header}"
    );
    assert_eq!(
        verify,
        "verify=complete_with_limits|outcome=complete_with_findings|findings=2|exposed=1|limits=static_unknown:1"
    );
    Ok(())
}

#[test]
fn a_test_that_restates_the_seeded_field_keeps_the_refusal() -> Result<(), String> {
    // Deleting the statement also leaves the balance at 5, so this test
    // cannot tell the written statement from its deletion.
    let (header, verify) = Scratch::create(NEGATIVE)?.agent_summary()?;
    assert!(header.contains("gaps=1"), "{header}");
    assert!(header.contains("weakly_exposed=1"), "{header}");
    assert!(
        verify.starts_with("verify=refused|")
            && verify.ends_with("reason=unexposed_findings_remain"),
        "{verify}"
    );
    Ok(())
}
