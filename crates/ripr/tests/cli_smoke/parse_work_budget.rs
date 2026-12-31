//! Per-change guard on parse work (#17484).
//!
//! `check_work_budget` counts the Rust classifier's indexed reads, but not
//! parsing, and no other language. The worst recent slowdowns were parse
//! explosions: a zod check started 23,669 TypeScript parse workers (#10925)
//! and a cargo warm check ran 2,813 Rust parses for 873 sources (#9794). Wall
//! time cannot be judged per change, so this counts parses instead.
//!
//! Each subject is one small diff in one language, checked once on one worker
//! with the opt-in latency trace set; the run's `ripr_work_counts` line reports
//! real (memo-missing) parses per language. A change that reparses per probe,
//! per test or per oracle multiplies a count and fails here; a counter that
//! stopped counting falls under the floor.
//!
//! Measured 2026-12-08 on Linux x86_64 (dev profile, cold cache), identical in
//! every run and with 1, 2 or 4 CPUs except the TypeScript worker count:
//! Rust five-gap diff 149 file parses and 153 syntax parses, TypeScript five-gap
//! diff 66 parse jobs on 3 workers, Python five-gap diff 123 module parses. Each
//! bound below names a newer measurement where there is one.
//! Ceilings have about 25% headroom (more on the tiny worker count): a few
//! extra parses for a good reason pass, a per-probe or per-test reparse does
//! not. A deliberate cost raises a ceiling in the same change and says why; a
//! deliberate saving lowers it. Run with `--nocapture` to print the
//! `parse-work-budget` lines.
//!
//! Not covered: snippet parses outside each language's shared parser (see
//! `ripr-contract` `analysis/work_counts.rs`), time inside one parse, and large inputs, which
//! the nightly size-scaling lane judges.
use super::run_command_with_env;
use std::path::Path;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

pub(super) const TRACE_ENV: &str = "RIPR_REPO_EXPOSURE_LATENCY_TRACE";
const LINE_PREFIX: &str = "ripr_work_counts ";
const CACHE_ENV: &str = "RIPR_CACHE_DIR";

