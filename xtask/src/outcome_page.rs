//! `cargo xtask repair-start-page` (#12903): measures the pinned small-diff
//! repair-start set against a built `ripr` binary, appends one dated receipt,
//! and renders one outcome page with the four north-star numbers, their trend
//! and the bar for each. With `--gate` a repair-start regression beyond the
//! stated tolerance, or a broken instrument, exits nonzero.
//!
//! Scope and non-claims: the set is 68 small diffs (24 Rust, 22 Python, 22 TypeScript) rebuilt from
//! `benchmarks/repair_start/cases.json`, each with its change on a `change`
//! branch off `main`; it measures whether bare `ripr repair --root .` starts a
//! repair after `ripr check`, not whether the
//! repair is correct. Agent fix success and the false-actionable rate are read
//! from an optional dx-scoreboard report and stay `not_measured` without one.
//!
//! Denominator honesty: the 80% bar applies only to gaps `check` reports
//! (`next_action == inspect_details`). Every case is also classified as
//! `reported_gap_started`, `true_failure`, `already_gripped`,
//! `terminal_no_action`, `honest_abstention`, `instrument_failure` or
//! `other_*`, and both the raw cohort rate (`started / all cases`) and the
//! gaps-only rate (`actionable_started / actionable_cases`) are reported
//! with the excluded classes shown. The per-language `floor_starts` gate
//! remains a raw-cohort regression floor, not an 80%-of-gaps floor.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const CASES_PATH: &str = "benchmarks/repair_start/cases.json";
const BARS_PATH: &str = "benchmarks/repair_start/bars.json";
const SEED_DIR: &str = "metrics/outcome/seed";
const RECEIPT_SCHEMA: &str = "ripr-repair-start-receipt-v1";
const PAGE_SCHEMA: &str = "ripr-outcome-page-v1";
const COMMAND_TIMEOUT: Duration = Duration::from_mins(2);
const TREND_ROWS: usize = 14;
const LANGUAGES: [&str; 3] = ["rust", "python", "typescript"];
const USAGE: &str = "usage: cargo xtask repair-start-page [--ripr <binary>] [--date <YYYY-MM-DD>] [--receipts <dir>] [--dx-scoreboard <report.json>] [--work-dir <dir>] [--gate]
  --ripr          measure the pinned set against this binary and write a dated receipt (omit to render from existing receipts)
  --date          receipt date (default: today, UTC)
  --receipts      extra receipt directory read for the trend; the new receipt is also written here
  --dx-scoreboard dx-scoreboard report to read agent.* and trust.*false_actionable metrics from
  --work-dir      scratch directory for the rebuilt case repositories (default: target/ripr/repair-start)
  --gate          exit nonzero on a repair-start regression beyond tolerance or an instrument failure";

#[derive(Default)]
struct Options {
    ripr: Option<PathBuf>,
    date: Option<String>,
    receipts: Option<PathBuf>,
    dx_scoreboard: Option<PathBuf>,
    work_dir: Option<PathBuf>,
    gate: bool,
}

fn parse_options(args: &[String]) -> Result<Options, String> {
    let mut options = Options::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let mut value = |flag: &str| {
            iter.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
        };
        match arg.as_str() {
            "--ripr" => options.ripr = Some(PathBuf::from(value("--ripr")?)),
            "--date" => options.date = Some(value("--date")?),
            "--receipts" => options.receipts = Some(PathBuf::from(value("--receipts")?)),
            "--dx-scoreboard" => {
                options.dx_scoreboard = Some(PathBuf::from(value("--dx-scoreboard")?));
            }
            "--work-dir" => options.work_dir = Some(PathBuf::from(value("--work-dir")?)),
            "--gate" => options.gate = true,
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    if let Some(date) = &options.date
        && !valid_date(date)
    {
        return Err(format!("--date `{date}` is not YYYY-MM-DD\n{USAGE}"));
    }
    Ok(options)
}

fn valid_date(date: &str) -> bool {
    let parts: Vec<&str> = date.split('-').collect();
    matches!(parts.as_slice(), [y, m, d]
        if y.len() == 4 && m.len() == 2 && d.len() == 2
            && parts.iter().all(|p| p.bytes().all(|b| b.is_ascii_digit())))
}

/// UTC civil date from a unix day count (Howard Hinnant's algorithm).
fn civil_date(unix_days: i64) -> String {
    let z = unix_days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn today_utc() -> Result<String, String> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("system clock before 1970: {error}"))?
        .as_secs();
    let days = i64::try_from(secs / 86_400).map_err(|error| format!("clock overflow: {error}"))?;
    Ok(civil_date(days))
}

fn workspace_root() -> Result<PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "xtask CARGO_MANIFEST_DIR has no parent workspace".to_string())
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text =
        fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("parse {}: {error}", path.display()))
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
    ms: f64,
    timed_out: bool,
}

/// Run one command with output redirected to files, killing it at the timeout.
fn run_bounded(program: &Path, args: &[&str], cwd: &Path, scratch: &Path) -> Result<Run, String> {
    let out_path = scratch.join("stdout.txt");
    let err_path = scratch.join("stderr.txt");
    let out = File::create(&out_path).map_err(|error| format!("create stdout file: {error}"))?;
    let err = File::create(&err_path).map_err(|error| format!("create stderr file: {error}"))?;
    let started = Instant::now();
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::from(out))
        .stderr(Stdio::from(err))
        .spawn()
        .map_err(|error| format!("spawn {}: {error}", program.display()))?;
    let mut timed_out = false;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|error| format!("wait for {}: {error}", program.display()))?
        {
            break status;
        }
        if started.elapsed() > COMMAND_TIMEOUT {
            timed_out = true;
            let _ = child.kill();
            break child
                .wait()
                .map_err(|error| format!("reap {}: {error}", program.display()))?;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(Run {
        code: status.code().unwrap_or(-1),
        stdout: fs::read_to_string(&out_path).unwrap_or_default(),
        stderr: fs::read_to_string(&err_path).unwrap_or_default(),
        ms,
        timed_out,
    })
}

fn git(cwd: &Path, args: &[&str]) -> Result<(), String> {
    let status = Command::new("git")
        .args(["-c", "user.email=a@b", "-c", "user.name=n"])
        .args(args)
        .current_dir(cwd)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| format!("spawn git {}: {error}", args.join(" ")))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {} failed in {}",
            args.join(" "),
            cwd.display()
        ))
    }
}

fn write_tree(root: &Path, files: &Value) -> Result<(), String> {
    let map = files
        .as_object()
        .ok_or_else(|| "case tree is not an object".to_string())?;
    for (relative, body) in map {
        if relative.starts_with('/') || relative.split('/').any(|part| part == "..") {
            return Err(format!("case path `{relative}` escapes the case directory"));
        }
        let text = body
            .as_str()
            .ok_or_else(|| format!("case file `{relative}` is not text"))?;
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        fs::write(&path, text).map_err(|error| format!("write {}: {error}", path.display()))?;
    }
    Ok(())
}

fn build_case(dir: &Path, case: &Value) -> Result<(), String> {
    if dir.exists() {
        fs::remove_dir_all(dir).map_err(|error| format!("clear {}: {error}", dir.display()))?;
    }
    fs::create_dir_all(dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    // The change lives on a feature branch off `main`, the layout a developer
    // runs bare `ripr repair` in. A linear history on the default branch gives
    // bare repair an empty diff, so it lists every seam instead of starting the
    // one `check` recommends (and can start on an unchanged line).
    git(dir, &["init", "-q", "-b", "main"])?;
    write_tree(dir, &case["base"])?;
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "-q", "-m", "base"])?;
    git(dir, &["checkout", "-q", "-b", "change"])?;
    write_tree(dir, &case["change"])?;
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "-q", "-m", "change"])
}

