//! Per-change work guard on the commands an agent runs after `ripr check`.
//!
//! `parse_work_budget` and `check_work_budget` judge one `ripr check`. An
//! agent keeps going: it reruns check, asks `explain` and `context` about one
//! gap, then starts a repair, edits a test and runs `ripr continue`. Each of
//! those commands analyzes again, so a change that makes one of them reparse
//! per gap, re-classify per call or stop reusing the warm cache costs every
//! agent loop and is invisible to a check-only guard.
//!
//! Two subjects, each run as one fixed sequence on one worker with the opt-in
//! traces set:
//!
//! * the five-gap diff (`agent_output_budget::workspace`): cold check, warm
//!   check, `explain` and `context` for the first printed gap. Each step's
//!   real Rust parses are judged against a floor and a ceiling, and each
//!   single-gap step may not run more classifier calls or indexed reads than
//!   the whole cold check did.
//! * the committed repair-route workspace: `agent card`, `agent repair
//!   --phase before`, one added boundary test, and `ripr continue`. Each
//!   step's real Rust parses are judged.
//!
//! Measured 2026-12-08 on Linux x86_64 (dev profile), identical in three
//! fresh runs: diff steps 149, 133, 91 and 92 file parses (153, 137, 95 and
//! 96 syntax parses), 8 classifier calls and 1,114 indexed reads in each
//! step; repair steps 8, 2 and 10 file parses. Ceilings have about 25%
//! headroom, more on the single-digit repair counts; floors are about half,
//! so a counter that stops counting fails. A deliberate cost raises a bound in
//! the same change and says why; a deliberate saving lowers it. Run with
//! `--nocapture` to print the `agent-loop-work-budget` lines.
//!
//! Not covered: wall time, time inside one parse, TypeScript and Python
//! agent loops, MCP and LSP sessions, and large repositories (nightly lanes).
use super::check_work_budget::{Row, rows_from_stderr};
use super::parse_work_budget::{Bound, FIELDS, counts_from_stderr, judge};
use super::run_command_with_env;
use std::path::Path;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// One step's observed work: parse counts in [`FIELDS`] order and the
/// classifier's probe-read rows.
#[derive(Debug)]
struct Work {
    counts: [u64; 5],
    rows: Vec<Row>,
}

impl Work {
    fn reads(&self) -> u64 {
        self.rows.iter().map(|row| row.reads).sum()
    }
}

/// Runs one step with both traces on one worker and reads its work. A
/// failed command, or a missing count, is an error rather than a zero.
fn step(project: &Path, args: &[&str]) -> TestResult<(String, String, Work)> {
    // The workspace's own default cache location, named explicitly: an
    // inherited RIPR_CACHE_DIR shared across tests would make the cold steps
    // warm. It stays under the ignored `target/`, so the repair fixture's
    // tree stays clean, and is the same for every step of one subject.
    let cache_dir = project.join("target/ripr/cache").display().to_string();
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        project,
        args,
        &[
            (super::parse_work_budget::TRACE_ENV, "1"),
            (super::check_work_budget::TRACE_ENV, "1"),
            ("RAYON_NUM_THREADS", "1"),
            ("RIPR_CACHE_DIR", &cache_dir),
        ],
    )?;
    let stdout = String::from_utf8(output.stdout)?;
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "ripr {args:?}: {stderr}");
    let work = Work {
        counts: counts_from_stderr(&stderr)?,
        rows: rows_from_stderr(&stderr)?,
    };
    Ok((stdout, stderr, work))
}

fn rust_bounds(file: (u64, u64), syntax: (u64, u64)) -> [Bound; 2] {
    [
        ("rust_file_parses", file.0, file.1),
        ("rust_syntax_parses", syntax.0, syntax.1),
    ]
}

/// Measured 149 / 153: the same subject `parse_work_budget` judges.
const COLD_CHECK: ((u64, u64), (u64, u64)) = ((75, 186), (75, 191));
/// Measured 133 / 137. The warm cache saves parses; a step that stops reusing
/// it climbs back to the cold count and is also caught by the relation test.
const WARM_CHECK: ((u64, u64), (u64, u64)) = ((67, 166), (67, 171));
/// Measured 91 / 95.
const EXPLAIN: ((u64, u64), (u64, u64)) = ((46, 114), (46, 119));
/// Measured 92 / 96.
const CONTEXT: ((u64, u64), (u64, u64)) = ((46, 115), (46, 120));
/// Measured 8 / 8.
const AGENT_CARD: ((u64, u64), (u64, u64)) = ((4, 12), (4, 12));
/// Measured 2 / 2. A per-seam or per-test reparse multiplies it.
const REPAIR_BEFORE: ((u64, u64), (u64, u64)) = ((1, 4), (1, 4));
/// Measured 9 / 9 on a dirty dev build, where `agent card`'s cache cannot
/// serve this process. Used only then, so a clean build keeps the tight bound.
const REPAIR_BEFORE_COLD: ((u64, u64), (u64, u64)) = ((4, 12), (4, 12));
/// Measured 10 / 10 on swarm main before the public history join. The joined
/// tree measures 18 / 18 (2026-12-12): its compact prefill evaluates the
/// seams a second time on another thread, and that pass re-parses each
/// related test body once because the parse memo is per thread. The ceiling
/// follows the joined measurement; removing the second parse is tracked in
/// the join's follow-up issue.
const CONTINUE: ((u64, u64), (u64, u64)) = ((5, 22), (5, 22));

