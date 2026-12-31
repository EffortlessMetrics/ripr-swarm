//! Work of one Python check as more lines of one file change (#20592).
//!
//! Between 25 and 30 December 2026 a repeat check of pandas went from 13.5 to
//! 23.7 seconds, because several new checks each ran a pass over the whole
//! file once per changed line. No guard saw it: the parse budget counts
//! parses, and a parse of a one-line snippet counts the same as a parse of the
//! file. A time limit would not have held either, since hosted runners vary.
//!
//! This counts the bytes of Python text the run reads instead. The same file
//! is checked with 10 and with 40 changed lines; each extra changed line
//! should read a few snippets, not the file again.
//!
//! What counts as reading is in `analysis/work_counts.rs`
//! (`python_text_bytes_read`): parses, the lex for strings that cross a line,
//! one scan for writes to the module namespace and the name walk of the
//! unrelated-patch reach. Another kind of whole-file pass per line is not
//! seen here.
use super::parse_work_budget::{TRACE_ENV, work_count};
use super::{DeclaredHunkScratch, run_command_with_env, unique_external_workspace};
use std::fs;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Functions in the source file, each with one test.
const FUNCTIONS: usize = 200;

/// Changed lines in the smaller and the larger run.
const CHANGED: (usize, usize) = (10, 40);

/// Most text one extra changed line may read, in percent of the source file.
/// Measured 405 on main 2a340bb6: four passes over the file per changed line.
/// Each new pass per line adds 100. With the open fixes of #20592 (#22534,
/// #22711, #22796, #22872) it is 5; lower this to 50 when they have landed.
const PER_LINE_CEILING_PERCENT: u64 = 450;

/// Bytes read per byte of source at the smaller size, at least and at most.
/// Measured 66 on main and about 28 with the open fixes. The floor only notices a
/// counter that stopped counting; the ceiling notices a pass per function or
/// per test that is already there at both sizes.
const PASSES: (u64, u64) = (4, 120);

struct Work {
    changed: u64,
    source_bytes: u64,
    bytes_read: u64,
}

fn source(changed: usize) -> String {
    (0..FUNCTIONS)
        .map(|at| {
            let op = if at < changed { ">=" } else { ">" };
            format!(
                "def over_{at}(value):\n    \"\"\"Whether value\n    passes limit {at}.\"\"\"\n    return value {op} {}\n\n\n",
                at + 10
            )
        })
        .collect()
}

fn check(changed: usize) -> TestResult<Work> {
    let project = unique_external_workspace("python-changed-lines-work")?;
    let _cleanup = DeclaredHunkScratch(project.clone());
    let (base, head) = (source(0), source(changed));
    let names = (0..FUNCTIONS)
        .map(|at| format!("over_{at}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut tests = format!("from shop.pricing import {names}\n\n\n");
    for at in 0..FUNCTIONS {
        tests.push_str(&format!(
            "def test_over_{at}():\n    assert over_{at}({})\n\n\n",
            at + 500
        ));
    }
    let lines = base.lines().count();
    let mut diff =
        format!("--- a/shop/pricing.py\n+++ b/shop/pricing.py\n@@ -1,{lines} +1,{lines} @@\n");
    for (old, new) in base.lines().zip(head.lines()) {
        if old == new {
            diff.push_str(&format!(" {old}\n"));
        } else {
            diff.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    fs::create_dir_all(project.join("shop"))?;
    fs::create_dir_all(project.join("tests"))?;
    fs::write(
        project.join("pyproject.toml"),
        "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
    )?;
    fs::write(project.join("shop/__init__.py"), "")?;
    fs::write(project.join("shop/pricing.py"), &head)?;
    fs::write(project.join("tests/test_pricing.py"), tests)?;
    fs::write(project.join("change.diff"), diff)?;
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
    assert!(output.status.success(), "{changed} changed lines: {stderr}");
    // The run did the work it is judged for: one finding per changed line.
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let findings = report["findings"].as_array().map_or(0, Vec::len);
    assert_eq!(findings, changed, "findings for {changed} changed lines");
    Ok(Work {
        changed: u64::try_from(changed)?,
        source_bytes: u64::try_from(head.len())?,
        bytes_read: work_count(&stderr, "python_text_bytes_read")?,
    })
}

/// Text read per extra changed line, in percent of the source file.
fn per_line_percent(small: &Work, large: &Work) -> u64 {
    let extra_lines = large.changed.saturating_sub(small.changed).max(1);
    let extra_bytes = large.bytes_read.saturating_sub(small.bytes_read);
    extra_bytes * 100 / extra_lines / small.source_bytes.max(1)
}

fn judge(small: &Work, large: &Work) -> Result<(), String> {
    let per_line = per_line_percent(small, large);
    if per_line > PER_LINE_CEILING_PERCENT {
        return Err(format!(
            "each extra changed line read {per_line}% of the file ({} bytes at {} lines, {} at {}), \
             over {PER_LINE_CEILING_PERCENT}%; a pass over the whole file probably runs once per \
             changed line",
            small.bytes_read, small.changed, large.bytes_read, large.changed
        ));
    }
    let passes = small.bytes_read / small.source_bytes.max(1);
    let (floor, ceiling) = PASSES;
    if passes < floor || passes > ceiling {
        return Err(format!(
            "{} changed lines: {passes} bytes read per byte of source, expected {floor} to {ceiling}",
            small.changed
        ));
    }
    Ok(())
}

#[test]
fn an_extra_changed_python_line_does_not_read_the_file_again() -> TestResult {
    let small = check(CHANGED.0)?;
    let large = check(CHANGED.1)?;
    eprintln!(
        "python-changed-lines-work: {} bytes read at {} changed lines, {} at {}, source {} bytes, \
         {}% of the file per extra line",
        small.bytes_read,
        small.changed,
        large.bytes_read,
        large.changed,
        small.source_bytes,
        per_line_percent(&small, &large)
    );
    judge(&small, &large)?;
    Ok(())
}

#[test]
fn one_more_whole_file_pass_per_changed_line_is_over_the_limit() {
    let source_bytes = 18_000;
    let work = |changed: u64, passes_per_line_percent: u64| Work {
        changed,
        source_bytes,
        bytes_read: source_bytes * PASSES.0
            + changed * source_bytes * passes_per_line_percent / 100,
    };
    let at = PER_LINE_CEILING_PERCENT;
    assert_eq!(judge(&work(10, at), &work(40, at)), Ok(()));
    assert!(
        judge(&work(10, at + 100), &work(40, at + 100))
            .is_err_and(|error| error.contains("once per changed line"))
    );
    let uncounted = Work {
        changed: 10,
        source_bytes,
        bytes_read: 0,
    };
    assert!(judge(&uncounted, &uncounted).is_err());
}
