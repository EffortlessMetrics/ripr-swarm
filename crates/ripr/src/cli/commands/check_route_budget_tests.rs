use crate::analysis::cancellation::{
    AnalysisAbortKind, AnalysisCancellationToken, current_abort_kind, with_token,
};
use std::cell::RefCell;
use std::time::Duration;

struct Probe {
    elapsed: Duration,
    entries: Vec<Option<AnalysisAbortKind>>,
}

thread_local! {
    static PROBE: RefCell<Option<Probe>> = const { RefCell::new(None) };
}

// Substitute only elapsed time. The real CLI calculation and budget wrapper
// must install the token; the observer never cancels it or makes a route.
pub(super) fn elapsed(actual: Duration) -> Duration {
    PROBE.with(|probe| {
        probe
            .borrow()
            .as_ref()
            .map_or(actual, |probe| probe.elapsed)
    })
}

pub(super) fn observe_lookup_entry() {
    PROBE.with(|probe| {
        if let Some(probe) = probe.borrow_mut().as_mut() {
            probe.entries.push(current_abort_kind());
        }
    });
}

struct ResetProbe(Option<Probe>);

impl Drop for ResetProbe {
    fn drop(&mut self) {
        PROBE.with(|probe| *probe.borrow_mut() = self.0.take());
    }
}

fn with_elapsed<T>(
    elapsed: Duration,
    work: impl FnOnce() -> T,
) -> (T, Vec<Option<AnalysisAbortKind>>) {
    let _reset = ResetProbe(PROBE.with(|probe| {
        probe.replace(Some(Probe {
            elapsed,
            entries: Vec::new(),
        }))
    }));
    let result = work();
    let entries = PROBE.with(|probe| {
        probe
            .borrow_mut()
            .as_mut()
            .map(|probe| std::mem::take(&mut probe.entries))
            .unwrap_or_default()
    });
    (result, entries)
}

/// #16613: exercise the real CLI call site without waiting for analysis
/// to consume a wall-clock budget. Replacing `run_routes_within` there
/// with a direct closure call leaves the spent case's token uncancelled.
#[test]
fn check_route_lookup_uses_the_remaining_budget() -> Result<(), String> {
    let workspace = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = workspace.path();
    std::fs::create_dir(root.join("src")).map_err(|error| error.to_string())?;
    let mut source =
        String::from("pub fn price(amount: u64, years: u32) -> u64 {\n    match amount {\n");
    for arm in 0..8 {
        source.push_str(&format!("        {arm} => {},\n", arm + 2));
    }
    source.push_str("        _ => years as u64,\n    }\n}\n\n#[cfg(test)]\nmod tests {\n    use super::*;\n    #[test]\n    fn discounts() {\n        assert_eq!(price(3, 0), 5);\n    }\n}\n");
    if source.lines().nth(9) != Some("        7 => 9,") {
        return Err("fixture must change arm 7 on line 10".to_string());
    }
    for (name, contents) in [
        (
            "Cargo.toml",
            "[package]\nname = \"route-budget-subject\"\nversion = \"0.0.0\"\nedition = \"2024\"\n\n[workspace]\n",
        ),
        ("src/lib.rs", source.as_str()),
        ("ripr.toml", "[languages]\nenabled = [\"rust\"]\n"),
        (
            "change.diff",
            "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -10,1 +10,1 @@\n-        7 => 8,\n+        7 => 9,\n",
        ),
    ] {
        std::fs::write(root.join(name), contents)
            .map_err(|error| format!("write {name}: {error}"))?;
    }
    for (label, timeout, elapsed, expected) in [
        ("unexpired", "25", Duration::ZERO, None),
        (
            "spent",
            "25",
            Duration::from_secs(25),
            Some(AnalysisAbortKind::DeadlineExceeded),
        ),
        ("disabled", "0", Duration::from_secs(25), None),
    ] {
        let artifact = root.join(format!("{label}.json"));
        let argv = vec![
            "ripr".to_string(),
            "check".to_string(),
            "--quiet".to_string(),
            "--mode".to_string(),
            "ready".to_string(),
            "--root".to_string(),
            root.display().to_string(),
            "--diff".to_string(),
            root.join("change.diff").display().to_string(),
            "--timeout".to_string(),
            timeout.to_string(),
            "--write-artifact".to_string(),
            artifact.display().to_string(),
        ];
        let caller = AnalysisCancellationToken::new();
        let (result, entries) =
            with_elapsed(elapsed, || with_token(&caller, || crate::cli::run(argv)));
        result.map_err(|error| format!("{label}: check refused fixture: {error}"))?;
        assert_eq!(entries, vec![expected], "{label}: actual CLI route entry");
        assert_eq!(
            caller.abort_kind(),
            None,
            "{label}: caller must remain usable"
        );
        assert!(caller.checkpoint().is_ok(), "{label}: caller checkpoint");
        let bytes = std::fs::read(&artifact).map_err(|error| error.to_string())?;
        let report: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        let findings = report["findings"].as_array().ok_or("missing findings")?;
        assert!(
            findings
                .iter()
                .any(|finding| { finding["probe"]["location"]["line"].as_u64() == Some(10) }),
            "{label}: changed arm must still be reported"
        );
    }
    Ok(())
}