/// The verdict for one single-gap step against the full cold check: it may
/// not run more classifier calls or more indexed reads, and every call it
/// runs must complete. The only place this relation is applied.
fn judge_against_check(label: &str, check: &Work, work: &Work) -> Result<(), String> {
    if work.rows.iter().any(|row| !row.complete) {
        return Err(format!("{label}: a classifier call did not complete"));
    }
    if work.rows.len() > check.rows.len() {
        return Err(format!(
            "{label} ran {} classifier calls for one gap, more than the {} the whole check ran",
            work.rows.len(),
            check.rows.len()
        ));
    }
    if work.reads() > check.reads() {
        return Err(format!(
            "{label} made {} indexed reads for one gap, more than the {} the whole check made",
            work.reads(),
            check.reads()
        ));
    }
    Ok(())
}

fn report(label: &str, work: &Work) {
    eprintln!(
        "agent-loop-work-budget {label}: {:?} for {FIELDS:?}; {} classifier calls, {} reads",
        work.counts,
        work.rows.len(),
        work.reads()
    );
}

/// Whether this build's persisted cache can serve a later process. A dirty or
/// commit-less dev build gives every process its own cache identity, so no
/// step after the first is warm; `ripr --version` names that state.
fn version_line_reuses_cache(version: &str) -> bool {
    let version = version.trim();
    version.ends_with(')') && !version.ends_with("-dirty)")
}

fn build_reuses_cache() -> TestResult<bool> {
    let output = super::run_command(env!("CARGO_BIN_EXE_ripr"), None, &["--version"])?;
    assert!(output.status.success(), "ripr --version failed");
    Ok(version_line_reuses_cache(&String::from_utf8(
        output.stdout,
    )?))
}

/// The id of the first gap row `--format agent` prints.
fn first_gap_id(agent: &str) -> Result<String, String> {
    agent
        .lines()
        .filter(|line| !line.starts_with('#'))
        .find_map(|line| line.split('|').find_map(|field| field.strip_prefix("id=")))
        .map(str::to_string)
        .ok_or_else(|| format!("check printed no gap id:\n{agent}"))
}

#[test]
fn diff_agent_loop_stays_inside_its_work_budget() -> TestResult {
    let (project, _cleanup) = super::agent_output_budget::workspace("agent-loop-work-budget-diff")?;
    let check = [
        "check",
        "--quiet",
        "--diff",
        "change.diff",
        "--format",
        "agent",
    ];
    let (_, _, cold) = step(&project, &check)?;
    report("cold check", &cold);
    let (agent, _, warm) = step(&project, &check)?;
    report("warm check", &warm);
    let id = first_gap_id(&agent)?;
    let (_, _, explain) = step(
        &project,
        &[
            "explain",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--format",
            "agent",
            &id,
        ],
    )?;
    report("explain", &explain);
    let (context_text, _, context) = step(
        &project,
        &[
            "context",
            "--root",
            ".",
            "--diff",
            "change.diff",
            "--at",
            &id,
        ],
    )?;
    report("context", &context);
    assert!(
        !context_text.trim().is_empty(),
        "context printed nothing for {id}"
    );

    if cold.rows.is_empty() {
        return Err("the cold check reported no classifier calls; the trace is off".into());
    }
    // Without cross-process reuse the warm check is a second cold check:
    // judge it against the cold bounds and say so.
    let warm_bounds = if build_reuses_cache()? {
        WARM_CHECK
    } else {
        eprintln!("agent-loop-work-budget: dirty build, warm check judged as cold");
        COLD_CHECK
    };
    let steps = [
        ("cold check", &cold, COLD_CHECK),
        ("warm check", &warm, warm_bounds),
        ("explain", &explain, EXPLAIN),
        ("context", &context, CONTEXT),
    ];
    for (label, work, (file, syntax)) in steps {
        judge(label, work.counts, &rust_bounds(file, syntax))?;
    }
    for (label, work) in [
        ("warm check", &warm),
        ("explain", &explain),
        ("context", &context),
    ] {
        judge_against_check(label, &cold, work)?;
    }
    if warm.counts[0] > cold.counts[0] {
        return Err(format!(
            "warm check parsed {} files, more than the cold check's {}; the cache is not reused",
            warm.counts[0], cold.counts[0]
        )
        .into());
    }
    Ok(())
}

