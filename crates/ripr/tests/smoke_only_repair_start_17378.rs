//! #17378: a smoke-only `assert!(discount(500, 100).is_some())` on an
//! `Option` boundary made guided repair refuse with "cannot tell whether the
//! changed value reaches a result a test can check", while `ripr check` read
//! the same predicate as `propagate: yes` and named the boundary discriminator.
//!
//! A probe method applied directly to the owner's own call result now counts
//! as propagation for a predicate that selects the owner's tail value, so the
//! repair starts. A predicate in a statement `if` whose result never reaches
//! the return keeps the refusal.
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "common/mod.rs"]
mod common;

const PROBE: &str = "probe:src_lib.rs:predicate:19172ed3";

const TAIL_IF: &str = "pub fn discount(amount: u32, threshold: u32) -> Option<u32> {\n    if amount > threshold { Some(amount / 10) } else { None }\n}\n";

const STATEMENT_IF: &str = "pub fn discount(amount: u32, threshold: u32) -> Option<u32> {\n    let mut flag = false;\n    if amount > threshold { flag = true; }\n    let _ = flag;\n    Some(amount / 10)\n}\n";

const SMOKE: &str =
    "#[test]\nfn big_orders_get_discount() { assert!(pricing::discount(500, 100).is_some()); }\n";

/// The test reaches the owner through a discarded call, then smoke-checks a
/// same-named rival in another module: the probe reads the rival's result.
const RIVAL_SMOKE: &str = "mod rival {\n    pub fn discount(amount: u32, _threshold: u32) -> Option<u32> { Some(amount) }\n}\n#[test]\nfn big_orders_get_discount() {\n    let _ = pricing::discount(1, 2);\n    assert!(rival::discount(500, 100).is_some());\n}\n";

/// The same shape with a test-local `fn discount` called bare.
const LOCAL_SMOKE: &str = "fn discount(amount: u32, _threshold: u32) -> Option<u32> { Some(amount) }\n#[test]\nfn big_orders_get_discount() {\n    let _ = pricing::discount(1, 2);\n    assert!(discount(500, 100).is_some());\n}\n";

const EXACT: &str = "#[test]\nfn big_orders_get_discount() { assert_eq!(pricing::discount(500, 100), Some(50)); }\n";

struct Scratch(PathBuf);

impl Scratch {
    /// A crate whose base commit holds `base`, then a commit turning `>`
    /// into `>=`, with `test` as its only test.
    fn create(base: &str, test: &str) -> Result<Self, String> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "ripr-smoke-only-repair-{}-{}",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        let scratch = Self(root);
        let root = &scratch.0;
        let git = |args: &[&str]| {
            common::fixture_git::fixture_git_ok(root, args)
                .map_err(|error| format!("fixture git {args:?}: {error}"))
        };
        let commit = |message: &str| {
            git(&[
                "-c",
                "user.name=ripr",
                "-c",
                "user.email=ripr@example.invalid",
                "commit",
                "-q",
                "-am",
                message,
            ])
        };
        // CI sets TMPDIR inside the checkout; its own repository keeps the
        // scratch an exact Git top-level (#10683).
        git(&["init", "-q"])?;
        let write = |path: &str, text: &str| {
            std::fs::write(root.join(path), text).map_err(|error| error.to_string())
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )?;
        write(".gitignore", "/target/\n")?;
        write("src/lib.rs", base)?;
        write("tests/pricing.rs", test)?;
        git(&["add", "-A"])?;
        commit("base")?;
        write(
            "src/lib.rs",
            &base.replace("amount > threshold", "amount >= threshold"),
        )?;
        commit("change")?;
        Ok(scratch)
    }

    /// `ripr repair <PROBE> --json`: the started attempt id, or the refusal
    /// code.
    fn repair(&self) -> Result<Result<String, String>, String> {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["repair", PROBE, "--root"])
            .arg(&self.0)
            .arg("--json")
            .output()
            .map_err(|error| format!("ripr repair: {error}"))?;
        let document: Value = serde_json::from_slice(&output.stdout).map_err(|error| {
            format!(
                "instrument: stdout is not JSON ({error}): {}",
                String::from_utf8_lossy(&output.stderr)
            )
        })?;
        if let Some(code) = document.pointer("/error/code").and_then(Value::as_str) {
            return Ok(Err(code.to_string()));
        }
        document
            .pointer("/repair_attempt/attempt_id")
            .and_then(Value::as_str)
            .map(|id| Ok(id.to_string()))
            .ok_or_else(|| format!("instrument: neither attempt nor refusal: {document}"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_smoke_only_is_some_test_on_a_tail_if_boundary_starts_a_repair() -> Result<(), String> {
    let started = Scratch::create(TAIL_IF, SMOKE)?.repair()?;
    assert!(
        started
            .as_ref()
            .is_ok_and(|id| id.starts_with("repair-attempt-")),
        "{started:?}"
    );
    Ok(())
}

#[test]
fn an_exact_test_on_the_same_boundary_still_starts_a_repair() -> Result<(), String> {
    let started = Scratch::create(TAIL_IF, EXACT)?.repair()?;
    assert!(started.is_ok(), "{started:?}");
    Ok(())
}

#[test]
fn a_predicate_whose_result_never_reaches_the_return_keeps_the_refusal() -> Result<(), String> {
    let refused = Scratch::create(STATEMENT_IF, SMOKE)?.repair()?;
    assert_eq!(refused, Err("seam_not_repair_eligible".to_string()));
    Ok(())
}

#[test]
fn a_smoke_check_on_a_same_named_rival_keeps_the_refusal() -> Result<(), String> {
    for test in [RIVAL_SMOKE, LOCAL_SMOKE] {
        let refused = Scratch::create(TAIL_IF, test)?.repair()?;
        assert_eq!(
            refused,
            Err("seam_not_repair_eligible".to_string()),
            "{test}"
        );
    }
    Ok(())
}