fn first_line(text: &str, limit: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(limit).collect()
}

fn classes_and_action(report: &Value) -> (Vec<String>, Option<String>) {
    let mut classes: Vec<String> = Vec::new();
    for finding in report["findings"].as_array().into_iter().flatten() {
        if let Some(class) = finding["classification"].as_str()
            && !classes.iter().any(|seen| seen == class)
        {
            classes.push(class.to_string());
        }
    }
    let action = report["canonical_next_action"]["action_class"]
        .as_str()
        .map(str::to_string);
    (classes, action)
}

const CASE_CLASSES: [&str; 8] = [
    "reported_gap_started",
    "true_failure",
    "already_gripped",
    "terminal_no_action",
    "honest_abstention",
    "instrument_failure",
    "other_started",
    "other_no_action",
];

/// Explicit per-case class. Only `inspect_details` is a gap `check` reports,
/// so only those cases enter the 80% denominator: started ones are
/// `reported_gap_started`, unstarted ones are `true_failure`. A
/// `terminal_no_action` case whose findings are all `exposed` is
/// `already_gripped`; other terminal cases stay `terminal_no_action`.
/// `unsupported_or_limited` is an honest abstention, not a reported gap.
/// Anything else is kept visible as `other_*`, never silently dropped.
fn case_class(row: &Value) -> &'static str {
    if row["instrument_failure"].is_string() {
        return "instrument_failure";
    }
    let started = row["started"] == json!(true);
    let classes = row["classes"].as_array();
    let all_exposed = classes
        .is_some_and(|list| !list.is_empty() && list.iter().all(|c| c.as_str() == Some("exposed")));
    match row["next_action"].as_str() {
        Some("inspect_details") => {
            if started {
                "reported_gap_started"
            } else {
                "true_failure"
            }
        }
        Some("unsupported_or_limited") => "honest_abstention",
        Some("terminal_no_action") => {
            if all_exposed {
                "already_gripped"
            } else {
                "terminal_no_action"
            }
        }
        _ if all_exposed => "already_gripped",
        _ if started => "other_started",
        _ => "other_no_action",
    }
}

fn class_counts(rows: &[&Value]) -> Value {
    let mut map = serde_json::Map::new();
    for name in CASE_CLASSES {
        map.insert(name.to_string(), json!(0));
    }
    for row in rows {
        let name = case_class(row);
        if let Some(value) = map.get_mut(name) {
            *value = json!(value.as_u64().unwrap_or(0) + 1);
        }
    }
    Value::Object(map)
}

fn measure_case(ripr: &Path, dir: &Path, id: &str, language: &str) -> Value {
    let scratch = dir.join(".outcome-scratch");
    if let Err(error) = fs::create_dir_all(&scratch) {
        return json!({"id": id, "language": language, "instrument_failure": format!("scratch: {error}"), "case_class": "instrument_failure"});
    }
    let check = run_bounded(
        ripr,
        &["check", "--base", "HEAD~1", "--format", "json"],
        dir,
        &scratch,
    );
    // `ripr repair` starts from Rust gaps only (it refuses Python and TypeScript by
    // design), so those languages start through `ripr agent repair --gap-id`.
    let repair = if language == "rust" {
        run_bounded(ripr, &["repair", "--root", "."], dir, &scratch)
    } else {
        agent_repair_route(ripr, dir, &scratch, &check)
    };
    let (check, repair) = match (check, repair) {
        (Ok(check), Ok(repair)) => (check, repair),
        (Err(error), _) | (_, Err(error)) => {
            return json!({"id": id, "language": language, "instrument_failure": error, "case_class": "instrument_failure"});
        }
    };
    let parsed = serde_json::from_str::<Value>(&check.stdout);
    let (classes, action, failure) = match &parsed {
        Ok(report) => {
            let (classes, action) = classes_and_action(report);
            (classes, action, None)
        }
        Err(error) => (
            Vec::new(),
            None,
            Some(format!(
                "check JSON did not parse (rc={}): {error}",
                check.code
            )),
        ),
    };
    let timed_out = check.timed_out || repair.timed_out;
    let reason = if repair.code == 0 {
        String::new()
    } else {
        first_line(&format!("{}\n{}", repair.stdout, repair.stderr), 160)
    };
    let started = repair.code == 0 && !timed_out;
    let instrument_failure = if timed_out {
        Some("command timed out".to_string())
    } else {
        failure
    };
    let mut row = json!({
        "id": id,
        "language": language,
        "classes": classes,
        "next_action": action,
        "check_rc": check.code,
        "check_ms": (check.ms * 10.0).round() / 10.0,
        "repair_rc": repair.code,
        "started": started,
        "reason": reason,
        "instrument_failure": instrument_failure,
    });
    row["case_class"] = json!(case_class(&row));
    row
}

/// Try `ripr agent repair --phase before` once per distinct gap id the check
/// reported; the case starts when any attempt exits 0. Returns the first
/// successful run, else the last failed one (or a synthetic refusal when the
/// check named no gap id).
fn agent_repair_route(
    ripr: &Path,
    dir: &Path,
    scratch: &Path,
    check: &Result<Run, String>,
) -> Result<Run, String> {
    let Ok(check) = check else {
        return Err("check did not run".to_string());
    };
    let report: Value = serde_json::from_str(&check.stdout).unwrap_or(Value::Null);
    let mut gaps: Vec<String> = Vec::new();
    for finding in report["findings"].as_array().into_iter().flatten() {
        if let Some(gap) = finding["canonical_gap_id"].as_str()
            && !gaps.iter().any(|seen| seen == gap)
        {
            gaps.push(gap.to_string());
        }
    }
    let mut last = Run {
        code: 1,
        stdout: String::new(),
        stderr: "check named no gap id to start a repair from".to_string(),
        ms: 0.0,
        timed_out: false,
    };
    for gap in &gaps {
        let run = run_bounded(
            ripr,
            &[
                "agent", "repair", "--root", ".", "--gap-id", gap, "--base", "HEAD~1", "--phase",
                "before",
            ],
            dir,
            scratch,
        )?;
        let done = run.code == 0 || run.timed_out;
        last = run;
        // The attempt writes into the worktree; restore it for the next gap.
        let _ = git(dir, &["checkout", "-q", "--", "."]);
        let _ = git(dir, &["clean", "-qfdx", "-e", ".outcome-scratch"]);
        if done {
            break;
        }
    }
    Ok(last)
}

fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    values.get((values.len() - 1) / 2).copied()
}

fn build_receipt(ripr: &Path, date: &str, work: &Path) -> Result<Value, String> {
    let root = workspace_root()?;
    let cases = read_json(&root.join(CASES_PATH))?;
    let list = cases["cases"]
        .as_array()
        .ok_or_else(|| format!("{CASES_PATH} has no `cases` array"))?;
    fs::create_dir_all(work).map_err(|error| format!("create {}: {error}", work.display()))?;
    let version = Command::new(ripr)
        .arg("--version")
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .map_err(|error| format!("run {} --version: {error}", ripr.display()))?;
    let mut rows = Vec::new();
    for (index, case) in list.iter().enumerate() {
        let id = case["id"].as_str().unwrap_or("?");
        eprintln!("[{}/{}] {id}", index + 1, list.len());
        let dir = work.join(id);
        build_case(&dir, case)?;
        let language = case["language"].as_str().unwrap_or("rust");
        rows.push(measure_case(ripr, &dir, id, language));
    }
    Ok(summarize(date, &version, &rows))
}

