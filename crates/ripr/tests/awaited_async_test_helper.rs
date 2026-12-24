//! Public-API controls for an `async fn` check helper a test awaits (#20539).
//!
//! The owner is `pub async fn over(qty: u32) -> bool { qty >= 10 }`, changed
//! from `qty > 10`. The test module holds one helper and one
//! `#[tokio::test]`. Calling an `async fn` only builds its future, so the
//! helper's assertion runs only when the test polls that future. A test that
//! awaits the helper wherever it names it borrows the assertion; any other
//! use of the helper's future lends nothing and the finding keeps the gap.
//!
//! Each row was run with `cargo test` against both versions of `over` when
//! the issue was filed: the awaited rows fail for the old version, the
//! refused rows pass for both. The crate is analyzed, never built, so it
//! declares no dependency. Static evidence only: no case here claims a
//! runtime mutation outcome.

use ripr::{CheckInput, Mode, OutputFormat, check_workspace, render_check};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "ripr-awaited-async-helper-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        // The guard owns only a directory this call created, and owns it
        // before anything is written inside.
        std::fs::create_dir(&path).map_err(|error| error.to_string())?;
        let scratch = Self(path);
        std::fs::create_dir(scratch.0.join("src")).map_err(|error| error.to_string())?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CHECK: &str =
    "async fn check(q: u32, e: bool) {\n        assert_eq!(over(q).await, e);\n    }";

fn predicate_finding(helper: &str, body: &str) -> Result<Value, String> {
    let scratch = Scratch::create()?;
    let manifest =
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n";
    let lib = format!(
        "pub async fn over(qty: u32) -> bool {{\n    qty >= 10\n}}\n\n#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    {helper}\n\n    #[tokio::test]\n    async fn t() {{\n        {body}\n    }}\n}}\n"
    );
    std::fs::write(scratch.0.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    std::fs::write(scratch.0.join("src/lib.rs"), lib).map_err(|error| error.to_string())?;
    let diff = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    qty > 10\n+    qty >= 10\n";
    let diff_file = scratch.0.join("change.diff");
    std::fs::write(&diff_file, diff).map_err(|error| error.to_string())?;
    let report = check_workspace(CheckInput {
        root: scratch.0.clone(),
        diff_file: Some(diff_file),
        mode: Mode::Fast,
        format: OutputFormat::Json,
        include_unchanged_tests: true,
        ..CheckInput::default()
    })?;
    let json: Value = serde_json::from_str(&render_check(&report, &OutputFormat::Json)?)
        .map_err(|error| error.to_string())?;
    json["findings"]
        .as_array()
        .ok_or("missing findings")?
        .iter()
        .find(|finding| finding["probe"]["family"] == "predicate")
        .cloned()
        .ok_or_else(|| format!("no predicate finding: {json}"))
}

#[test]
fn an_awaited_async_helper_lends_its_assertion() -> Result<(), String> {
    for body in [
        "check(10, false).await;",
        "check(11, true).await;\n        check(10, false).await;",
    ] {
        let finding = predicate_finding(CHECK, body)?;
        assert_eq!(
            finding["classification"], "weakly_exposed",
            "{body}: {finding}"
        );
        assert_eq!(finding["ripr"]["reach"]["state"], "yes", "{body}");
        let tests = finding["related_tests"].as_array().ok_or("related tests")?;
        assert_eq!(tests.len(), 1, "{body}: {finding}");
        assert_eq!(
            tests[0]["oracle"], "assert_eq!(over(q).await, e);",
            "{body}"
        );
        assert_eq!(tests[0]["relation_reason"], "direct_owner_call", "{body}");
    }
    Ok(())
}

#[test]
fn a_helper_future_the_test_does_not_await_on_the_spot_keeps_the_gap() -> Result<(), String> {
    for body in [
        "let _ = check(10, false);",
        "tokio::spawn(check(10, false));",
        "let _f = async { check(10, false).await; };",
        "check(11, true).await;\n        let _ = check(10, false);",
        "let f = check(10, false);\n        f.await;",
        "tokio::join!(check(10, false));",
    ] {
        let finding = predicate_finding(CHECK, body)?;
        assert_eq!(
            finding["classification"], "reachable_unrevealed",
            "{body}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_awaited_helper_that_defers_its_own_assertion_keeps_the_gap() -> Result<(), String> {
    for helper in [
        "async fn check(q: u32, e: bool) {\n        let _f = async move { assert_eq!(over(q).await, e) };\n    }",
        "async fn check(q: u32, e: bool) {\n        let _f = move || assert_eq!(q > 10, e);\n        let _ = over(q).await;\n    }",
    ] {
        let finding = predicate_finding(helper, "check(10, false).await;")?;
        assert_eq!(
            finding["classification"], "reachable_unrevealed",
            "{helper}: {finding}"
        );
    }
    Ok(())
}

#[test]
fn an_awaited_helper_earns_no_strong_credit_without_a_discriminating_read() -> Result<(), String> {
    // Each passes for both versions of `over`.
    for (helper, body) in [
        (CHECK, "check(50, true).await;"),
        (
            "async fn check(q: u32) {\n        assert!(over(q).await || true);\n    }",
            "check(10).await;",
        ),
        (
            "async fn check(q: u32, e: bool) {\n        let _ = over(q);\n        assert_eq!(e, false);\n    }",
            "check(10, false).await;",
        ),
    ] {
        let finding = predicate_finding(helper, body)?;
        assert_ne!(finding["classification"], "exposed", "{helper} {body}");
    }
    Ok(())
}
