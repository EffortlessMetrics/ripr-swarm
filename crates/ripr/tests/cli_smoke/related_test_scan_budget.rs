//! #23711: hold files, owner and probe fixed. Local reads may scale with the
//! tests, but no individual whole-set read site should grow with them.
use super::check_work_budget::TRACE_ENV;
use super::{DeclaredHunkScratch, run_command_with_env, unique_external_workspace};
use serde::Deserialize;
use std::{collections::BTreeMap, fs};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
struct Site {
    file: String,
    line: u32,
    column: u32,
}

#[derive(Deserialize)]
struct Tally {
    kind: String,
    site: Site,
    events: u64,
}

#[derive(Deserialize)]
struct Trace {
    probe_id: String,
    classification_returned: bool,
    interrupted: bool,
    observed_read_events: u64,
    dropped_site_events: u64,
    sites: Vec<Tally>,
}

type Counts = BTreeMap<Site, u64>;

fn counts(trace: Trace) -> Result<Counts> {
    if !trace.classification_returned || trace.interrupted || trace.dropped_site_events != 0 {
        return Err("incomplete classification or truncated site totals".into());
    }
    // Detailed subjects can be dropped independently of the site totals.
    let mut remaining = trace.observed_read_events;
    let mut scans = Counts::new();
    for tally in trace.sites {
        remaining = remaining
            .checked_sub(tally.events)
            .ok_or("excess site events")?;
        if tally.kind == "universe"
            && (tally.events == 0 || scans.insert(tally.site, tally.events).is_some())
        {
            return Err("empty or duplicate universe tally".into());
        }
    }
    if remaining != 0 || scans.is_empty() {
        return Err("missing site totals or no whole-set reads observed".into());
    }
    Ok(scans)
}

fn compare(small: &Counts, large: &Counts) -> Result {
    for (site, &after) in large {
        let before = small.get(site).copied().unwrap_or_default();
        if after > before {
            return Err(format!(
                "whole-set reads grew at {site:?}: {before} -> {after} (3 -> 12 related tests)"
            )
            .into());
        }
    }
    Ok(())
}

fn measure(n: usize) -> Result<(String, Counts)> {
    let root = unique_external_workspace("related-scan")?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    fs::create_dir_all(root.join("src"))?;
    fs::create_dir_all(root.join("tests"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"fx\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
    )?;
    fs::write(
        root.join("src/lib.rs"),
        "pub fn discount(age: u32) -> u32 {\n    if age >= 18 { 1 } else { 0 }\n}\n",
    )?;
    fs::write(
        root.join("change.diff"),
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2 +2 @@\n-    if age > 18 { 1 } else { 0 }\n+    if age >= 18 { 1 } else { 0 }\n",
    )?;
    let tests: String = (1..=n)
        .map(|i| format!("#[test] fn vote_{i:02}() {{ assert_eq!(fx::discount(30), 1); }}\n"))
        .collect();
    fs::write(root.join("tests/votes.rs"), tests)?;
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &root,
        &[
            "check",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "json",
        ],
        &[(TRACE_ENV, "1"), ("RAYON_NUM_THREADS", "1")],
    )?;
    let stderr = std::str::from_utf8(&output.stderr)?;
    assert!(output.status.success(), "ripr check: {stderr}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let [finding] = report["findings"]
        .as_array()
        .ok_or("missing findings")?
        .as_slice()
    else {
        return Err("expected one changed predicate".into());
    };
    assert_eq!(finding["probe"]["family"], "predicate");
    assert_eq!(finding["probe"]["expression"], "age >= 18");
    assert_eq!(finding["classification"], "weakly_exposed");
    assert_eq!(finding["related_tests_total"], n);
    let visible = finding["related_tests"].as_array().ok_or("missing tests")?;
    assert_eq!(visible.len(), n.min(8)); // JSON render cap
    for (i, test) in visible.iter().enumerate() {
        assert_eq!(test["name"], format!("vote_{:02}", i + 1));
        assert_eq!(test["relation_reason"], "direct_owner_call");
        assert_eq!(test["miss"], "missing_input");
    }
    let mut rows = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("ripr_probe_read_trace "));
    let trace: Trace = serde_json::from_str(rows.next().ok_or("missing probe trace")?)?;
    assert!(rows.next().is_none(), "unexpected extra probe");
    assert_eq!(finding["probe"]["id"], trace.probe_id);
    Ok((trace.probe_id.clone(), counts(trace)?))
}

#[test]
fn whole_set_reads_do_not_grow_per_related_test() -> Result {
    let (probe, small) = measure(3)?;
    let (same, large) = measure(12)?;
    assert_eq!(probe, same);
    compare(&small, &large)
}

#[test]
fn local_work_can_grow_but_one_scan_per_test_cannot_hide_behind_savings() -> Result {
    let sample = |n: u64, naive: bool| {
        let tally = |line, kind: &str, events| Tally {
            site: Site {
                file: "index.rs".into(),
                line,
                column: 1,
            },
            kind: kind.into(),
            events,
        };
        let scans = if naive { n } else { 1 };
        counts(Trace {
            probe_id: "predicate".into(),
            classification_returned: true,
            interrupted: false,
            observed_read_events: 20 + n,
            dropped_site_events: 0,
            sites: vec![
                tally(1, "file", n),
                tally(2, "universe", scans),
                tally(3, "universe", 20 - scans),
            ],
        })
    };
    compare(&sample(3, false)?, &sample(12, false)?)?;
    let error = compare(&sample(3, true)?, &sample(12, true)?)
        .err()
        .ok_or("one scan per test escaped")?;
    assert!(error.to_string().contains(": 3 -> 12 ("));
    Ok(())
}
