use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};
use std::error::Error;
use std::fmt::Write;
use std::fs;
use std::process::Command;

#[derive(Deserialize)]
struct Exposure {
    // Count the published records without retaining their evidence payloads.
    seams: Vec<IgnoredAny>,
    #[serde(flatten)]
    report: Value,
}

fn check_default_cap(total: usize, analyzed: usize, bounded: bool) -> Result<(), Box<dyn Error>> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"boundary\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[workspace]\n",
    )?;
    fs::write(root.join("ripr.toml"), "")?;
    let cache = tempfile::tempdir()?;

    // Each predicate has a boundary seam and a return seam. A plain
    // identity function adds just a return seam for the odd-sized corpora.
    let predicates = total / 2;
    let mut library = String::new();
    for (batch, first) in (0..predicates).step_by(50).enumerate() {
        writeln!(library, "mod batch{batch};")?;
        let mut source = String::new();
        for i in first..(first + 50).min(predicates) {
            writeln!(source, "pub fn pred{i}(x: i32) -> bool {{ x >= 0 }}")?;
        }
        fs::write(root.join(format!("src/batch{batch}.rs")), source)?;
    }
    if !total.is_multiple_of(2) {
        library.push_str("pub fn identity(x: i32) -> i32 { x }\n");
    }
    fs::write(root.join("src/lib.rs"), library)?;

    for (load, finish) in [("miss", "computed"), ("hit", "cache_hit")] {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(["check", "--root"])
            .arg(root)
            .args(["--format", "repo-exposure-json"])
            .env_remove("RIPR_REPO_EXPOSURE_SEAM_LIMIT")
            .env("RIPR_CACHE_DIR", cache.path())
            .env("RIPR_REPO_EXPOSURE_LATENCY_TRACE", "1")
            .output()?;
        let trace = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{trace}");
        for (phase, status) in [("cache_load", load), ("total", finish)] {
            let prefix = format!("ripr_repo_exposure_latency phase={phase} status={status} ");
            assert!(
                trace.lines().any(|line| line.starts_with(&prefix)),
                "expected {prefix} for {total} seams: {trace}"
            );
        }
        let Exposure { seams, report } = serde_json::from_slice(&output.stdout)?;
        assert_eq!(seams.len(), analyzed, "{total} seams, {load}");
        assert_eq!(
            report["metrics"]["seams_total"], analyzed,
            "{total} seams, {load}"
        );
        if bounded {
            assert_eq!(report["run_status"], "seam_limit_applied");
            let limits = report["limitations"]
                .as_array()
                .ok_or("missing limitations array")?;
            assert_eq!(limits.len(), 1);
            let limit = &limits[0];
            assert_eq!(limit["category"], "repo_seam_limit_applied");
            assert_eq!(limit["limit_source"], "default");
            assert_eq!(limit["seams_analyzed"], json!(analyzed));
            assert_eq!(limit["seams_total"], json!(total));
        } else {
            assert_eq!(report["run_status"], "complete");
            assert!(report.get("limitations").is_none(), "{total} seams, {load}");
        }
    }
    Ok(())
}

#[test]
fn below_default_cap_is_complete_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(9_999, 9_999, false)
}

#[test]
fn at_default_cap_is_complete_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(10_000, 10_000, false)
}

#[test]
fn above_default_cap_is_bounded_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(10_001, 10_000, true)
}
