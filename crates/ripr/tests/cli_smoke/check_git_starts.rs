//! Git processes one `ripr check` starts (#16632).
//!
//! On Windows a process start costs 150 ms and more, so the number of Git
//! processes sets the floor of every check there: a check of a two-file
//! crate spent 2.5 of its 2.6 seconds starting Git. On 31 December 2026 one
//! check of a small branch started 30, ten of them asking again what an
//! earlier one had answered: whether Git tracks the cache directory (five
//! times) and the status of ignored files (three times, each with a prefix
//! read and a filter listing).
//!
//! This counts the starts Git itself reports (`GIT_TRACE2_EVENT`), so a
//! launch through any path in the product is seen. It runs on every
//! platform: the count does not depend on what a start costs.
use super::{init_check_refusal_repo, run_command_with_env};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// Most Git processes for one check of the fixture. Measured 24 here on
/// 2026-12-31 (21 for the same fixture outside the test harness, 27 before
/// the repeats were shared). The margin is for a Git version that needs one
/// more probe, not for a new call per check: add one deliberately and raise
/// this with the reason.
const MOST_STARTS: usize = 26;

/// The run did real work: fewer starts than this means the trace is empty or
/// the check stopped early.
const FEWEST_STARTS: usize = 12;

struct Starts {
    all: usize,
    cache_directory_tracked: usize,
    ignored_status: usize,
}

/// Count `start` events, one JSON object per line. The arguments are matched
/// as text: the trace writes `argv` as an array of plain strings.
fn count(trace: &str) -> Starts {
    let starts = trace
        .lines()
        .filter(|line| line.contains("\"event\":\"start\""))
        .collect::<Vec<_>>();
    let with = |needle: &str| starts.iter().filter(|line| line.contains(needle)).count();
    Starts {
        all: starts.len(),
        cache_directory_tracked: with("\"ls-files\",\"-z\",\"--\",\".\"]"),
        ignored_status: with("\"--ignored=matching\""),
    }
}

fn judge(starts: &Starts) -> Result<(), String> {
    if starts.cache_directory_tracked != 1 {
        return Err(format!(
            "Git was asked {} times whether it tracks the cache directory, expected once per check",
            starts.cache_directory_tracked
        ));
    }
    // Two, not one: one read is made on a thread the shared answer does not
    // reach yet.
    if starts.ignored_status == 0 || starts.ignored_status > 2 {
        return Err(format!(
            "the ignored-file status was read {} times, expected 1 or 2 per check",
            starts.ignored_status
        ));
    }
    if starts.all < FEWEST_STARTS || starts.all > MOST_STARTS {
        return Err(format!(
            "one check started {} Git processes, expected {FEWEST_STARTS} to {MOST_STARTS}",
            starts.all
        ));
    }
    Ok(())
}

#[test]
fn one_check_asks_git_each_repeated_question_once() -> TestResult {
    let root = init_check_refusal_repo("check-git-starts", 2)?;
    let _cleanup = super::DeclaredHunkScratch(root.clone());
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"starts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    let trace = root.with_extension("trace2");
    let _ = std::fs::remove_file(&trace);
    let trace_path = trace.display().to_string();
    // The default cache directory, inside the work tree, is what makes the
    // check ask Git whether that directory is tracked.
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        &root,
        &["check", "--base", "HEAD~1", "--format", "json"],
        &[("GIT_TRACE2_EVENT", &trace_path)],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert!(report["findings"].is_array(), "the check produced a report");
    let text = std::fs::read_to_string(&trace)?;
    let _ = std::fs::remove_file(&trace);
    let starts = count(&text);
    eprintln!(
        "check-git-starts: {} Git processes, {} cache-directory asks, {} ignored-status reads",
        starts.all, starts.cache_directory_tracked, starts.ignored_status
    );
    judge(&starts)?;
    Ok(())
}

#[test]
fn a_repeated_question_or_a_new_start_per_check_is_over_the_limit() {
    let line = |args: &str| format!("{{\"event\":\"start\",\"argv\":[\"git\",{args}]}}\n");
    let cache = line("\"ls-files\",\"-z\",\"--\",\".\"");
    let status = line("\"status\",\"--ignored=matching\",\"--\",\".\"");
    let other = line("\"rev-parse\",\"HEAD\"");
    let run = |cache_asks: usize, status_reads: usize, others: usize| {
        let mut trace = cache.repeat(cache_asks);
        trace.push_str(&status.repeat(status_reads));
        trace.push_str(&other.repeat(others));
        // Events that are not starts are not counted.
        trace.push_str("{\"event\":\"exit\",\"code\":0}\n");
        judge(&count(&trace))
    };
    assert_eq!(run(1, 2, MOST_STARTS - 3), Ok(()));
    assert!(run(2, 2, 12).is_err_and(|error| error.contains("cache directory")));
    assert!(run(1, 3, 12).is_err_and(|error| error.contains("ignored-file status")));
    assert!(run(1, 2, MOST_STARTS - 2).is_err_and(|error| error.contains("Git processes")));
    assert!(run(1, 1, 2).is_err(), "an empty trace is not a pass");
    assert!(judge(&count("")).is_err());
}