fn summarize(date: &str, version: &str, rows: &[Value]) -> Value {
    let started = rows.iter().filter(|r| r["started"] == json!(true)).count();
    let failures: Vec<String> = rows
        .iter()
        .filter_map(|r| {
            r["instrument_failure"]
                .as_str()
                .map(|f| format!("{}: {f}", r["id"].as_str().unwrap_or("?")))
        })
        .collect();
    let mut check_ms: Vec<f64> = rows.iter().filter_map(|r| r["check_ms"].as_f64()).collect();
    let all_rows: Vec<&Value> = rows.iter().collect();
    let counts = class_counts(&all_rows);
    // The gaps-only denominator excludes instrument failures even when a
    // timed-out check happened to name `inspect_details`.
    let actionable_cases = counts["reported_gap_started"].as_u64().unwrap_or(0)
        + counts["true_failure"].as_u64().unwrap_or(0);
    let actionable_started = counts["reported_gap_started"].as_u64().unwrap_or(0);
    let mut by_language = serde_json::Map::new();
    for language in LANGUAGES {
        let of_language: Vec<&Value> = rows
            .iter()
            .filter(|r| r["language"].as_str().unwrap_or("rust") == language)
            .collect();
        if of_language.is_empty() {
            continue;
        }
        let language_started = of_language
            .iter()
            .filter(|r| r["started"] == json!(true))
            .count();
        let lang_counts = class_counts(&of_language);
        let lang_actionable = lang_counts["reported_gap_started"].as_u64().unwrap_or(0)
            + lang_counts["true_failure"].as_u64().unwrap_or(0);
        let lang_actionable_started = lang_counts["reported_gap_started"].as_u64().unwrap_or(0);
        by_language.insert(
            language.to_string(),
            json!({
                "cases": of_language.len(), "started": language_started,
                "actionable_cases": lang_actionable, "actionable_started": lang_actionable_started,
                "class_counts": lang_counts,
            }),
        );
    }
    json!({
        "schema_version": RECEIPT_SCHEMA,
        "date": date,
        "source": "xtask_measure",
        "by_language": by_language,
        "ripr_version": version,
        "revision": std::env::var("GITHUB_SHA").unwrap_or_default(),
        "cases": rows.len(),
        "started": started,
        "not_ready": rows.len() - started,
        "raw_rate": if rows.is_empty() { Value::Null } else { json!(started as f64 / rows.len() as f64) },
        "actionable_cases": actionable_cases,
        "actionable_started": actionable_started,
        "gaps_rate": if actionable_cases == 0 { Value::Null } else { json!(actionable_started as f64 / actionable_cases as f64) },
        "excluded_from_gaps": rows.len() as u64 - actionable_cases,
        "class_counts": counts,
        "check_ms_p50": median(&mut check_ms),
        "instrument_failures": failures,
        "rows": rows,
    })
}

fn load_receipts(
    dirs: &[PathBuf],
    current: Option<&Value>,
) -> Result<BTreeMap<String, Value>, String> {
    let mut by_date: BTreeMap<String, Value> = BTreeMap::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        paths.sort();
        for path in paths {
            let receipt = read_json(&path)?;
            if receipt["schema_version"] != json!(RECEIPT_SCHEMA) {
                continue;
            }
            let date = receipt["date"]
                .as_str()
                .filter(|d| valid_date(d))
                .ok_or_else(|| format!("{} has no valid `date`", path.display()))?
                .to_string();
            // A measurement produced by this invocation owns its date, even if
            // an explicit history directory contains another same-day file.
            if current.is_some_and(|fresh| fresh["date"] == receipt["date"]) {
                continue;
            }
            if let Some(old) = by_date.get(&date)
                && old["source"] == json!("xtask_measure")
                && receipt["source"] == json!("xtask_measure")
                && old != &receipt
            {
                return Err(format!(
                    "conflicting measured receipts for {date}; rerun with --ripr to establish the current measurement"
                ));
            }
            // A measured receipt beats a manual seed for the same date.
            let keep_existing = by_date.get(&date).is_some_and(|old| {
                old["source"] == json!("xtask_measure")
                    && receipt["source"] != json!("xtask_measure")
            });
            if !keep_existing {
                by_date.insert(date, receipt);
            }
        }
    }
    if let Some(fresh) = current {
        let date = fresh["date"]
            .as_str()
            .filter(|date| valid_date(date))
            .ok_or("current receipt has no valid date")?;
        by_date.insert(date.to_string(), fresh.clone());
    }
    Ok(by_date)
}

/// A scoreboard value counts only when its source row completed
/// (`meets_target` or `below_target`). A `failed`, `incomplete` or otherwise
/// inadmissible row can retain the worst numeric sample, which must not read
/// as an established result.
fn dx_metric(report: &Value, id: &str) -> Option<f64> {
    report["metrics"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == json!(id))
        .filter(|m| matches!(m["status"].as_str(), Some("meets_target" | "below_target")))
        .and_then(|m| m["value"].as_f64())
}

/// The source status of a row that carries a value but is not admissible, so the
/// page can say why it shows nothing.
fn dx_inadmissible(report: &Value, id: &str) -> Option<String> {
    let row = report["metrics"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == json!(id))?;
    let status = row["status"].as_str()?;
    (!matches!(status, "meets_target" | "below_target" | "not_measured"))
        .then(|| status.to_string())
}

fn pct(value: f64) -> String {
    format!("{:.1}%", value * 100.0)
}

/// The value as text, or why there is none: a source row that failed or was
/// inadmissible says so instead of reading as simply unmeasured.
fn absent_text(value: &Value, source_status: &Value, fmt: fn(f64) -> String) -> String {
    match (value.as_f64(), source_status.as_str()) {
        (Some(v), _) => fmt(v),
        (None, Some(status)) => format!("not established (source row {status})"),
        (None, None) => "not measured".to_string(),
    }
}

fn state(met: Option<bool>) -> &'static str {
    match met {
        Some(true) => "meets bar",
        Some(false) => "below bar",
        None => "not measured",
    }
}

/// (cases, started) for one language. Receipts that predate `by_language`
/// describe the Rust set only.
fn language_counts(receipt: &Value, language: &str) -> Option<(u64, u64)> {
    if let Some(entry) = receipt["by_language"].get(language) {
        return Some((entry["cases"].as_u64()?, entry["started"].as_u64()?));
    }
    if language == "rust" && receipt["by_language"].is_null() {
        return Some((receipt["cases"].as_u64()?, receipt["started"].as_u64()?));
    }
    None
}

/// (actionable_cases, actionable_started) for one language, or `None` when
/// the receipt predates the gaps denominator and carries no rows to derive
/// it from. `None` is honest not-measured, never zero.
fn language_actionable_counts(receipt: &Value, language: &str) -> Option<(u64, u64)> {
    if let Some(entry) = receipt["by_language"].get(language)
        && let (Some(cases), Some(started)) = (
            entry["actionable_cases"].as_u64(),
            entry["actionable_started"].as_u64(),
        )
    {
        return Some((cases, started));
    }
    let rows: Vec<&Value> = receipt["rows"]
        .as_array()?
        .iter()
        .filter(|r| r["language"].as_str().unwrap_or("rust") == language)
        .collect();
    if rows.is_empty() && receipt["rows"].as_array().is_some_and(|r| !r.is_empty()) {
        return None;
    }
    let counts = class_counts(&rows);
    Some((
        counts["reported_gap_started"].as_u64().unwrap_or(0)
            + counts["true_failure"].as_u64().unwrap_or(0),
        counts["reported_gap_started"].as_u64().unwrap_or(0),
    ))
}

