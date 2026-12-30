//! Work of one check on a file with a large test module (#15185, #21393).
//!
//! A one-line change beside thousands of tests in one `#[cfg(test)]` module
//! once took minutes, because a pass over the whole file ran once per test. A
//! time limit saw that only when the runner was idle, and it failed queue runs
//! for changes that had nothing to do with it when the runner was busy. This
//! counts the bytes of Rust text the run reads instead: twice the tests should
//! read about twice the bytes, and a whole-file pass per test reads four times
//! as many.
//!
//! What counts as reading is in `analysis/work_counts.rs`
//! (`rust_text_bytes_read`): parses, the comment and string mask and the
//! name-scope walks of a file. Another kind of whole-file pass per test is not
//! seen here.
use super::parse_work_budget::{TRACE_ENV, work_count};
use super::{DeclaredHunkScratch, run_command_with_env, unique_external_workspace};
use std::fs;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Tests in the smaller file; the larger one has twice as many.
const TESTS: usize = 300;

/// Most bytes read at twice the tests, in percent of the smaller run.
/// Measured 205. A pass over the file per test makes it about 360.
const GROWTH_CEILING_PERCENT: u64 = 250;

/// Bytes read per byte of source at [`TESTS`] tests, at least and at most.
/// Measured 255. The floor only notices a counter that stopped counting, so a
/// change that reads less text never meets it. The ceiling notices a per-test
/// pass that is already there at both sizes.
const PASSES: (u64, u64) = (8, 384);

struct Work {
    source_bytes: u64,
    bytes_read: u64,
}

fn check(tests: usize) -> TestResult<Work> {
    let project = unique_external_workspace("large-test-file-work")?;
    let _cleanup = DeclaredHunkScratch(project.clone());
    let mut source = String::from(
        "pub fn price(amount: u64, years: u32) -> u64 {\n    if years > 3 { amount - 10 } else { amount }\n}\n\n#[cfg(test)]\nmod t {\n    use super::*;\n",
    );
    for at in 0..tests {
        source.push_str(&format!(
            "    #[test]\n    fn t{at}() {{\n        assert_eq!(price({at}, 1), {at});\n    }}\n"
        ));
    }
    source.push_str("}\n");
    fs::create_dir_all(project.join("src"))?;
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname = \"fx\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fs::write(project.join("src/lib.rs"), &source)?;
    fs::write(
        project.join("change.diff"),
        "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -2,1 +2,1 @@\n-    if years > 2 { amount - 10 } else { amount }\n+    if years > 3 { amount - 10 } else { amount }\n",
    )?;
    let cache = project.join("cache").display().to_string();
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &project,
        &["check", "--diff", "change.diff", "--format", "json"],
        &[
            (TRACE_ENV, "1"),
            ("RAYON_NUM_THREADS", "1"),
            ("RIPR_CACHE_DIR", &cache),
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{tests} tests: {stderr}");
    // The run did the work it is judged for: the changed line is reported with
    // every test of the module.
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let related = report["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|finding| finding["probe"]["line"].as_u64() == Some(2))
        .find_map(|finding| finding["related_tests_total"].as_u64());
    assert_eq!(
        related,
        Some(u64::try_from(tests)?),
        "tests related to the changed line"
    );
    Ok(Work {
        source_bytes: u64::try_from(source.len())?,
        bytes_read: work_count(&stderr, "rust_text_bytes_read")?,
    })
}

fn judge(small: &Work, large: &Work) -> Result<(), String> {
    let growth = large.bytes_read * 100 / small.bytes_read.max(1);
    if growth > GROWTH_CEILING_PERCENT {
        return Err(format!(
            "twice the tests read {growth}% of the bytes ({} to {}), over {GROWTH_CEILING_PERCENT}%; \
             a pass over the whole file probably runs once per test",
            small.bytes_read, large.bytes_read
        ));
    }
    let passes = small.bytes_read / small.source_bytes.max(1);
    let (floor, ceiling) = PASSES;
    if passes < floor || passes > ceiling {
        return Err(format!(
            "{TESTS} tests: {passes} bytes read per byte of source, expected {floor} to {ceiling}"
        ));
    }
    Ok(())
}

#[test]
fn twice_the_tests_in_one_file_read_about_twice_the_text() -> TestResult {
    let small = check(TESTS)?;
    let large = check(2 * TESTS)?;
    eprintln!(
        "large-test-file-work: {} bytes read for {} of source, {} for {}",
        small.bytes_read, small.source_bytes, large.bytes_read, large.source_bytes
    );
    judge(&small, &large)?;
    Ok(())
}

#[test]
fn a_whole_file_pass_per_test_is_over_the_limit() {
    let source_bytes = 50_000;
    let bytes_read = source_bytes * PASSES.0;
    let small = Work {
        source_bytes,
        bytes_read,
    };
    let grown = |percent: u64| Work {
        source_bytes: 2 * source_bytes,
        bytes_read: bytes_read * percent / 100,
    };
    assert_eq!(judge(&small, &grown(200)), Ok(()));
    assert!(judge(&small, &grown(400)).is_err_and(|error| error.contains("once per test")));
    let uncounted = Work {
        source_bytes,
        bytes_read: 0,
    };
    assert!(judge(&uncounted, &uncounted).is_err());
}