#[test]
fn repair_agent_loop_stays_inside_its_work_budget() -> TestResult {
    let root = super::repair_route_workspace("agent-loop-work-budget-repair")?;
    let seam = super::REPAIR_ROUTE_SEAM;
    let (_, _, card) = step(&root, &["agent", "card", "--root", ".", "--seam-id", seam])?;
    report("agent card", &card);
    let (_, before_stderr, before) = step(
        &root,
        &[
            "agent",
            "repair",
            "--json",
            "--root",
            ".",
            "--seam-id",
            seam,
            "--phase",
            "before",
        ],
    )?;
    report("agent repair before", &before);
    let attempt = before_stderr
        .lines()
        .filter_map(|line| line.strip_prefix("ripr: attempt next command: "))
        .find_map(|command| command.split_once("--attempt "))
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_string)
        .ok_or_else(|| format!("before phase printed no attempt:\n{before_stderr}"))?;
    let tests = root.join("tests/pricing.rs");
    let mut text = std::fs::read_to_string(&tests)?;
    text.push_str(
        "\n#[test]\nfn at_threshold_discounts() {\n    assert_eq!(discounted_total(100, 100), 90);\n}\n",
    );
    std::fs::write(&tests, text)?;
    let (result, _, after) = step(&root, &["continue", "--root", ".", "--attempt", &attempt])?;
    report("continue", &after);
    // The subject's premise: the loop closed the gap it started on.
    assert!(
        result.contains("improved"),
        "continue did not record an improvement:\n{result}"
    );

    let before_bounds = if build_reuses_cache()? {
        REPAIR_BEFORE
    } else {
        eprintln!("agent-loop-work-budget: dirty build, repair before judged as cold");
        REPAIR_BEFORE_COLD
    };
    let steps = [
        ("agent card", &card, AGENT_CARD),
        ("agent repair before", &before, before_bounds),
        ("continue", &after, CONTINUE),
    ];
    for (label, work, (file, syntax)) in steps {
        judge(label, work.counts, &rust_bounds(file, syntax))?;
    }
    Ok(())
}

#[test]
fn single_gap_steps_may_not_outwork_the_whole_check() -> Result<(), String> {
    let work = |calls: usize, reads: u64, complete: bool| Work {
        counts: [0; 5],
        rows: (0..calls)
            .map(|_| Row {
                reads: reads / calls.max(1) as u64,
                complete,
            })
            .collect(),
    };
    let check = work(8, 1_112, true);
    assert_eq!(
        judge_against_check("s", &check, &work(8, 1_112, true)),
        Ok(())
    );
    assert_eq!(
        judge_against_check("s", &check, &work(1, 139, true)),
        Ok(())
    );
    let failures = [
        (work(9, 1_112, true), "ran 9 classifier calls"),
        (work(8, 1_120, true), "made 1120 indexed reads"),
        (work(2, 100, false), "did not complete"),
    ];
    for (step, expected) in failures {
        match judge_against_check("s", &check, &step) {
            Ok(()) => return Err(format!("{step:?} passed, expected `{expected}`")),
            Err(reason) => assert!(reason.contains(expected), "{reason}"),
        }
    }
    Ok(())
}

#[test]
fn only_a_clean_commit_build_counts_as_reusing_the_cache() {
    assert!(version_line_reuses_cache("ripr 0.11.0 (d9cf4d51)\n"));
    assert!(!version_line_reuses_cache("ripr 0.11.0 (d9cf4d51-dirty)\n"));
    assert!(!version_line_reuses_cache("ripr 0.11.0\n"));
}

#[test]
fn first_gap_id_reads_the_first_row_and_refuses_a_report_without_one() {
    let agent = "#ripr agent static-advisory findings=8 gaps=3\n\
weakly_exposed|src/lib.rs:1|age >= 18|missing=age == 18|test=t1|id=probe:a\n\
stages=reach:yes\n\
weakly_exposed|src/lib.rs:3|total >= 100|test=t2|id=probe:b\n";
    assert_eq!(first_gap_id(agent), Ok("probe:a".to_string()));
    for report in ["#ripr agent id=probe:header\n", ""] {
        let refusal = first_gap_id(report).err().unwrap_or_default();
        assert!(refusal.contains("no gap id"), "{report:?}: {refusal}");
    }
}
