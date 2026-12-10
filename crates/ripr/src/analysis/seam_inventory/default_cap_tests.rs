use super::*;
use crate::analysis::resource_cost::record_latency_phases;
use std::error::Error;
use std::fmt::Write;
use std::fs;

fn check_default_cap(
    total: usize,
    retained: usize,
    expected_limit: Option<SeamLimitInfo>,
) -> Result<(), Box<dyn Error>> {
    // Respect an outer test runner's environment. Isolate just this case if
    // it supplied a cap or a shared cache directory.
    if std::env::var_os(REPO_EXPOSURE_SEAM_LIMIT_ENV).is_some()
        || std::env::var_os("RIPR_CACHE_DIR").is_some()
    {
        let thread = std::thread::current();
        let selector = thread.name().ok_or("missing libtest case name")?;
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", selector, "--test-threads=1"])
            .env_remove(REPO_EXPOSURE_SEAM_LIMIT_ENV)
            .env_remove("RIPR_CACHE_DIR")
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed; 0 failed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }
    let _cap_guard = hold_seam_limit_mutators();
    assert_eq!(
        repo_exposure_seam_limit()?,
        Some((10_000, SeamLimitSource::Default))
    );
    let workspace = tempfile::tempdir()?;
    let root = workspace.path();
    fs::create_dir(root.join("src"))?;
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname=\"boundary\"\nversion=\"0.1.0\"\nedition=\"2024\"\n[workspace]\n",
    )?;
    fs::write(root.join("ripr.toml"), "")?;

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

    // A dirty dev build deliberately isolates cache identity per process.
    // Exercise the on-disk classified inventory twice within the same build.
    for (load, finish) in [("miss", "computed"), ("hit", "cache_hit")] {
        let (result, phases) = record_latency_phases(|| {
            inventory_classified_seams_at_with_config(root, &RiprConfig::default())
        });
        let (seams, limit) = result?;
        for (phase, status) in [("cache_load", load), ("total", finish)] {
            assert!(
                phases
                    .iter()
                    .any(|p| p.phase == phase && p.status == status),
                "expected {phase}/{status} for {total} seams: {phases:?}"
            );
        }
        assert_eq!(seams.len(), retained, "{total} seams, {load}");
        assert_eq!(limit, expected_limit, "{total} seams, {load}");
    }
    Ok(())
}

#[test]
fn below_default_cap_is_complete_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(9_999, 9_999, None)
}

#[test]
fn at_default_cap_is_complete_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(10_000, 10_000, None)
}

#[test]
fn above_default_cap_is_bounded_cold_and_warm() -> Result<(), Box<dyn Error>> {
    check_default_cap(
        10_001,
        10_000,
        Some(SeamLimitInfo {
            analyzed: 10_000,
            total: 10_001,
            source: SeamLimitSource::Default,
        }),
    )
}
