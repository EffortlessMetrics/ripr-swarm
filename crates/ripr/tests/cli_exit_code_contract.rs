//! Every catalogued command keeps the shared 0/2 usage exit contract
//! (docs/EXIT_CODES.md; RIPR-SPEC-0190).
//!
//! CI scripts and agents branch on the exit status alone: `0` completed, `2`
//! could not complete, `3` a typed decision or refusal. The per-command
//! decision paths have their own tests; this one asks the real binary the two
//! questions every command must answer the same way, for every row
//! `ripr help --json` publishes, so a new command cannot drift:
//!
//! - `<path> --help` exits `0` with the help on stdout and nothing on stderr;
//! - `<path> --zz-not-a-flag` exits `2`, names the token on stderr, and keeps
//!   stdout empty; under the row's own JSON spelling stdout carries one
//!   `cli_refusal` document instead, with the same exit;
//! - the observed codes are the ones the row's `exit` object declares.

use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

const UNKNOWN_FLAG: &str = "--zz-not-a-flag";

/// Run outside any checkout so no command can read or write repository state.
fn scratch() -> Result<PathBuf, String> {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("cli-exit-code-contract");
    std::fs::create_dir_all(&dir).map_err(|error| format!("create {}: {error}", dir.display()))?;
    Ok(dir)
}

fn run_ripr(dir: &PathBuf, args: &[&str]) -> Result<Output, String> {
    Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(args)
        .current_dir(dir)
        .env_remove("RIPR_QUIET")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("failed to run ripr {args:?}: {error}"))
}

fn catalog(dir: &PathBuf) -> Result<Vec<Value>, String> {
    let output = run_ripr(dir, &["help", "--json"])?;
    if output.status.code() != Some(0) {
        return Err(format!("help --json exited {:?}", output.status));
    }
    let document: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("help --json is not JSON: {error}"))?;
    document["commands"]
        .as_array()
        .cloned()
        .ok_or_else(|| "help --json has no commands array".to_string())
}

/// The code a row declares for "could not complete". `gate evaluate`,
/// `gate check` and `reports ci-packet` name that state `config_error`.
fn declared_failure_code(row: &Value) -> Option<i64> {
    let exit = &row["exit"];
    exit["could_not_complete"]
        .as_i64()
        .or_else(|| exit["config_error"].as_i64())
}

fn path_args(path: &str) -> Vec<&str> {
    path.split(' ').collect()
}

#[test]
fn every_catalogued_command_exits_zero_for_help_and_two_for_an_unknown_flag() -> Result<(), String>
{
    let dir = scratch()?;
    let rows = catalog(&dir)?;
    let mut violations = Vec::new();
    let mut checked = Vec::new();
    let mut json_checked = Vec::new();
    for row in &rows {
        let path = row["path"].as_str().ok_or("catalog row without path")?;

        if row["exit"]["completed"].as_i64() != Some(0) {
            violations.push(format!("{path}: exit.completed is not 0: {}", row["exit"]));
        }
        if declared_failure_code(row) != Some(2) {
            violations.push(format!(
                "{path}: exit object does not declare could-not-complete as 2: {}",
                row["exit"]
            ));
        }

        let mut help = path_args(path);
        help.push("--help");
        let output = run_ripr(&dir, &help)?;
        if output.status.code() != Some(0) || output.stdout.is_empty() || !output.stderr.is_empty()
        {
            violations.push(format!(
                "{path} --help: want exit 0, help on stdout, empty stderr; got {:?}, {} stdout bytes, stderr {:?}",
                output.status.code(),
                output.stdout.len(),
                String::from_utf8_lossy(&output.stderr)
            ));
        }

        let mut unknown = path_args(path);
        unknown.push(UNKNOWN_FLAG);
        let output = run_ripr(&dir, &unknown)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() != Some(2)
            || !output.stdout.is_empty()
            || !stderr.starts_with("ripr: ")
            || !stderr.contains(UNKNOWN_FLAG)
        {
            violations.push(format!(
                "{path} {UNKNOWN_FLAG}: want exit 2, empty stdout, `ripr:` stderr naming the token; got {:?}, stdout {:?}, stderr {stderr:?}",
                output.status.code(),
                String::from_utf8_lossy(&output.stdout)
            ));
        }

        if let Some(spelling) = row["accepts_json_flag"].as_str() {
            let mut json = path_args(path);
            json.push(UNKNOWN_FLAG);
            json.extend(spelling.split(' '));
            let output = run_ripr(&dir, &json)?;
            let document: Option<Value> = serde_json::from_slice(&output.stdout).ok();
            let refused = document.as_ref().is_some_and(|document| {
                document["status"] == "refused"
                    && document["error"]["message"]
                        .as_str()
                        .is_some_and(|message| message.contains(UNKNOWN_FLAG))
            });
            if output.status.code() != Some(2) || !refused {
                violations.push(format!(
                    "{path} {UNKNOWN_FLAG} {spelling}: want exit 2 and one cli_refusal document naming the token; got {:?}, stdout {:?}",
                    output.status.code(),
                    String::from_utf8_lossy(&output.stdout)
                ));
            }
            json_checked.push(path.to_string());
        }
        checked.push(path.to_string());
    }

    if !violations.is_empty() {
        return Err(format!(
            "{} exit-contract violations:\n{}",
            violations.len(),
            violations.join("\n")
        ));
    }
    // Keep the subjects: an empty or shrunken catalog must not pass vacuously.
    for expected in [
        "check",
        "diff",
        "doctor",
        "gate evaluate",
        "gate check",
        "agent card",
        "agent verify",
        "receipt check",
        "repair",
        "continue",
        "config validate",
        "reports ci-packet",
    ] {
        if !checked.iter().any(|path| path == expected) {
            return Err(format!("{expected} was not checked; checked: {checked:?}"));
        }
    }
    for expected in ["check", "doctor", "agent card", "repair"] {
        if !json_checked.iter().any(|path| path == expected) {
            return Err(format!(
                "{expected} JSON refusal was not checked; checked: {json_checked:?}"
            ));
        }
    }
    if checked.len() < 90 {
        return Err(format!(
            "only {} catalogued commands were checked",
            checked.len()
        ));
    }
    Ok(())
}