/// One bounded count: `(field, floor, ceiling)`. Every other parse field must
/// be zero, so a subject cannot quietly start parsing another language.
pub(super) type Bound = (&'static str, u64, u64);

pub(super) const FIELDS: [&str; 5] = [
    "rust_file_parses",
    "rust_syntax_parses",
    "typescript_parse_jobs",
    "typescript_parse_workers_started",
    "python_module_parses",
];

/// Measured 149 and 153. One source file, but the classifier also parses
/// test bodies, owner bodies and rewritten snippets as files; the per-thread
/// memo holds four texts. Without that memo the count is several times higher.
#[cfg(feature = "lang-rust")]
const RUST_BOUNDS: [Bound; 2] = [
    ("rust_file_parses", 75, 186),
    ("rust_syntax_parses", 75, 191),
];

/// Measured 56 jobs on 2026-12-26, down from 76: each side of a changed line is
/// read for its comparison once, not three times (#17484). With the fixes then
/// queued it was 62, down from 82, which left no room under the ceiling. The
/// ceiling stays, so there is room again. Workers: 1 on one CPU, 3 on two or
/// more, because TypeScript fact prefetch adds calling threads
/// (`fact_prefetch::workers`, at most one per file in the window). One worker
/// per calling thread is the design (#17053); a worker per parse would start
/// about one per job.
#[cfg(feature = "lang-typescript")]
const TYPESCRIPT_BOUNDS: [Bound; 2] = [
    ("typescript_parse_jobs", 30, 82),
    ("typescript_parse_workers_started", 1, 6),
];

/// Measured 52 with the per-thread module parse memo (#17677): each distinct
/// text once per thread: the two source files and the empty `__init__.py`
/// on two threads, plus 46 snippets.
/// With the memo bypassed it was 123, well over the ceiling.
#[cfg(feature = "lang-python")]
const PYTHON_BOUNDS: [Bound; 1] = [("python_module_parses", 26, 65)];

/// The single `ripr_work_counts` line on `stderr`, as field values in
/// [`FIELDS`] order. A missing, repeated or malformed line is an error: a
/// count that was not reported is never read as zero.
pub(super) fn counts_from_stderr(stderr: &str) -> Result<[u64; 5], String> {
    let mut lines = stderr
        .lines()
        .filter_map(|line| line.strip_prefix(LINE_PREFIX));
    let body = lines
        .next()
        .ok_or_else(|| "no ripr_work_counts line on stderr".to_string())?;
    if lines.next().is_some() {
        return Err("more than one ripr_work_counts line on stderr".to_string());
    }
    let row: serde_json::Value = serde_json::from_str(body)
        .map_err(|error| format!("work-count line is not JSON: {error}: {body}"))?;
    let mut counts = [0; 5];
    for (slot, field) in counts.iter_mut().zip(FIELDS) {
        *slot = row[field]
            .as_u64()
            .ok_or_else(|| format!("work-count line has no unsigned `{field}`: {body}"))?;
    }
    Ok(counts)
}

/// The verdict for one subject's counts. The only place a bound is applied.
pub(super) fn judge(subject: &str, counts: [u64; 5], bounds: &[Bound]) -> Result<(), String> {
    for (field, count) in FIELDS.into_iter().zip(counts) {
        match bounds.iter().find(|(name, _, _)| *name == field) {
            None if count != 0 => {
                return Err(format!(
                    "{subject}: {field} is {count}, expected 0; the subject parses another \
                     language or a counter is misattributed"
                ));
            }
            None => {}
            Some((_, floor, _)) if count < *floor => {
                return Err(format!(
                    "{subject}: {field} is {count}, below its {floor} floor; the counter is not \
                     counting this run or the subject shrank"
                ));
            }
            Some((_, _, ceiling)) if count > *ceiling => {
                return Err(format!(
                    "{subject}: parse work grew to {count} {field}, over its {ceiling} budget"
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// One unsigned field of the single `ripr_work_counts` line on `stderr`.
#[cfg(any(feature = "lang-rust", feature = "lang-python"))]
pub(super) fn work_count(stderr: &str, field: &str) -> Result<u64, String> {
    // The shared reader refuses a missing, repeated or malformed line.
    counts_from_stderr(stderr)?;
    stderr
        .lines()
        .find_map(|line| line.strip_prefix(LINE_PREFIX))
        .and_then(|body| serde_json::from_str::<serde_json::Value>(body).ok())
        .and_then(|row| row[field].as_u64())
        .ok_or_else(|| format!("work-count line has no unsigned `{field}`"))
}

fn check_counts(project: &Path, diff: &str, expected_findings: usize) -> TestResult<[u64; 5]> {
    let cache_dir = project
        .join("parse-work-budget-cache")
        .display()
        .to_string();
    let output = run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        project,
        &["check", "--diff", diff, "--format", "json"],
        &[
            (TRACE_ENV, "1"),
            ("RAYON_NUM_THREADS", "1"),
            // A cold cache inside the fresh workspace: an inherited, warm
            // RIPR_CACHE_DIR skips parses (62 instead of 66 TypeScript jobs).
            (CACHE_ENV, &cache_dir),
        ],
    )?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "ripr check: {stderr}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let findings = report["findings"]
        .as_array()
        .ok_or("ripr check printed no findings array")?;
    // The subject's premise; a different count means the subject changed.
    assert_eq!(
        findings.len(),
        expected_findings,
        "subject shape changed; findings: {:?}",
        findings
            .iter()
            .map(|finding| &finding["id"])
            .collect::<Vec<_>>()
    );
    Ok(counts_from_stderr(&stderr)?)
}

#[cfg(feature = "lang-rust")]
#[test]
fn rust_five_gap_check_stays_inside_its_parse_budget() -> TestResult {
    let (project, _cleanup) = super::agent_output_budget::workspace("parse-work-budget-rust")?;
    let counts = check_counts(&project, "change.diff", 8)?;
    eprintln!("parse-work-budget rust: {counts:?} for {FIELDS:?}");
    judge("rust", counts, &RUST_BOUNDS)?;
    Ok(())
}

/// A five-function module, its unchanged tests, and the diff that flips each
/// comparison. The changed text is what is on disk; the diff describes it.
#[cfg(any(feature = "lang-typescript", feature = "lang-python"))]
fn preview_workspace(
    label: &str,
    files: &[(&str, &str)],
    source: (&str, &str),
    edits: &[(&str, &str)],
) -> TestResult<(std::path::PathBuf, super::DeclaredHunkScratch)> {
    let project = super::unique_external_workspace(label)?;
    let cleanup = super::DeclaredHunkScratch(project.clone());
    for (path, text) in files {
        let path = project.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, text)?;
    }
    let (source_path, base) = source;
    let mut changed = base.to_string();
    for (old, new) in edits {
        assert!(changed.contains(old), "edit premise: {old}");
        changed = changed.replacen(old, new, 1);
    }
    let path = project.join(source_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, &changed)?;
    let line_count = base.lines().count();
    let mut diff = format!(
        "--- a/{source_path}\n+++ b/{source_path}\n@@ -1,{line_count} +1,{line_count} @@\n"
    );
    for (old, new) in base.lines().zip(changed.lines()) {
        if old == new {
            diff.push_str(&format!(" {old}\n"));
        } else {
            diff.push_str(&format!("-{old}\n+{new}\n"));
        }
    }
    std::fs::write(project.join("change.diff"), diff)?;
    Ok((project, cleanup))
}

#[cfg(feature = "lang-typescript")]
const EDITS_TS: [(&str, &str); 5] = [
    ("age > 18", "age >= 18"),
    ("v > hi", "v >= hi"),
    ("total > 100", "total >= 100"),
    ("length > 5", "length >= 5"),
    ("n >= 10", "n > 10"),
];

#[cfg(feature = "lang-typescript")]
#[test]
fn typescript_five_gap_check_stays_inside_its_parse_budget() -> TestResult {
    const SOURCE: &str = "export function isAdult(age: number): boolean {\n  return age > 18;\n}\n\
export function clamp(v: number, lo: number, hi: number): number {\n  if (v > hi) { return hi; }\n  if (v < lo) { return lo; }\n  return v;\n}\n\
export function freeShipping(total: number): boolean {\n  return total > 100;\n}\n\
export function isLong(name: string): boolean {\n  return name.length > 5;\n}\n\
export function bulk(n: number): number {\n  return n >= 10 ? 5 : 0;\n}\n";
    const TESTS: &str = "import { describe, it, expect } from 'vitest';\n\
import { isAdult, clamp, freeShipping, isLong, bulk } from '../src/pricing';\n\n\
describe('pricing', () => {\n\
  it('adult', () => { expect(isAdult(30)).toBe(true); });\n\
  it('clamps high', () => { expect(clamp(50, 0, 10)).toBe(10); });\n\
  it('clamps low', () => { expect(clamp(-5, 0, 10)).toBe(0); });\n\
  it('ships free', () => { expect(freeShipping(500)).toBe(true); });\n\
  it('long name', () => { expect(isLong('abcdefgh')).toBe(true); });\n\
  it('bulk', () => { expect(bulk(20)).toBe(5); });\n\
});\n";
    let (project, _cleanup) = preview_workspace(
        "parse-work-budget-ts",
        &[
            (
                "package.json",
                "{\"name\":\"fx\",\"version\":\"0.1.0\",\"type\":\"module\",\"devDependencies\":{\"vitest\":\"^2.0.0\"},\"scripts\":{\"test\":\"vitest run\"}}\n",
            ),
            ("test/pricing.test.ts", TESTS),
        ],
        ("src/pricing.ts", SOURCE),
        &EDITS_TS,
    )?;
    let counts = check_counts(&project, "change.diff", 5)?;
    eprintln!("parse-work-budget typescript: {counts:?} for {FIELDS:?}");
    judge("typescript", counts, &TYPESCRIPT_BOUNDS)?;
    Ok(())
}

#[cfg(feature = "lang-python")]
#[test]
fn python_five_gap_check_stays_inside_its_parse_budget() -> TestResult {
    const SOURCE: &str = "def is_adult(age):\n    return age > 18\n\n\n\
def clamp(v, lo, hi):\n    if v > hi:\n        return hi\n    if v < lo:\n        return lo\n    return v\n\n\n\
def free_shipping(total):\n    return total > 100\n\n\n\
def is_long(name):\n    return len(name) > 5\n\n\n\
def bulk(n):\n    return 5 if n >= 10 else 0\n";
    const TESTS: &str = "from shop.pricing import is_adult, clamp, free_shipping, is_long, bulk\n\n\n\
def test_adult():\n    assert is_adult(30)\n\n\n\
def test_clamps_high():\n    assert clamp(50, 0, 10) == 10\n\n\n\
def test_clamps_low():\n    assert clamp(-5, 0, 10) == 0\n\n\n\
def test_ships_free():\n    assert free_shipping(500)\n\n\n\
def test_long_name():\n    assert is_long(\"abcdefgh\")\n\n\n\
def test_bulk():\n    assert bulk(20) == 5\n";
    let edits = [
        ("age > 18", "age >= 18"),
        ("v > hi", "v >= hi"),
        ("total > 100", "total >= 100"),
        ("len(name) > 5", "len(name) >= 5"),
        ("n >= 10", "n > 10"),
    ];
    let (project, _cleanup) = preview_workspace(
        "parse-work-budget-py",
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"shop\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\ntestpaths = [\"tests\"]\n",
            ),
            ("shop/__init__.py", ""),
            ("tests/test_pricing.py", TESTS),
        ],
        ("shop/pricing.py", SOURCE),
        &edits,
    )?;
    let counts = check_counts(&project, "change.diff", 5)?;
    eprintln!("parse-work-budget python: {counts:?} for {FIELDS:?}");
    judge("python", counts, &PYTHON_BOUNDS)?;
    Ok(())
}

#[test]
fn work_count_reader_refuses_a_missing_repeated_or_malformed_line() -> TestResult {
    let line = |body: &str| format!("{LINE_PREFIX}{body}\n");
    let full = "{\"schema_version\":\"0.1\",\"rust_file_parses\":2,\"rust_syntax_parses\":3,\
\"typescript_parse_jobs\":4,\"typescript_parse_workers_started\":1,\"python_module_parses\":0}";
    let stderr = format!(
        "ripr progress\n{}ripr_resource_cost_receipt {{}}\n",
        line(full)
    );
    assert_eq!(counts_from_stderr(&stderr)?, [2, 3, 4, 1, 0]);

    let refusals = [
        ("no trace here\n".to_string(), "no ripr_work_counts line"),
        (format!("{}{}", line(full), line(full)), "more than one"),
        (line("{"), "not JSON"),
        (
            line("{\"rust_file_parses\":1}"),
            "no unsigned `rust_syntax_parses`",
        ),
        (
            line(&full.replace("\"python_module_parses\":0", "\"python_module_parses\":-1")),
            "no unsigned `python_module_parses`",
        ),
    ];
    for (stderr, expected) in refusals {
        match counts_from_stderr(&stderr) {
            Ok(counts) => return Err(format!("{stderr:?} read as {counts:?}").into()),
            Err(reason) => assert!(reason.contains(expected), "{reason}"),
        }
    }
    Ok(())
}

#[test]
fn work_judge_fails_each_bound_and_a_foreign_language_count() -> TestResult {
    const BOUNDS: [Bound; 2] = [
        ("typescript_parse_jobs", 30, 82),
        ("typescript_parse_workers_started", 1, 6),
    ];
    let counts = |jobs, workers, python| [0, 0, jobs, workers, python];
    assert_eq!(judge("t", counts(66, 3, 0), &BOUNDS), Ok(()));
    assert_eq!(judge("t", counts(82, 6, 0), &BOUNDS), Ok(()));
    assert_eq!(judge("t", counts(30, 1, 0), &BOUNDS), Ok(()));
    let failures = [
        (counts(83, 3, 0), "over its 82 budget"),
        (counts(66, 7, 0), "over its 6 budget"),
        (counts(29, 3, 0), "below its 30 floor"),
        (counts(66, 0, 0), "below its 1 floor"),
        (counts(66, 3, 1), "python_module_parses is 1, expected 0"),
    ];
    for (counts, expected) in failures {
        match judge("t", counts, &BOUNDS) {
            Ok(()) => return Err(format!("{counts:?} passed, expected `{expected}`").into()),
            Err(reason) => assert!(reason.contains(expected), "{counts:?}: {reason}"),
        }
    }
    Ok(())
}