fn language_class_counts(receipt: &Value, language: &str) -> Option<Value> {
    if let Some(counts) = receipt["by_language"]
        .get(language)
        .map(|e| &e["class_counts"])
        && counts.is_object()
    {
        return Some(counts.clone());
    }
    let rows: Vec<&Value> = receipt["rows"]
        .as_array()?
        .iter()
        .filter(|r| r["language"].as_str().unwrap_or("rust") == language)
        .collect();
    (!rows.is_empty()).then(|| class_counts(&rows))
}

fn overall_class_counts(receipt: &Value) -> Option<Value> {
    if receipt["class_counts"].is_object() {
        return Some(receipt["class_counts"].clone());
    }
    let rows: Vec<&Value> = receipt["rows"].as_array()?.iter().collect();
    (!rows.is_empty()).then(|| class_counts(&rows))
}

fn overall_actionable_counts(receipt: &Value) -> Option<(u64, u64)> {
    if let (Some(cases), Some(started)) = (
        receipt["actionable_cases"].as_u64(),
        receipt["actionable_started"].as_u64(),
    ) {
        return Some((cases, started));
    }
    let rows: Vec<&Value> = receipt["rows"].as_array()?.iter().collect();
    if rows.is_empty() {
        return None;
    }
    let counts = class_counts(&rows);
    Some((
        counts["reported_gap_started"].as_u64().unwrap_or(0)
            + counts["true_failure"].as_u64().unwrap_or(0),
        counts["reported_gap_started"].as_u64().unwrap_or(0),
    ))
}

struct Evaluation {
    page: Value,
    failures: Vec<String>,
}

fn evaluate(
    receipts: &BTreeMap<String, Value>,
    bars: &Value,
    dx: Option<&Value>,
) -> Result<Evaluation, String> {
    let (latest_date, latest) = receipts
        .iter()
        .next_back()
        .ok_or_else(|| "no repair-start receipts to render".to_string())?;
    let cases = latest["cases"].as_u64().unwrap_or(0);
    let start_bar = &bars["repair_start_rate"];
    let bar_rate = start_bar["bar"].as_f64().unwrap_or(0.8);
    let p50 = latest["check_ms_p50"].as_f64();
    let p50_bar = bars["first_useful_result_p50_ms"]["bar"]
        .as_f64()
        .unwrap_or(1000.0);
    let agent = dx.and_then(|r| dx_metric(r, "agent.fix_success_rate"));
    let agent_status = dx.and_then(|r| dx_inadmissible(r, "agent.fix_success_rate"));
    let agent_bar = bars["agent_fix_success_rate"]["bar"]
        .as_f64()
        .unwrap_or(1.0);
    let fa_bar = bars["false_actionable_rate"]["bar"]
        .as_f64()
        .unwrap_or(0.03);
    let fa_ids = [
        ("rust", "trust.verdict_corpus_false_actionable"),
        (
            "typescript",
            "trust.verdict_corpus_typescript_false_actionable",
        ),
        ("python", "trust.verdict_corpus_python_false_actionable"),
    ];
    let fa: Vec<(&str, Option<f64>, Option<String>)> = fa_ids
        .iter()
        .map(|(lang, id)| {
            (
                *lang,
                dx.and_then(|r| dx_metric(r, id)),
                dx.and_then(|r| dx_inadmissible(r, id)),
            )
        })
        .collect();

    let mut failures = Vec::new();
    let instrument = latest["instrument_failures"]
        .as_array()
        .map(|v| v.len())
        .unwrap_or(0);
    if latest["source"] == json!("xtask_measure") && (cases == 0 || instrument > 0) {
        let listed = latest["instrument_failures"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(Value::as_str)
                    .take(3)
                    .collect::<Vec<_>>()
                    .join("; ")
            })
            .unwrap_or_default();
        failures.push(format!(
            "instrument failure on {latest_date}: {instrument} of {cases} case(s) did not run (first: {listed})"
        ));
    }
    let mut start_rows = Vec::new();
    for language in LANGUAGES {
        let gate = &start_bar["by_language"][language];
        let Some(floor) = gate["floor_starts"].as_u64() else {
            return Err(format!(
                "{BARS_PATH} has no integer `floor_starts` for {language}; every language the set measures needs a floor"
            ));
        };
        let tolerance = gate["tolerance_cases"].as_u64().unwrap_or(0);
        let counts = language_counts(latest, language);
        if counts.is_none() && latest["source"] == json!("xtask_measure") {
            failures.push(format!(
                "no {language} cases ran on {latest_date}, so its repair-start floor of {floor} is not established"
            ));
        }
        let Some(expected) = gate["expected_cases"].as_u64() else {
            return Err(format!(
                "{BARS_PATH} has no integer `expected_cases` for {language}; a truncated set must not pass silently"
            ));
        };
        if let Some((lang_cases, _)) = counts
            && lang_cases != expected
        {
            failures.push(format!(
                "{language} ran {lang_cases} case(s) on {latest_date} but the pinned set has {expected}; a truncated set cannot establish its floor"
            ));
        }
        if let Some((lang_cases, lang_started)) = counts
            && (lang_started > lang_cases || lang_started + tolerance < floor)
        {
            failures.push(format!(
                "{language} repair-start regression on {latest_date}: {lang_started}/{lang_cases} start a repair, floor is {floor} with a tolerance of {tolerance} case(s)"
            ));
        }
        let raw_rate = counts.and_then(|(c, st)| (c > 0).then(|| st as f64 / c as f64));
        let actionable = language_actionable_counts(latest, language);
        let gaps_rate = actionable.and_then(|(c, st)| (c > 0).then(|| st as f64 / c as f64));
        start_rows.push(json!({
            "language": language,
            "started": counts.map(|c| c.1), "cases": counts.map(|c| c.0),
            "raw_value": raw_rate,
            "actionable_started": actionable.map(|c| c.1),
            "actionable_cases": actionable.map(|c| c.0),
            "excluded_from_gaps": counts.zip(actionable).map(|((c, _), (a, _))| c - a),
            "class_counts": language_class_counts(latest, language),
            "value": gaps_rate, "met": gaps_rate.map(|r| r >= bar_rate),
            "floor_starts": floor, "tolerance_cases": tolerance,
            "raise_floor_to": counts.and_then(|c| (c.1 > floor).then_some(c.1)),
        }));
    }

    let trend: Vec<Value> = receipts
        .iter()
        .rev()
        .take(TREND_ROWS)
        .map(|(date, r)| {
            json!({
                "date": date,
                "source": r["source"],
                "by_language": LANGUAGES.iter().filter_map(|l| language_counts(r, l).map(|(c, st)| (l.to_string(), json!({"started": st, "cases": c})))).collect::<serde_json::Map<String, Value>>(),
                "check_ms_p50": r["check_ms_p50"],
            })
        })
        .collect();

    let page = json!({
        "schema_version": PAGE_SCHEMA,
        "as_of": latest_date,
        "latest_receipt_source": latest["source"],
        "numbers": {
            "repair_start_rate": {
                "bar": bar_rate, "denominator": "gaps check reports (next_action == inspect_details), per case",
                "by_language": start_rows,
                "overall": {
                    "cases": cases, "started": latest["started"],
                    "raw_value": if cases > 0 { json!(latest["started"].as_f64().unwrap_or(0.0) / cases as f64) } else { Value::Null },
                    "actionable_cases": overall_actionable_counts(latest).map(|c| c.0),
                    "actionable_started": overall_actionable_counts(latest).map(|c| c.1),
                    "value": overall_actionable_counts(latest).and_then(|(c, st)| (c > 0).then(|| st as f64 / c as f64)),
                    "class_counts": overall_class_counts(latest),
                },
            },
            "first_useful_result_p50_ms": {"value": p50, "bar": p50_bar, "met": p50.map(|v| v < p50_bar), "gated": false},
            "agent_fix_success_rate": {"value": agent, "source_status": agent_status, "bar": agent_bar, "met": agent.map(|v| v >= agent_bar), "source": "dx-scoreboard agent.fix_success_rate"},
            "false_actionable_rate": {
                "bar": fa_bar,
                "by_language": fa.iter().map(|(lang, v, status)| json!({"language": lang, "value": v, "source_status": status, "met": v.map(|x| x <= fa_bar)})).collect::<Vec<_>>(),
                "source": "dx-scoreboard trust.verdict_corpus_*false_actionable",
            },
        },
        "trend": trend,
        "gate": {"status": if failures.is_empty() { "pass" } else { "fail" }, "failures": failures},
        "non_claims": [
            "Repair start means bare `ripr repair --root .` exited 0 on a feature branch off `main` (Rust) or `ripr agent repair --gap-id <gap> --phase before` exited 0 for some gap the check named (Python, TypeScript, which `ripr repair` refuses by design) on a small rebuilt diff; it does not say the repair is correct.",
            "The repair-start bar applies to the gaps-only rate (cases whose top next action is `inspect_details`); the raw cohort rate over all cases is shown beside it with every excluded case class counted, and the per-language floor gate remains a raw-cohort regression floor. A receipt without rows or actionable counts shows the gaps-only rate as not measured, never as the raw rate.",
            "Static movement only; no runtime mutation outcome is claimed.",
            "First-useful-result time is the wall time of `ripr check --base HEAD~1 --format json` on a tiny crate and is runner-dependent, so it is shown against its bar but never gates.",
        ],
    });
    Ok(Evaluation { page, failures })
}