/// The exit kinds orchestrators branch on stay closed: only the rows the
/// docs name may declare a `3`, and every `3` they declare is the shared
/// decision/refusal code.
#[test]
fn only_documented_commands_declare_a_decision_exit() -> Result<(), String> {
    let dir = scratch()?;
    let rows = catalog(&dir)?;
    let mut declares_three = Vec::new();
    for row in &rows {
        let path = row["path"].as_str().ok_or("catalog row without path")?;
        let exit = row["exit"]
            .as_object()
            .ok_or_else(|| format!("{path}: exit is not an object"))?;
        let threes: Vec<&String> = exit
            .iter()
            .filter(|(_, value)| value.as_i64() == Some(3))
            .map(|(key, _)| key)
            .collect();
        let others: Vec<String> = exit
            .iter()
            .filter_map(|(key, value)| {
                value
                    .as_i64()
                    .filter(|code| ![0, 2, 3].contains(code))
                    .map(|code| format!("{key}={code}"))
            })
            .collect();
        if !others.is_empty() {
            return Err(format!(
                "{path}: exit declares codes outside 0/2/3: {others:?}"
            ));
        }
        if !threes.is_empty() {
            declares_three.push(path.to_string());
        }
    }
    declares_three.sort();
    let mut expected = vec![
        "agent card",
        "agent packet",
        "agent repair",
        "agent start",
        "agent status",
        "agent stub",
        "agent verify",
        "agent verify-execute",
        "continue",
        "doctor",
        "gate check",
        "gate evaluate",
        "repair",
        "reports ci-packet",
        "status",
    ];
    expected.sort_unstable();
    if declares_three != expected {
        return Err(format!(
            "commands declaring exit 3 changed; update docs/EXIT_CODES.md and this list together.\n got: {declares_three:?}\nwant: {expected:?}"
        ));
    }
    Ok(())
}

/// #17735: a non-UTF-8 argument (a legal legacy-encoded file name on Unix)
/// is refused as ordinary usage with exit 2, never the internal-error panic
/// report and backtrace `std::env::args()` produced.
#[cfg(unix)]
#[test]
fn a_non_utf8_argument_is_refused_as_usage_not_a_panic() -> Result<(), String> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let dir = scratch()?;
    for args in [
        vec![
            OsString::from("check"),
            OsString::from("--diff"),
            OsString::from_vec(b"bad\xff.diff".to_vec()),
        ],
        vec![OsString::from_vec(b"chec\xff".to_vec())],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
            .args(&args)
            .current_dir(&dir)
            .env("RUST_BACKTRACE", "1")
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("failed to run ripr {args:?}: {error}"))?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{args:?}: stdout must stay empty");
        assert!(stderr.contains("is not valid UTF-8"), "{stderr}");
        assert!(stderr.contains("Pass a UTF-8 spelling instead"), "{stderr}");
        assert!(!stderr.contains("internal error"), "{stderr}");
        assert!(!stderr.contains("backtrace"), "{stderr}");
    }
    Ok(())
}