fn render_markdown(page: &Value) -> String {
    let n = &page["numbers"];
    let rs = &n["repair_start_rate"];
    let mut out = String::new();
    out.push_str(&format!(
        "# ripr outcome page\n\nAs of {} (receipt source: {}). Generated by `cargo xtask repair-start-page`; do not edit.\n\n",
        page["as_of"].as_str().unwrap_or("?"),
        page["latest_receipt_source"].as_str().unwrap_or("?"),
    ));
    out.push_str("| Outcome | Now | Bar | State |\n|---|---|---|---|\n");
    for row in rs["by_language"].as_array().into_iter().flatten() {
        let gaps = if row["actionable_cases"].is_null() {
            "not measured".to_string()
        } else {
            format!(
                "{} ({}/{} reported gaps)",
                row["value"]
                    .as_f64()
                    .map_or("not measured".to_string(), pct),
                row["actionable_started"],
                row["actionable_cases"]
            )
        };
        let raw = if row["cases"].is_null() {
            String::new()
        } else {
            format!(
                "; raw cohort {} ({}/{})",
                row["raw_value"]
                    .as_f64()
                    .map_or("not measured".to_string(), pct),
                row["started"],
                row["cases"]
            )
        };
        out.push_str(&format!(
            "| Repair-start rate, {} (gaps `check` reports; raw cohort beside it) | {gaps}{raw} | at least {} | {} |\n",
            row["language"].as_str().unwrap_or("?"),
            pct(rs["bar"].as_f64().unwrap_or(0.0)),
            state(row["met"].as_bool()),
        ));
    }
    out.push_str("\n## Repair-start denominator (latest receipt)\n\nExcluded cases are counted, never dropped. `already_gripped` and `terminal_no_action` need no repair, `honest_abstention` is an honest unknown, `true_failure` is a reported gap that did not start, and `instrument_failure` did not run.\n\n");
    for row in rs["by_language"].as_array().into_iter().flatten() {
        let language = row["language"].as_str().unwrap_or("?");
        if row["class_counts"].is_null() {
            out.push_str(&format!(
                "- {language}: case classes not measured in this receipt (raw {}/{}); gaps-only rate not measured.\n",
                row["started"], row["cases"]
            ));
            continue;
        }
        let counts = &row["class_counts"];
        let parts: Vec<String> = CASE_CLASSES
            .iter()
            .map(|name| format!("{name} {}", counts[name]))
            .collect();
        out.push_str(&format!(
            "- {language}: {} of {} case(s) excluded from the gaps denominator; {}\n",
            row["excluded_from_gaps"],
            row["cases"],
            parts.join(", ")
        ));
    }
    let p = &n["first_useful_result_p50_ms"];
    out.push_str(&format!(
        "| First useful result, p50 of `ripr check` | {} | under {} ms | {} |\n",
        p["value"]
            .as_f64()
            .map_or("not measured".to_string(), |v| format!("{v:.0} ms")),
        p["bar"].as_f64().unwrap_or(0.0),
        state(p["met"].as_bool()),
    ));
    let a = &n["agent_fix_success_rate"];
    out.push_str(&format!(
        "| Agent fix success | {} | at least {} | {} |\n",
        absent_text(&a["value"], &a["source_status"], pct),
        pct(a["bar"].as_f64().unwrap_or(0.0)),
        state(a["met"].as_bool()),
    ));
    let f = &n["false_actionable_rate"];
    for row in f["by_language"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            "| False-actionable rate, {} verdict corpus | {} | at most {} | {} |\n",
            row["language"].as_str().unwrap_or("?"),
            absent_text(&row["value"], &row["source_status"], pct),
            pct(f["bar"].as_f64().unwrap_or(0.0)),
            state(row["met"].as_bool()),
        ));
    }
    out.push_str(
        "\n## Trend (newest first, raw cohort starts/cases)\n\n| Date | Rust | Python | TypeScript | p50 check | Source |\n|---|---|---|---|---|---|\n",
    );
    for row in page["trend"].as_array().into_iter().flatten() {
        let cell = |language: &str| {
            let entry = &row["by_language"][language];
            if entry.is_null() {
                "-".to_string()
            } else {
                format!("{}/{}", entry["started"], entry["cases"])
            }
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} |\n",
            row["date"].as_str().unwrap_or("?"),
            cell("rust"),
            cell("python"),
            cell("typescript"),
            row["check_ms_p50"]
                .as_f64()
                .map_or("-".to_string(), |v| format!("{v:.0} ms")),
            row["source"].as_str().unwrap_or("?"),
        ));
    }
    let gate = &page["gate"];
    out.push_str(&format!(
        "\n## Gate\n\nStatus: **{}**. Floors are raw-cohort regression floors (starts over all cases, tolerance in cases), not 80%-of-gaps floors:",
        gate["status"].as_str().unwrap_or("?"),
    ));
    for row in rs["by_language"].as_array().into_iter().flatten() {
        out.push_str(&format!(
            " {} {} (±{});",
            row["language"].as_str().unwrap_or("?"),
            row["floor_starts"],
            row["tolerance_cases"],
        ));
    }
    out.push('\n');
    for failure in gate["failures"].as_array().into_iter().flatten() {
        out.push_str(&format!("- {}\n", failure.as_str().unwrap_or("?")));
    }
    for row in rs["by_language"].as_array().into_iter().flatten() {
        if let Some(raise) = row["raise_floor_to"].as_u64() {
            out.push_str(&format!(
                "- {} beats its floor; raise `floor_starts` to {raise} in `{BARS_PATH}` in the change that earned it.\n",
                row["language"].as_str().unwrap_or("?"),
            ));
        }
    }
    out.push_str("\n## What this does not say\n\n");
    for line in page["non_claims"].as_array().into_iter().flatten() {
        out.push_str(&format!("- {}\n", line.as_str().unwrap_or("?")));
    }
    out
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let options = parse_options(args)?;
    let root = workspace_root()?;
    let mut dirs = vec![root.join(SEED_DIR)];
    let mut current = None;
    if let Some(extra) = &options.receipts {
        dirs.push(extra.clone());
    }
    if let Some(ripr) = &options.ripr {
        let date = match &options.date {
            Some(date) => date.clone(),
            None => today_utc()?,
        };
        let work = options
            .work_dir
            .clone()
            .unwrap_or_else(|| root.join("target/ripr/repair-start"));
        // Cases run in their own directories, so a relative path must be resolved first.
        let ripr = fs::canonicalize(ripr)
            .map_err(|error| format!("--ripr {}: {error}", ripr.display()))?;
        let receipt = build_receipt(&ripr, &date, &work)?;
        let body = serde_json::to_string_pretty(&receipt)
            .map_err(|error| format!("serialize receipt: {error}"))?;
        let name = format!("repair-start-{date}.json");
        crate::write_report(&name, &format!("{body}\n"))?;
        if let Some(extra) = &options.receipts {
            fs::create_dir_all(extra)
                .map_err(|error| format!("create {}: {error}", extra.display()))?;
            fs::write(extra.join(&name), format!("{body}\n"))
                .map_err(|error| format!("write receipt: {error}"))?;
        } else {
            dirs.push(root.join("target/ripr/reports"));
        }
        current = Some(receipt);
    } else if options.receipts.is_none() {
        dirs.push(root.join("target/ripr/reports"));
    }
    let receipts = load_receipts(&dirs, current.as_ref())?;
    let bars = read_json(&root.join(BARS_PATH))?;
    let dx = options
        .dx_scoreboard
        .as_deref()
        .map(read_json)
        .transpose()?;
    let evaluation = evaluate(&receipts, &bars, dx.as_ref())?;
    let body = serde_json::to_string_pretty(&evaluation.page)
        .map_err(|error| format!("serialize page: {error}"))?;
    crate::write_report("outcome-page.json", &format!("{body}\n"))?;
    crate::write_report("outcome-page.md", &render_markdown(&evaluation.page))?;
    println!("{}", render_markdown(&evaluation.page));
    if options.gate && !evaluation.failures.is_empty() {
        return Err(format!(
            "outcome gate failed:\n  {}\nsee target/ripr/reports/outcome-page.md",
            evaluation.failures.join("\n  ")
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt(date: &str, source: &str, started: u64, failures: Vec<&str>) -> Value {
        json!({
            "schema_version": RECEIPT_SCHEMA, "date": date, "source": source,
            "cases": 68, "started": started + 14, "check_ms_p50": 120.0,
            "by_language": {"rust": {"cases": 24, "started": started}, "python": {"cases": 22, "started": 8}, "typescript": {"cases": 22, "started": 6}},
            "instrument_failures": failures,
        })
    }

    fn bars() -> Value {
        json!({"repair_start_rate": {"bar": 0.8, "by_language": {
            "rust": {"floor_starts": 7, "tolerance_cases": 1, "expected_cases": 24},
            "python": {"floor_starts": 8, "tolerance_cases": 1, "expected_cases": 22},
            "typescript": {"floor_starts": 6, "tolerance_cases": 1, "expected_cases": 22}}}})
    }

    fn by_date(items: Vec<Value>) -> BTreeMap<String, Value> {
        items
            .into_iter()
            .map(|r| (r["date"].as_str().unwrap_or("").to_string(), r))
            .collect()
    }

    #[test]
    fn a_language_that_stops_starting_fails_alone() -> Result<(), String> {
        let mut r = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        r["by_language"]["python"]["started"] = json!(6);
        let e = evaluate(&by_date(vec![r]), &bars(), None)?;
        assert_eq!(e.failures.len(), 1);
        assert!(e.failures[0].contains("python repair-start regression"));
        Ok(())
    }

    #[test]
    fn a_measured_receipt_missing_a_gated_language_fails() -> Result<(), String> {
        let mut r = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        r["by_language"] = json!({"rust": {"cases": 24, "started": 7}});
        let e = evaluate(&by_date(vec![r]), &bars(), None)?;
        assert!(e.failures.iter().any(|f| f.contains("no python cases ran")));
        Ok(())
    }

    #[test]
    fn manual_seed_without_by_language_counts_as_rust_only() -> Result<(), String> {
        let seed = json!({"schema_version": RECEIPT_SCHEMA, "date": "2026-11-02", "source": "manual_harness", "cases": 24, "started": 7, "instrument_failures": []});
        assert_eq!(language_counts(&seed, "rust"), Some((24, 7)));
        assert_eq!(language_counts(&seed, "python"), None);
        let e = evaluate(&by_date(vec![seed]), &bars(), None)?;
        assert!(e.failures.is_empty());
        Ok(())
    }

    #[test]
    fn a_truncated_case_set_fails_and_a_missing_floor_is_an_error() -> Result<(), String> {
        let mut r = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        r["by_language"]["rust"]["cases"] = json!(10);
        let e = evaluate(&by_date(vec![r]), &bars(), None)?;
        assert!(e.failures.iter().any(|f| f.contains("pinned set has 24")));
        let mut broken = bars();
        broken["repair_start_rate"]["by_language"]["python"] = json!({"floor_start": 8});
        let result = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 7, vec![])]),
            &broken,
            None,
        );
        assert!(matches!(result, Err(m) if m.contains("no integer `floor_starts` for python")));
        let mut no_expected = bars();
        no_expected["repair_start_rate"]["by_language"]["typescript"] =
            json!({"floor_starts": 6, "tolerance_cases": 1});
        let result = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 7, vec![])]),
            &no_expected,
            None,
        );
        assert!(
            matches!(result, Err(m) if m.contains("no integer `expected_cases` for typescript"))
        );
        let mut over = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        over["by_language"]["python"]["started"] = json!(30);
        let e = evaluate(&by_date(vec![over]), &bars(), None)?;
        assert!(
            e.failures
                .iter()
                .any(|f| f.contains("python repair-start regression"))
        );
        let mut short = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        short["by_language"]["typescript"]["cases"] = json!(5);
        let e = evaluate(&by_date(vec![short]), &bars(), None)?;
        assert!(
            e.failures
                .iter()
                .any(|f| f.contains("typescript ran 5 case(s)"))
        );
        Ok(())
    }

    #[test]
    fn a_built_case_puts_the_change_on_a_branch_off_main() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("outcome-build-case-{}", std::process::id()));
        let case = json!({"base": {"a.txt": "one\n"}, "change": {"a.txt": "two\n"}});
        let built = build_case(&dir, &case);
        let read = |path: &str| fs::read_to_string(dir.join(path)).map(|t| t.trim().to_string());
        let head = read(".git/HEAD");
        let main = read(".git/refs/heads/main");
        let change = read(".git/refs/heads/change");
        let worktree = read("a.txt");
        let _ = fs::remove_dir_all(&dir);
        built?;
        assert_eq!(head.map_err(|e| e.to_string())?, "ref: refs/heads/change");
        let (main, change) = (
            main.map_err(|e| e.to_string())?,
            change.map_err(|e| e.to_string())?,
        );
        assert_ne!(main, change, "the change must be a commit beyond main");
        assert_eq!(worktree.map_err(|e| e.to_string())?, "two");
        Ok(())
    }

    #[test]
    fn civil_date_matches_known_days() {
        assert_eq!(civil_date(0), "1970-01-01");
        assert_eq!(civil_date(20_453), "2025-12-31");
        assert_eq!(civil_date(20_514), "2026-03-02");
        assert_eq!(civil_date(20_761), "2026-11-04");
    }

    #[test]
    fn date_validation_rejects_shapes() {
        assert!(valid_date("2026-11-04"));
        assert!(!valid_date("2026-1-4"));
        assert!(!valid_date("26-11-04"));
        assert!(!valid_date("2026-11-0x"));
    }

    #[test]
    fn regression_within_tolerance_passes_and_beyond_fails() {
        let within = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 6, vec![])]),
            &bars(),
            None,
        );
        assert!(matches!(within, Ok(e) if e.failures.is_empty()));
        let beyond = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 5, vec![])]),
            &bars(),
            None,
        );
        assert!(
            matches!(beyond, Ok(e) if e.failures.len() == 1 && e.failures[0].contains("repair-start regression"))
        );
    }

    #[test]
    fn broken_instrument_fails_even_when_starts_hold() {
        let result = evaluate(
            &by_date(vec![receipt(
                "2026-11-04",
                "xtask_measure",
                9,
                vec!["arith: command timed out"],
            )]),
            &bars(),
            None,
        );
        assert!(
            matches!(result, Ok(e) if e.failures.iter().any(|f| f.contains("instrument failure")))
        );
    }

    #[test]
    fn earlier_dates_do_not_gate_and_trend_is_newest_first() -> Result<(), String> {
        let receipts = by_date(vec![
            receipt("2026-11-01", "manual_harness", 2, vec![]),
            receipt("2026-11-03", "xtask_measure", 8, vec![]),
        ]);
        let e = evaluate(&receipts, &bars(), None)?;
        assert!(e.failures.is_empty());
        assert_eq!(e.page["trend"][0]["date"], json!("2026-11-03"));
        assert_eq!(
            e.page["numbers"]["repair_start_rate"]["by_language"][0]["raise_floor_to"],
            json!(8)
        );
        Ok(())
    }

    #[test]
    fn missing_dx_report_is_not_measured_not_zero() -> Result<(), String> {
        let e = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 7, vec![])]),
            &bars(),
            None,
        )?;
        assert_eq!(
            e.page["numbers"]["agent_fix_success_rate"]["value"],
            Value::Null
        );
        assert_eq!(
            e.page["numbers"]["agent_fix_success_rate"]["met"],
            Value::Null
        );
        assert!(render_markdown(&e.page).contains("not measured"));
        Ok(())
    }

    #[test]
    fn dx_not_measured_status_hides_a_stale_value() {
        let report = json!({"metrics": [
            {"id": "agent.fix_success_rate", "status": "not_measured", "value": 1.0},
            {"id": "trust.verdict_corpus_false_actionable", "status": "meets_target", "value": 0.0},
        ]});
        assert_eq!(dx_metric(&report, "agent.fix_success_rate"), None);
        assert_eq!(
            dx_metric(&report, "trust.verdict_corpus_false_actionable"),
            Some(0.0)
        );
    }

    #[test]
    fn a_failed_source_row_with_a_value_is_not_established() -> Result<(), String> {
        let dx = json!({"metrics": [
            {"id": "agent.fix_success_rate", "status": "failed", "value": 1.0},
            {"id": "trust.verdict_corpus_false_actionable", "status": "incomplete", "value": 0.0},
            {"id": "trust.verdict_corpus_python_false_actionable", "status": "meets_target", "value": 0.0},
        ]});
        let e = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 7, vec![])]),
            &bars(),
            Some(&dx),
        )?;
        let agent = &e.page["numbers"]["agent_fix_success_rate"];
        assert_eq!(agent["value"], Value::Null);
        assert_eq!(agent["met"], Value::Null);
        assert_eq!(agent["source_status"], json!("failed"));
        let page = render_markdown(&e.page);
        assert!(page.contains("| Agent fix success | not established (source row failed) |"));
        assert!(!page.contains("| Agent fix success | 100.0% |"));
        // The complete positive case still reads as met.
        let python = &e.page["numbers"]["false_actionable_rate"]["by_language"][2];
        assert_eq!(python["met"], json!(true));
        let rust = &e.page["numbers"]["false_actionable_rate"]["by_language"][0];
        assert_eq!(rust["met"], Value::Null);
        Ok(())
    }

    #[test]
    fn measured_receipt_beats_manual_seed_for_the_same_date() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("outcome-page-test-{}", std::process::id()));
        let seed = dir.join("seed");
        let live = dir.join("live");
        let io = |e: std::io::Error| e.to_string();
        fs::create_dir_all(&seed).map_err(io)?;
        fs::create_dir_all(&live).map_err(io)?;
        let write = |p: PathBuf, v: Value| fs::write(p, v.to_string()).map_err(|e| e.to_string());
        write(
            seed.join("a.json"),
            receipt("2026-11-02", "manual_harness", 7, vec![]),
        )?;
        write(
            live.join("a.json"),
            receipt("2026-11-02", "xtask_measure", 8, vec![]),
        )?;
        let loaded = load_receipts(&[live.clone(), seed.clone()], None);
        let _ = fs::remove_dir_all(&dir);
        let loaded = loaded?;
        assert_eq!(loaded["2026-11-02"]["started"], json!(22));
        Ok(())
    }

    #[test]
    fn fresh_measurement_owns_its_date_and_conflicting_history_refuses() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("outcome-current-test-{}", std::process::id()));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let fresh = receipt("2026-11-04", "xtask_measure", 5, vec![]);
        let stale = receipt("2026-11-04", "xtask_measure", 9, vec![]);
        for (name, value) in [
            ("repair-start-2026-11-04.json", &fresh),
            ("z-stale.json", &stale),
        ] {
            fs::write(dir.join(name), value.to_string()).map_err(|e| e.to_string())?;
        }
        let loaded = load_receipts(std::slice::from_ref(&dir), Some(&fresh));
        let conflict = load_receipts(std::slice::from_ref(&dir), None);
        let _ = fs::remove_dir_all(&dir);
        let loaded = loaded?;
        assert_eq!(loaded["2026-11-04"], fresh);
        assert!(
            evaluate(&loaded, &bars(), None)?
                .failures
                .iter()
                .any(|f| f.contains("rust repair-start regression"))
        );
        assert!(
            matches!(conflict, Err(message) if message.contains("conflicting measured receipts"))
        );
        Ok(())
    }

    #[test]
    fn summarize_counts_actionable_and_instrument_failures() {
        let rows = vec![
            json!({"id": "a", "started": true, "check_ms": 100.0, "next_action": "inspect_details"}),
            json!({"id": "b", "started": false, "check_ms": 300.0, "next_action": "inspect_details"}),
            json!({"id": "c", "started": false, "check_ms": 200.0, "instrument_failure": "boom"}),
            json!({"id": "d", "language": "python", "instrument_failure": "boom"}),
        ];
        let r = summarize("2026-11-04", "ripr 0.0.0", &rows);
        assert_eq!(r["started"], json!(1));
        assert_eq!(r["not_ready"], json!(3));
        assert_eq!(r["actionable_cases"], json!(2));
        assert_eq!(r["actionable_started"], json!(1));
        assert_eq!(r["check_ms_p50"], json!(200.0));
        assert_eq!(r["instrument_failures"], json!(["c: boom", "d: boom"]));
        assert_eq!(r["by_language"]["python"]["cases"], json!(1));
        assert_eq!(r["by_language"]["python"]["started"], json!(0));
    }

    #[test]
    fn summarize_classifies_each_class_and_reports_both_denominators() {
        let rows = vec![
            json!({"id": "gap-ok", "language": "rust", "started": true, "classes": ["weakly_exposed"], "next_action": "inspect_details"}),
            json!({"id": "gap-missed", "language": "rust", "started": false, "classes": ["reachable_unrevealed"], "next_action": "inspect_details"}),
            json!({"id": "gripped", "language": "rust", "started": false, "classes": ["exposed"], "next_action": "terminal_no_action"}),
            json!({"id": "no-finding", "language": "rust", "started": false, "classes": [], "next_action": "terminal_no_action"}),
            json!({"id": "limited", "language": "python", "started": false, "classes": ["static_unknown"], "next_action": "unsupported_or_limited"}),
            json!({"id": "broken", "language": "python", "started": false, "next_action": "inspect_details", "instrument_failure": "boom"}),
            json!({"id": "gap-ok-ts", "language": "typescript", "started": true, "classes": ["weakly_exposed"], "next_action": "inspect_details"}),
            json!({"id": "needs-scope", "language": "typescript", "started": false, "classes": [], "next_action": "satisfy_prerequisite"}),
        ];
        let r = summarize("2026-11-04", "ripr 0.0.0", &rows);
        assert_eq!(r["cases"], json!(8));
        assert_eq!(r["started"], json!(2));
        assert_eq!(r["raw_rate"], json!(0.25));
        // Only inspect_details without an instrument failure is a reported gap.
        assert_eq!(r["actionable_cases"], json!(3));
        assert_eq!(r["actionable_started"], json!(2));
        assert_eq!(r["gaps_rate"], json!(2.0 / 3.0));
        assert_eq!(r["excluded_from_gaps"], json!(5));
        let counts = &r["class_counts"];
        assert_eq!(counts["reported_gap_started"], json!(2));
        assert_eq!(counts["true_failure"], json!(1));
        assert_eq!(counts["already_gripped"], json!(1));
        assert_eq!(counts["terminal_no_action"], json!(1));
        assert_eq!(counts["honest_abstention"], json!(1));
        assert_eq!(counts["instrument_failure"], json!(1));
        assert_eq!(counts["other_no_action"], json!(1));
        let total: u64 = CASE_CLASSES
            .iter()
            .map(|name| counts[name].as_u64().unwrap_or(0))
            .sum();
        assert_eq!(total, 8, "every case is classified exactly once");
        assert_eq!(r["by_language"]["rust"]["actionable_cases"], json!(2));
        assert_eq!(r["by_language"]["rust"]["actionable_started"], json!(1));
        assert_eq!(r["by_language"]["python"]["actionable_cases"], json!(0));
        assert_eq!(
            r["by_language"]["python"]["class_counts"]["honest_abstention"],
            json!(1)
        );
        assert_eq!(r["rows"][0]["case_class"], Value::Null);
        assert_eq!(case_class(&rows[2]), "already_gripped");
        assert_eq!(case_class(&rows[5]), "instrument_failure");
    }

    #[test]
    fn evaluate_bars_the_gaps_rate_and_keeps_the_raw_floor_gate() -> Result<(), String> {
        let mut r = receipt("2026-11-04", "xtask_measure", 7, vec![]);
        // Raw 7/24 is far below 80%, but 9/10 reported gaps start: bar met.
        r["by_language"]["rust"]["actionable_cases"] = json!(10);
        r["by_language"]["rust"]["actionable_started"] = json!(9);
        r["by_language"]["rust"]["class_counts"] = json!({
            "reported_gap_started": 9, "true_failure": 1, "already_gripped": 5,
            "terminal_no_action": 4, "honest_abstention": 5, "instrument_failure": 0,
            "other_started": 0, "other_no_action": 0,
        });
        let e = evaluate(&by_date(vec![r.clone()]), &bars(), None)?;
        let rust = &e.page["numbers"]["repair_start_rate"]["by_language"][0];
        assert_eq!(rust["value"], json!(0.9));
        assert_eq!(rust["met"], json!(true));
        assert_eq!(rust["raw_value"], json!(7.0 / 24.0));
        assert_eq!(rust["excluded_from_gaps"], json!(14));
        let page = render_markdown(&e.page);
        assert!(page.contains("90.0% (9/10 reported gaps); raw cohort 29.2% (7/24)"));
        assert!(page.contains("already_gripped 5"));
        assert!(page.contains("true_failure 1"));
        // Inverse: raw starts can beat the floor while gaps miss the bar.
        r["by_language"]["rust"]["actionable_started"] = json!(1);
        let e = evaluate(&by_date(vec![r]), &bars(), None)?;
        let rust = &e.page["numbers"]["repair_start_rate"]["by_language"][0];
        assert_eq!(rust["met"], json!(false));
        assert!(
            e.failures.is_empty(),
            "the 80% bar is displayed, the raw floor is the gate: {:?}",
            e.failures
        );
        Ok(())
    }

    #[test]
    fn legacy_receipt_without_actionable_counts_is_not_measured_not_raw() -> Result<(), String> {
        let e = evaluate(
            &by_date(vec![receipt("2026-11-04", "xtask_measure", 7, vec![])]),
            &bars(),
            None,
        )?;
        let rust = &e.page["numbers"]["repair_start_rate"]["by_language"][0];
        assert_eq!(rust["value"], Value::Null);
        assert_eq!(rust["met"], Value::Null);
        assert_eq!(rust["raw_value"], json!(7.0 / 24.0));
        assert!(render_markdown(&e.page).contains("not measured; raw cohort 29.2% (7/24)"));
        Ok(())
    }

    #[test]
    fn pinned_cases_and_bars_parse() -> Result<(), String> {
        let root = workspace_root()?;
        let cases = read_json(&root.join(CASES_PATH));
        let cases = cases?;
        let list = cases["cases"].as_array().map_or(0, Vec::len);
        assert_eq!(list, 68);
        let of = |language: &str| {
            cases["cases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["language"] == json!(language))
                .count()
        };
        assert_eq!((of("rust"), of("python"), of("typescript")), (24, 22, 22));
        for case in cases["cases"].as_array().into_iter().flatten() {
            assert!(case["base"].as_object().is_some_and(|m| !m.is_empty()));
            assert_ne!(
                case["base"], case["change"],
                "{} must change something",
                case["id"]
            );
        }
        let bars = read_json(&root.join(BARS_PATH));
        assert!(
            matches!(bars, Ok(b) if b["repair_start_rate"]["by_language"]["typescript"]["floor_starts"].is_u64())
        );
        Ok(())
    }
}
