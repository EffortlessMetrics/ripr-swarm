//! Run the PR staleness watchdog's sweep against a fake `gh` (#10136).
//!
//! A conflicting PR has no synthetic merge ref for legacy qualification; an
//! explicit H request can report admission without proving G. The scheduled
//! sweep owns supplemental conflict feedback after companion retirement (#14500)
//! and observes every installed native PR request interface. It must
//! write only for same-repo, non-draft, labeled, dirty heads that this
//! repository's actions bot has not already flagged, and clear only its own
//! earlier failure. The fake `gh` serves fixtures through the real `jq`.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const WORKFLOW: &str = ".github/workflows/pr-staleness-watchdog.yml";
const OURS_FAILURE: &str = r#"[{"context":"merge-ready conflict","state":"failure","creator":{"login":"github-actions[bot]"}}]"#;
const RESULT_JOB: &str = r#"{"total_count":1,"jobs":[{"id":278,"run_id":277,"run_attempt":2,"head_sha":"{head}","name":"Ripr Rust Small Result","check_run_url":"https://api.github.com/repos/o/r/check-runs/278"}]}"#;
const RESULT_CHECK: &str =
    r#"{"id":278,"name":"Ripr Rust Small Result","head_sha":"{head}","check_suite":{"id":277}}"#;
const RESULT_SUITE: &str = r#"{"total_count":1,"check_runs":[{"name":"Ripr Rust Small Result","head_sha":"{head}","check_suite":{"id":277}}]}"#;

const FAKE_GH: &str = r#"#!/bin/bash
set -o pipefail
printf 'CALL %s\n' "$*" >> "$FAKE_DIR/log"
expr=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [ "${args[$i]}" = "--jq" ] && expr="${args[$((i + 1))]}"
done
serve() { if [ -f "$1" ]; then jq -r "${expr:-.}" < "$1"; else jq -r "${expr:-.}" <<< "$2"; fi; }
all="$*"
case "$all" in
  *"/pulls?state=open"*)
    if [ -f "$FAKE_DIR/pulls.fail" ]; then echo "invalid character 'u' looking for beginning of value" >&2; exit 1; fi
    serve "$FAKE_DIR/pulls.json" '[]' ;;
  *"/pulls/"*)
    n="${all#*/pulls/}"; n="${n%% *}"
    if [ -f "$FAKE_DIR/pull.$n.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    if [ -f "$FAKE_DIR/pull.$n.later.fail" ] && [ -f "$FAKE_DIR/pull.$n.seen" ]; then echo "HTTP 502" >&2; exit 1; fi
    # A `.later.json` fixture answers every read after the first (lazy mergeability).
    if [ -f "$FAKE_DIR/pull.$n.later.json" ] && [ -f "$FAKE_DIR/pull.$n.seen" ]; then
      serve "$FAKE_DIR/pull.$n.later.json" '{}'
    else
      touch "$FAKE_DIR/pull.$n.seen"; serve "$FAKE_DIR/pull.$n.json" '{}'
    fi ;;
  *"/check-suites/277/check-runs?"*)
    if [ -f "$FAKE_DIR/suite.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    serve "$FAKE_DIR/suite.json" '{"total_count":0,"check_runs":[]}' ;;
  *"/check-suites/"*) echo "Unexpected suite: $all" >&2; exit 1 ;;
  *"/actions/runs/277/attempts/2/jobs?"*)
    if [ -f "$FAKE_DIR/jobs.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    serve "$FAKE_DIR/jobs.json" '{"total_count":0,"jobs":[]}' ;;
  *"/actions/runs/444/attempts/1/jobs?"*)
    serve "$FAKE_DIR/newer.jobs.json" '{"total_count":0,"jobs":[]}' ;;
  *"/actions/runs/"*) echo "Unexpected run or attempt: $all" >&2; exit 1 ;;
  *"/check-runs/278"*) serve "$FAKE_DIR/result.json" '{}' ;;
  *"/check-runs"*) sha="${all#*/commits/}"; sha="${sha%%/*}"
    serve "$FAKE_DIR/checks.$sha.json" '{"check_runs":[]}' ;;
  *"/workflows/routed-rust.yml/runs"*)
    # A `.later.json` fixture answers every look after the first (delayed run visibility).
    sha="${all#*head_sha=}"; sha="${sha%%&*}"
    # The native event filter really excludes dispatch rows; a fixture must not
    # let a restored legacy-only query appear to observe the new interface.
    if [[ "$all" == *"event=pull_request"* ]]; then
      event_filter='[.workflow_runs[] | select(.event != "pull_request")] as $excluded | .workflow_runs -= $excluded | .total_count -= ($excluded | length)'
    else
      event_filter='.'
    fi
    if [ -f "$FAKE_DIR/runs.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    if [ -f "$FAKE_DIR/runs.later.fail" ] && [ -f "$FAKE_DIR/runs.seen" ]; then
      echo "HTTP 502" >&2; exit 1
    elif [ -f "$FAKE_DIR/runs.later.json" ] && [ -f "$FAKE_DIR/runs.seen" ]; then
      serve "$FAKE_DIR/runs.later.json" '{"total_count":0,"workflow_runs":[]}' | jq "$event_filter"
    else
      touch "$FAKE_DIR/runs.seen"; serve "$FAKE_DIR/runs.$sha.json" '{"total_count":0,"workflow_runs":[]}' | jq "$event_filter"
    fi ;;
  *"/statuses?"*) sha="${all#*/commits/}"; sha="${sha%%/*}"
    if [ -f "$FAKE_DIR/statuses.$sha.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    serve "$FAKE_DIR/statuses.$sha.json" '[]' ;;
  *"/comments?"*)
    n="${all#*/issues/}"; n="${n%%/*}"
    if [ -f "$FAKE_DIR/comments.$n.fail" ]; then echo "HTTP 502" >&2; exit 1; fi
    serve "$FAKE_DIR/comments.json" '[]' ;;
esac
"#;

#[derive(Clone, Copy)]
enum RequestClass {
    Legacy,
    Admission,
    History,
}

impl RequestClass {
    fn event(self) -> &'static str {
        match self {
            Self::Legacy => "pull_request",
            Self::Admission | Self::History => "workflow_dispatch",
        }
    }

    fn title(self, number: u32, sha: &str) -> String {
        match self {
            Self::Legacy => format!("Merge-ready request {sha}"),
            Self::Admission => format!("PR admission {number} {sha}"),
            Self::History => format!("History sync {number} {sha}"),
        }
    }
}

fn inventory(rows: &[String]) -> String {
    format!(
        r#"{{"total_count":{},"workflow_runs":[{}]}}"#,
        rows.len(),
        rows.join(",")
    )
}

struct Pr {
    number: u32,
    draft: bool,
    labeled: bool,
    history: bool,
    request_class: RequestClass,
    repo: &'static str,
    state: &'static str,
    prior_statuses: &'static str,
    marker_comment: bool,
    moved: bool,
    later_state: Option<&'static str>,
    covered: bool,
    in_flight: bool,
    completed_run: bool,
    suite: Option<&'static str>,
    jobs: Option<&'static str>,
    result: Option<&'static str>,
    association: Option<&'static str>,
    runs_response: Option<String>,
    fresh: bool,
    late_run: Option<&'static str>,
    late_runs_response: Option<String>,
    late_fail: bool,
    renewed: bool,
    withdrawn: Option<&'static str>,
    late_withdrawn: Option<&'static str>,
    late_pull_fail: bool,
    comments_fail: bool,
    head_of: Option<u32>,
    status_fail: bool,
    pull_fail: bool,
    runs_fail: bool,
}

impl Pr {
    fn dirty(number: u32) -> Self {
        Self {
            number,
            draft: false,
            labeled: true,
            history: false,
            request_class: RequestClass::Legacy,
            repo: "o/r",
            state: "dirty",
            prior_statuses: "[]",
            marker_comment: false,
            moved: false,
            later_state: None,
            covered: false,
            in_flight: false,
            completed_run: false,
            suite: None,
            jobs: None,
            result: None,
            association: None,
            runs_response: None,
            fresh: false,
            late_run: None,
            late_runs_response: None,
            late_fail: false,
            renewed: false,
            withdrawn: None,
            late_withdrawn: None,
            late_pull_fail: false,
            comments_fail: false,
            head_of: None,
            status_fail: false,
            pull_fail: false,
            runs_fail: false,
        }
    }
    fn sha(&self) -> String {
        format!("{:040x}", self.head_of.unwrap_or(self.number))
    }

    fn runs(&self, status: &str) -> String {
        // Include an older exact request and a newer label-metadata run. The watchdog
        // must select suite 277 from the newest exact request regardless of list order.
        inventory(&[
            self.run_row(RequestClass::Legacy, 111, 1, "completed")
                .replace(&format!(r#""number":{}"#, self.number), r#""number":99999"#),
            self.run_row(RequestClass::Legacy, 333, 3, "completed")
                .replace(
                    &RequestClass::Legacy.title(self.number, &self.sha()),
                    "Label metadata 3",
                ),
            self.run_row(self.request_class, 277, 2, status),
        ])
    }

    fn run_row(&self, class: RequestClass, id: u32, run_number: u32, status: &str) -> String {
        let sha = self.sha();
        let target = match class {
            RequestClass::Legacy => format!(r#"[{{"number":{}}}]"#, self.number),
            RequestClass::Admission | RequestClass::History => "[]".to_owned(),
        };
        let association = self.association.unwrap_or(&target);
        let title = class.title(self.number, &sha);
        let event = class.event();
        let branch = format!("b{}", self.number);
        let attempt = if id == 277 { 2 } else { 1 };
        format!(
            r#"{{"id":{id},"run_number":{run_number},"run_attempt":{attempt},"check_suite_id":{id},"status":"{status}","conclusion":null,"head_sha":"{sha}","head_branch":"{branch}","event":"{event}","path":".github/workflows/routed-rust.yml","repository":{{"full_name":"o/r"}},"display_title":"{title}","pull_requests":{association}}}"#
        )
    }

    fn labels(requested: bool, history: bool) -> String {
        let mut labels = Vec::new();
        if requested {
            labels.push(r#"{"name":"merge-ready"}"#);
        }
        if history {
            labels.push(r#"{"name":"history-sync"}"#);
        }
        format!("[{}]", labels.join(","))
    }
}

struct Outcome {
    comments: usize,
    failures: usize,
    successes: usize,
    summary: String,
    log: String,
    stdout: String,
}

#[test]
fn conflict_feedback_keeps_only_the_existing_scheduled_entrypoint() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    assert!(
        !root
            .join(".github/workflows/merge-ready-conflict-notice.yml")
            .exists(),
        "the retired label companion must not keep creating policy-blocked runs",
    );
    let source = fs::read_to_string(root.join(WORKFLOW)).map_err(|e| e.to_string())?;
    let events = source
        .split_once("\non:\n")
        .and_then(|(_, tail)| tail.split_once("\npermissions:\n"))
        .map(|(events, _)| events.trim())
        .ok_or_else(|| "watchdog keeps an explicit event mapping".to_string())?;
    assert_eq!(
        events, "schedule:\n    - cron: \"*/30 * * * *\"\n  workflow_dispatch:",
        "retirement must not add a timer or event to replace the label companion",
    );
    Ok(())
}

fn run_block() -> Result<String, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "xtask package has a repository parent".to_string())?;
    let source = fs::read_to_string(root.join(WORKFLOW)).map_err(|e| e.to_string())?;
    let (_, body) = source
        .split_once("        run: |\n")
        .ok_or_else(|| "workflow keeps a literal run block".to_string())?;
    Ok(body
        .lines()
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Runs the workflow's script block with bash against the fake `gh` under `dir/bin`.
fn spawn_block(dir: &Path, summary_path: &Path) -> Result<std::process::Output, String> {
    Command::new("bash")
        .arg(dir.join("block.sh"))
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("FAKE_DIR", dir)
        .env("GH_TOKEN", "unused")
        .env("REPOSITORY", "o/r")
        .env("REQUIRED_CHECK", "Ripr Rust Small Result")
        .env("GITHUB_STEP_SUMMARY", summary_path)
        .output()
        .map_err(|e| e.to_string())
}

fn run(prs: &[Pr], case: &str) -> Result<Outcome, String> {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("watchdog-conflicts-{}-{case}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).map_err(|e| e.to_string())?;
    let list: Vec<String> = prs
        .iter()
        .map(|pr| {
            let labels = Pr::labels(pr.labeled, pr.history);
            format!(
                r#"{{"number":{},"head":{{"sha":"{}","ref":"b{}","repo":{{"full_name":"{}"}}}},"base":{{"ref":"main"}},"draft":{},"labels":{labels},"updated_at":"{}"}}"#,
                pr.number,
                pr.sha(),
                pr.number,
                pr.repo,
                pr.draft,
                // A far-future stamp stands in for "touched within the grace window".
                if pr.fresh {
                    "2999-01-01T00:00:00Z"
                } else {
                    "2026-01-01T00:00:00Z"
                }
            )
        })
        .collect();
    fs::write(dir.join("pulls.json"), format!("[{}]", list.join(",")))
        .map_err(|e| e.to_string())?;
    for pr in prs {
        if pr.status_fail {
            fs::write(dir.join(format!("statuses.{}.fail", pr.sha())), "")
                .map_err(|e| e.to_string())?;
        }
        if pr.pull_fail {
            fs::write(dir.join(format!("pull.{}.fail", pr.number)), "")
                .map_err(|e| e.to_string())?;
        }
        if pr.runs_fail {
            fs::write(dir.join("runs.fail"), "").map_err(|e| e.to_string())?;
        }
        if pr.late_pull_fail {
            fs::write(dir.join(format!("pull.{}.later.fail", pr.number)), "")
                .map_err(|e| e.to_string())?;
        }
        if pr.comments_fail {
            fs::write(dir.join(format!("comments.{}.fail", pr.number)), "")
                .map_err(|e| e.to_string())?;
        }
        fs::write(
            dir.join(format!("pull.{}.json", pr.number)),
            // `moved` models a push between the list call and the live read.
            format!(
                r#"{{"state":"{}","mergeable_state":{},"head":{{"sha":"{}","ref":"{}","repo":{{"full_name":"{}"}}}},"base":{{"ref":"main"}},"draft":{},"labels":{}}}"#,
                if pr.withdrawn == Some("closed") { "closed" } else { "open" },
                if pr.state == "null" {
                    "null".to_string()
                } else {
                    format!("\"{}\"", pr.state)
                },
                if pr.moved {
                    format!("{:040x}", pr.number + 1000)
                } else {
                    pr.sha()
                },
                if pr.withdrawn == Some("branch") { "different".to_owned() } else { format!("b{}", pr.number) },
                pr.repo,
                // `renewed` models the label or ready state coming back after the list call.
                (pr.draft && !pr.renewed) || pr.withdrawn == Some("draft"),
                Pr::labels((pr.labeled || pr.renewed) && pr.withdrawn != Some("unlabeled"), pr.history)
            ),
        )
        .map_err(|e| e.to_string())?;
        fs::write(
            dir.join(format!("statuses.{}.json", pr.sha())),
            pr.prior_statuses,
        )
        .map_err(|e| e.to_string())?;
        if pr.covered {
            fs::write(
                dir.join(format!("checks.{}.json", pr.sha())),
                r#"{"check_runs":[{"name":"Ripr Rust Small Result"}]}"#,
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(response) = &pr.runs_response {
            fs::write(dir.join(format!("runs.{}.json", pr.sha())), response)
                .map_err(|e| e.to_string())?;
        } else if pr.in_flight || pr.completed_run || pr.covered {
            fs::write(
                dir.join(format!("runs.{}.json", pr.sha())),
                pr.runs(if pr.in_flight {
                    "in_progress"
                } else {
                    "completed"
                }),
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(suite) = pr.suite {
            if suite == "HTTP 502" {
                fs::write(dir.join("suite.fail"), "").map_err(|e| e.to_string())?;
            } else {
                fs::write(dir.join("suite.json"), suite.replace("{head}", &pr.sha()))
                    .map_err(|e| e.to_string())?;
            }
        }
        let jobs = pr.jobs.or(pr.covered.then_some(RESULT_JOB));
        if let Some(jobs) = jobs {
            if jobs == "HTTP 502" {
                fs::write(dir.join("jobs.fail"), "").map_err(|e| e.to_string())?;
            } else {
                fs::write(dir.join("jobs.json"), jobs.replace("{head}", &pr.sha()))
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(result) = pr.result.or(pr.covered.then_some(RESULT_CHECK)) {
            fs::write(dir.join("result.json"), result.replace("{head}", &pr.sha()))
                .map_err(|e| e.to_string())?;
        }
        if pr.late_fail {
            fs::write(dir.join("runs.later.fail"), "").map_err(|e| e.to_string())?;
        }
        if let Some(response) = &pr.late_runs_response {
            fs::write(dir.join("runs.later.json"), response).map_err(|e| e.to_string())?;
        } else if let Some(status) = pr.late_run {
            fs::write(dir.join("runs.later.json"), pr.runs(status)).map_err(|e| e.to_string())?;
        }
        if let Some(later) = pr.later_state {
            fs::write(
                dir.join(format!("pull.{}.later.json", pr.number)),
                format!(
                    r#"{{"state":"open","draft":false,"labels":{},"mergeable_state":"{later}","head":{{"sha":"{}","ref":"b{}","repo":{{"full_name":"{}"}}}},"base":{{"ref":"main"}}}}"#,
                    Pr::labels(true, pr.history),
                    pr.sha(),
                    pr.number,
                    pr.repo
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        if let Some(withdrawn) = pr.late_withdrawn {
            fs::write(
                dir.join(format!("pull.{}.later.json", pr.number)),
                format!(
                    r#"{{"state":"{}","draft":{},"labels":{},"mergeable_state":{},"head":{{"sha":"{}","ref":{},"repo":{{"full_name":"{}"}}}},"base":{{"ref":"{}"}}}}"#,
                    if withdrawn == "closed" {
                        "closed"
                    } else {
                        "open"
                    },
                    withdrawn == "draft",
                    Pr::labels(withdrawn != "unlabeled", if withdrawn == "history" { !pr.history } else { pr.history }),
                    if pr.state == "null" {
                        "null".to_string()
                    } else {
                        format!("\"{}\"", pr.state)
                    },
                    if withdrawn == "moved" {
                        format!("{:040x}", pr.number + 1000)
                    } else {
                        pr.sha()
                    },
                    match withdrawn {
                        "branch" => "\"different\"".to_owned(),
                        "missing-branch" => "null".to_owned(),
                        _ => format!("\"b{}\"", pr.number),
                    },
                    if withdrawn == "fork" {
                        "fork/r"
                    } else {
                        pr.repo
                    },
                    if withdrawn == "retargeted" {
                        "release"
                    } else {
                        "main"
                    }
                ),
            )
            .map_err(|e| e.to_string())?;
        }
        if pr.marker_comment {
            fs::write(
                dir.join("comments.json"),
                format!(
                    r#"[{{"body":"unrelated"}},{{"body":"<!-- merge-ready-conflict:{}:main -->\nbody"}},{{"body":"<!-- merge-ready-dark:{} -->\nbody"}}]"#,
                    pr.sha(),
                    pr.sha()
                ),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    fs::write(dir.join("bin/gh"), FAKE_GH).map_err(|e| e.to_string())?;
    fs::write(dir.join("bin/sleep"), "#!/bin/bash\nexit 0\n").map_err(|e| e.to_string())?;
    fs::write(dir.join("block.sh"), run_block()?).map_err(|e| e.to_string())?;
    for tool in ["gh", "sleep"] {
        let path = dir.join("bin").join(tool);
        let mut mode = fs::metadata(&path)
            .map_err(|e| e.to_string())?
            .permissions();
        mode.set_mode(0o755);
        fs::set_permissions(&path, mode).map_err(|e| e.to_string())?;
    }
    let summary_path = dir.join("summary.md");
    let output = spawn_block(&dir, &summary_path)?;
    if !output.status.success() {
        return Err(format!(
            "block exited {:?}: {}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let log = fs::read_to_string(dir.join("log")).unwrap_or_default();
    let count = |needle: &str| log.lines().filter(|l| l.contains(needle)).count();
    let outcome = Outcome {
        comments: count("/comments -f body="),
        failures: count("state=failure"),
        successes: count("state=success"),
        summary: fs::read_to_string(&summary_path).unwrap_or_default(),
        log: log.clone(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
    };
    let _ = fs::remove_dir_all(&dir);
    Ok(outcome)
}

#[test]
fn a_dirty_labeled_head_is_told_once_with_a_comment_and_a_failing_status() -> Result<(), String> {
    let outcome = run(&[Pr::dirty(1)], "dirty")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (1, 1, 0),
        "{}",
        outcome.summary
    );
    assert!(outcome.summary.contains("conflict reported"));
    let sha = Pr::dirty(1).sha();
    assert!(
        outcome.log.contains(&format!(
            "repos/o/r/statuses/{sha} -f state=failure -f context=merge-ready conflict"
        )),
        "{}",
        outcome.log
    );
    assert!(
        outcome
            .log
            .contains(&format!("<!-- merge-ready-conflict:{sha}:main -->")),
        "{}",
        outcome.log
    );
    Ok(())
}

#[test]
fn an_already_flagged_head_is_not_told_again_every_interval() -> Result<(), String> {
    let flagged = Pr {
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(2)
    };
    let outcome = run(&[flagged], "flagged")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn an_existing_marker_comment_is_not_duplicated_but_the_status_is_posted() -> Result<(), String> {
    let marked = Pr {
        marker_comment: true,
        ..Pr::dirty(3)
    };
    let outcome = run(&[marked], "marker")?;
    assert_eq!(
        (outcome.comments, outcome.failures),
        (0, 1),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_resolved_conflict_clears_only_the_actions_bot_failure() -> Result<(), String> {
    let cleared = Pr {
        state: "clean",
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(4)
    };
    let outcome = run(&[cleared], "cleared")?;
    assert_eq!(
        (outcome.successes, outcome.failures),
        (1, 0),
        "{}",
        outcome.summary
    );

    let foreign = Pr {
        state: "clean",
        prior_statuses: r#"[{"context":"merge-ready conflict","state":"failure","creator":{"login":"someone"}}]"#,
        ..Pr::dirty(5)
    };
    let outcome = run(&[foreign], "foreign")?;
    assert_eq!(
        (outcome.successes, outcome.failures),
        (0, 0),
        "{}",
        outcome.summary
    );

    let unknown = Pr {
        state: "unknown",
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(6)
    };
    let outcome = run(&[unknown], "unknown")?;
    assert_eq!(
        (outcome.successes, outcome.failures),
        (0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn drafts_unlabeled_forks_and_clean_heads_are_left_alone() -> Result<(), String> {
    let prs = [
        Pr {
            draft: true,
            ..Pr::dirty(7)
        },
        Pr {
            labeled: false,
            ..Pr::dirty(8)
        },
        Pr {
            repo: "fork/r",
            ..Pr::dirty(9)
        },
        Pr {
            state: "clean",
            covered: true,
            ..Pr::dirty(10)
        },
        Pr {
            state: "blocked",
            covered: true,
            ..Pr::dirty(11)
        },
    ];
    let outcome = run(&prs, "left-alone")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn the_newest_status_decides_and_a_null_state_is_not_a_conflict() -> Result<(), String> {
    // Newest first: an older failure under a newer success is already cleared.
    let cleared_since = Pr {
        state: "clean",
        prior_statuses: r#"[{"context":"merge-ready conflict","state":"success","creator":{"login":"github-actions[bot]"}},{"context":"merge-ready conflict","state":"failure","creator":{"login":"github-actions[bot]"}}]"#,
        ..Pr::dirty(12)
    };
    let outcome = run(&[cleared_since], "newest-success")?;
    assert_eq!(
        (outcome.successes, outcome.failures),
        (0, 0),
        "{}",
        outcome.summary
    );

    // A newer failure above an older success is still flagged: stay quiet when dirty.
    let flagged_since = Pr {
        prior_statuses: r#"[{"context":"merge-ready conflict","state":"failure","creator":{"login":"github-actions[bot]"}},{"context":"merge-ready conflict","state":"success","creator":{"login":"github-actions[bot]"}}]"#,
        ..Pr::dirty(13)
    };
    let outcome = run(&[flagged_since], "newest-failure")?;
    assert_eq!(
        (outcome.comments, outcome.failures),
        (0, 0),
        "{}",
        outcome.summary
    );

    // GitHub has not computed mergeability yet: nothing is written either way.
    let uncomputed = Pr {
        state: "null",
        ..Pr::dirty(14)
    };
    let outcome = run(&[uncomputed], "null-state")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_head_pushed_since_the_list_call_is_left_for_the_next_sweep() -> Result<(), String> {
    let pushed = Pr {
        moved: true,
        ..Pr::dirty(15)
    };
    let outcome = run(&[pushed], "moved")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    assert!(outcome.summary.contains("moved"), "{}", outcome.summary);
    Ok(())
}

#[test]
fn a_head_whose_mergeability_is_unreadable_is_deferred_not_retried() -> Result<(), String> {
    // The sweep reads mergeability once. Retrying in-sweep cost 10 s of sleep per
    // unreadable head and alone exceeded the job cap once 63 of 102 eligible heads
    // were queued and stayed `unknown` (#14636); GitHub does not resolve mergeability
    // for a queued head. The next sweep re-reads them, so each sweep defers a head at
    // most once per interval, not a resolution bound.
    let lazy = Pr {
        state: "unknown",
        later_state: Some("dirty"),
        ..Pr::dirty(16)
    };
    let outcome = run(&[lazy], "lazy")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    assert!(
        outcome.summary.contains("mergeability unreadable"),
        "{}",
        outcome.summary
    );
    assert!(
        outcome
            .summary
            .contains("Unreadable mergeability: 1 head(s) deferred to the next sweep"),
        "{}",
        outcome.summary
    );
    // An unreadable head is deferred, not dark: the row must not carry the
    // re-apply remedy, which cannot create a merge ref for a conflicted head.
    assert!(
        outcome
            .summary
            .contains("deferred to the next sweep; check mergeability before another request"),
        "{}",
        outcome.summary
    );
    assert!(!outcome.summary.contains("DARK;"), "{}", outcome.summary);
    assert!(
        outcome
            .summary
            .contains("dark merge-ready heads reported: 0"),
        "{}",
        outcome.summary
    );
    // The warning names the deferral and the mergeability check, not a push.
    assert!(
        outcome.stdout.contains("Unreadable merge-ready PR head"),
        "{}",
        outcome.stdout
    );
    assert!(
        outcome
            .stdout
            .contains("Check mergeability before another request"),
        "{}",
        outcome.stdout
    );
    assert!(
        !outcome.stdout.contains("pushed after the request"),
        "{}",
        outcome.stdout
    );
    // One live read per head: the in-sweep retry loop is gone.
    let reads = outcome
        .log
        .lines()
        .filter(|line| line.contains("/pulls/16 "))
        .count();
    assert_eq!(reads, 1, "{}", outcome.log);
    Ok(())
}

#[test]
fn a_clean_head_pushed_after_the_label_is_told_once_to_re_apply_it() -> Result<(), String> {
    let pushed = Pr {
        state: "clean",
        ..Pr::dirty(17)
    };
    let outcome = run(&[pushed], "dark-push")?;
    let sha = Pr::dirty(17).sha();
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (1, 0, 0),
        "{}",
        outcome.summary
    );
    assert!(
        outcome
            .log
            .contains(&format!("<!-- merge-ready-dark:{sha} -->")),
        "{}",
        outcome.log
    );
    assert!(outcome.summary.contains("request notice posted"));

    // Already told for this head: stay quiet.
    let told = Pr {
        state: "clean",
        marker_comment: true,
        ..Pr::dirty(18)
    };
    let outcome = run(&[told], "dark-told")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    assert!(
        outcome.summary.contains("request notice already posted")
            && outcome.summary.contains("request notices: 0"),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn an_in_flight_head_with_unreadable_mergeability_keeps_the_unreadability_note()
-> Result<(), String> {
    // A freshly pushed head can start a qualification while its first mergeability
    // read is still unknown. The row must keep the in-flight instruction and the
    // per-head unreadability classification the header and AC3 promise (#14636).
    let in_flight = Pr {
        state: "unknown",
        in_flight: true,
        ..Pr::dirty(980)
    };
    let outcome = run(&[in_flight], "in-flight-unreadable")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    assert!(
        outcome.summary.contains(
            "in flight (1 current request not yet at result; do not submit another request)"
        ),
        "{}",
        outcome.summary
    );
    assert!(
        outcome
            .summary
            .contains("mergeability unreadable, conflict status unavailable"),
        "{}",
        outcome.summary
    );
    assert!(
        outcome
            .summary
            .contains("in-flight requests: 1; dark merge-ready heads reported: 0"),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_covered_in_flight_or_uncomputed_head_gets_no_re_apply_notice() -> Result<(), String> {
    let covered = Pr {
        state: "clean",
        covered: true,
        ..Pr::dirty(19)
    };
    let in_flight = Pr {
        state: "clean",
        in_flight: true,
        ..Pr::dirty(20)
    };
    let outcome = run(&[covered], "dark-covered")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    let outcome = run(&[in_flight], "dark-in-flight")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    // Mergeability never computed: it may be a conflict, so do not blame a push.
    // (Separate run: the in-flight fixture is shared by every PR in a run.)
    let uncomputed = Pr {
        state: "unknown",
        ..Pr::dirty(21)
    };
    let outcome = run(&[uncomputed], "dark-uncomputed")?;
    assert_eq!(
        (outcome.comments, outcome.failures, outcome.successes),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_finished_run_without_the_check_is_named_and_a_fresh_or_moved_head_is_left_alone()
-> Result<(), String> {
    let ran = Pr {
        state: "clean",
        completed_run: true,
        ..Pr::dirty(27)
    };
    let outcome = run(&[ran], "dark-ran")?;
    assert_eq!(outcome.comments, 1, "{}", outcome.summary);
    assert!(
        outcome.log.contains("finished without the required check"),
        "{}",
        outcome.log
    );
    assert_eq!(
        outcome
            .log
            .matches("/actions/runs/277/attempts/2/jobs?")
            .count(),
        2
    );

    // Touched within the grace window: a label applied moments ago has not run yet.
    let fresh = Pr {
        state: "clean",
        fresh: true,
        ..Pr::dirty(28)
    };
    let outcome = run(&[fresh], "dark-fresh")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);

    // Pushed between the list call and the live read: the next sweep reads the new head.
    let moved = Pr {
        state: "clean",
        moved: true,
        ..Pr::dirty(29)
    };
    let outcome = run(&[moved], "dark-moved")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    Ok(())
}

#[test]
fn shared_sha_checks_cannot_replace_the_target_pr_and_attempt() -> Result<(), String> {
    for (case, association, covered) in [
        ("other-pr", Some(r#"[{"number":99999}]"#), false),
        (
            "other-pr-commit-census",
            Some(r#"[{"number":99999}]"#),
            true,
        ),
        ("missing-pr", Some("[]"), false),
        (
            "ambiguous-pr",
            Some(r#"[{"number":274},{"number":99999}]"#),
            false,
        ),
        ("older-attempt", None, true),
    ] {
        let pr = Pr {
            state: "clean",
            completed_run: true,
            covered,
            association,
            // Both commit and suite legacy paths can see a Result. Attempt 2 has none.
            jobs: Some(r#"{"total_count":0,"jobs":[]}"#),
            suite: Some(RESULT_SUITE),
            ..Pr::dirty(274)
        };
        let outcome = run(&[pr], case)?;
        assert!(
            !outcome.summary.contains("covered ("),
            "{case}: {}",
            outcome.summary
        );
        if matches!(case, "missing-pr" | "ambiguous-pr") {
            assert_eq!(outcome.comments, 0, "{}", outcome.log);
            assert!(outcome.summary.contains("deferred to the next sweep"));
            assert!(
                outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0")
            );
        } else {
            assert_eq!(outcome.comments, 1, "{}", outcome.log);
            assert_eq!(
                outcome.log.contains("/attempts/2/jobs?"),
                case == "older-attempt"
            );
        }
        assert!(!outcome.log.contains("/check-runs/278"));
    }
    Ok(())
}

#[test]
fn a_late_comment_or_eligibility_read_failure_defers_all_writes_and_dark_output()
-> Result<(), String> {
    for (case, comments_fail, expected) in [
        ("late-comments", true, "comment census"),
        ("late-eligibility", false, "final eligibility"),
    ] {
        let pr = Pr {
            state: "clean",
            prior_statuses: OURS_FAILURE,
            comments_fail,
            late_pull_fail: !comments_fail,
            ..Pr::dirty(275)
        };
        let outcome = run(&[pr, Pr::dirty(276)], case)?;
        assert_eq!(
            (outcome.comments, outcome.failures, outcome.successes),
            (1, 1, 0),
            "{}",
            outcome.log
        );
        assert!(outcome.summary.contains(expected), "{}", outcome.summary);
        assert!(
            outcome.summary.contains("API reads failed: 1"),
            "{}",
            outcome.summary
        );
        // Only the healthy conflicted head contributes to the dark count.
        assert!(
            outcome
                .summary
                .contains("dark merge-ready heads reported: 1"),
            "{}",
            outcome.summary
        );
        assert!(
            !outcome
                .summary
                .lines()
                .any(|line| line.contains("| #275 |") && line.contains("DARK"))
        );
        assert!(!outcome.stdout.contains("title=Dark merge-ready PR head"));
    }
    Ok(())
}

#[test]
fn the_current_attempts_verified_result_suppresses_relabel_advice() -> Result<(), String> {
    for late in [false, true] {
        let pr = Pr {
            state: "clean",
            completed_run: !late,
            late_run: late.then_some("completed"),
            jobs: Some(RESULT_JOB),
            result: Some(RESULT_CHECK),
            ..Pr::dirty(270)
        };
        let outcome = run(&[pr], &format!("suite-covered-{late}"))?;
        assert_eq!(outcome.comments, 0, "{}", outcome.summary);
        assert!(
            outcome
                .summary
                .contains("covered (required check in routed suite)")
        );
        assert!(
            outcome
                .summary
                .contains("dark merge-ready heads reported: 0")
        );
        assert!(!outcome.stdout.contains("title=Dark merge-ready PR head"));
        assert_eq!(outcome.log.matches("/attempts/2/jobs?").count(), 1);
        assert_eq!(outcome.log.matches("/check-runs/278").count(), 1);
        assert!(!outcome.log.contains("/check-suites/"));
    }
    Ok(())
}

#[test]
fn explicit_requests_are_observed_without_native_pr_associations() -> Result<(), String> {
    for (kind, request_class, history) in [
        ("ordinary", RequestClass::Admission, false),
        ("history", RequestClass::History, true),
    ] {
        for status in ["queued", "in_progress", "completed"] {
            let pr = Pr {
                state: "clean",
                request_class,
                history,
                in_flight: status != "completed",
                covered: status == "completed",
                ..Pr::dirty(310)
            };
            assert!(
                pr.run_row(request_class, 277, 2, status)
                    .contains(r#""pull_requests":[]"#)
            );
            let outcome = run(&[pr], &format!("explicit-{kind}-{status}"))?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.summary
            );
            assert!(
                outcome.summary.contains(if status == "completed" {
                    "covered ("
                } else {
                    "in flight ("
                }),
                "{kind}/{status}: {}",
                outcome.summary
            );
            assert!(
                outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0")
            );
            assert!(
                !outcome.log.contains("event=pull_request"),
                "{}",
                outcome.log
            );
            assert_eq!(
                outcome.log.matches("/attempts/2/jobs?").count(),
                usize::from(status == "completed")
            );
        }
    }
    Ok(())
}

#[test]
fn explicit_result_presence_preserves_attempt_provenance_without_claiming_success()
-> Result<(), String> {
    for (kind, request_class, history) in [
        ("ordinary", RequestClass::Admission, false),
        ("history", RequestClass::History, true),
    ] {
        for (case, jobs, result, covered) in [
            (
                "failed-result",
                RESULT_JOB,
                r#"{"id":278,"name":"Ripr Rust Small Result","head_sha":"{head}","check_suite":{"id":277},"status":"completed","conclusion":"failure"}"#,
                true,
            ),
            (
                "wrong-attempt",
                r#"{"total_count":1,"jobs":[{"run_id":277,"run_attempt":1,"head_sha":"{head}","name":"Ripr Rust Small Result","check_run_url":"https://api.github.com/repos/o/r/check-runs/278"}]}"#,
                RESULT_CHECK,
                false,
            ),
            (
                "wrong-suite",
                RESULT_JOB,
                r#"{"id":278,"name":"Ripr Rust Small Result","head_sha":"{head}","check_suite":{"id":111}}"#,
                false,
            ),
        ] {
            let pr = Pr {
                state: "clean",
                request_class,
                history,
                completed_run: true,
                jobs: Some(jobs),
                result: Some(result),
                ..Pr::dirty(317)
            };
            let outcome = run(&[pr], &format!("explicit-provenance-{kind}-{case}"))?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.log
            );
            assert_eq!(
                outcome.summary.contains("covered ("),
                covered,
                "{}",
                outcome.summary
            );
            assert!(outcome.summary.contains(
                "Covered means the current attempt's Result exists, not that it passed."
            ));
            if !covered {
                assert!(
                    outcome.summary.contains("API reads failed: 1"),
                    "{}",
                    outcome.summary
                );
            }
            assert!(!outcome.log.contains("/check-suites/"));
        }
    }
    Ok(())
}

#[test]
fn newest_cross_interface_request_wins_over_older_active_work_or_result() -> Result<(), String> {
    for (kind, older, newer, history) in [
        (
            "label-to-explicit",
            RequestClass::Legacy,
            RequestClass::Admission,
            false,
        ),
        (
            "explicit-to-label",
            RequestClass::Admission,
            RequestClass::Legacy,
            false,
        ),
        (
            "label-to-history",
            RequestClass::Legacy,
            RequestClass::History,
            true,
        ),
        (
            "history-to-ordinary",
            RequestClass::History,
            RequestClass::Admission,
            false,
        ),
    ] {
        for old_status in ["in_progress", "completed"] {
            for conclusion in ["failure", "cancelled"] {
                let mut pr = Pr {
                    state: "clean",
                    history,
                    covered: true,
                    ..Pr::dirty(311)
                };
                pr.runs_response = Some(inventory(&[
                    pr.run_row(newer, 444, 3, "completed").replace(
                        r#""conclusion":null"#,
                        &format!(r#""conclusion":"{conclusion}""#),
                    ),
                    pr.run_row(older, 277, 2, old_status),
                ]));
                let outcome = run(&[pr], &format!("newest-{kind}-{old_status}-{conclusion}"))?;
                assert_eq!(outcome.comments, 1, "{}", outcome.summary);
                assert!(
                    outcome.log.contains("finished without the required check"),
                    "{}",
                    outcome.log
                );
                assert!(
                    outcome.log.contains("/actions/runs/444/attempts/1/jobs?"),
                    "{}",
                    outcome.log
                );
                assert!(
                    !outcome.log.contains("/actions/runs/277/")
                        && !outcome.log.contains("/check-runs/278"),
                    "{}",
                    outcome.log
                );
                assert!(
                    !outcome.summary.contains("covered (")
                        && !outcome.summary.contains("in flight ("),
                    "{}",
                    outcome.summary
                );
            }
        }
    }
    Ok(())
}

#[test]
fn newest_request_profile_mismatch_cannot_reveal_an_older_result() -> Result<(), String> {
    for (kind, newer, history) in [
        ("history-label-removed", RequestClass::History, false),
        ("history-label-added", RequestClass::Admission, true),
    ] {
        for status in ["queued", "completed"] {
            let mut pr = Pr {
                state: "clean",
                history,
                covered: true,
                ..Pr::dirty(312)
            };
            pr.runs_response = Some(inventory(&[
                pr.run_row(RequestClass::Legacy, 277, 2, "completed"),
                pr.run_row(newer, 444, 3, status),
            ]));
            let outcome = run(&[pr], &format!("profile-{kind}-{status}"))?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.summary
            );
            assert!(
                outcome.summary.contains("current request ineligible"),
                "{}",
                outcome.summary
            );
            assert!(
                !outcome.summary.contains("covered (") && !outcome.summary.contains("in flight ("),
                "{}",
                outcome.summary
            );
            assert!(!outcome.log.contains("/attempts/"), "{}", outcome.log);
            assert!(
                outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0")
            );
        }
    }
    Ok(())
}

#[test]
fn unrelated_native_run_classes_do_not_supersede_the_pr_request() -> Result<(), String> {
    let template = Pr::dirty(313);
    let row = template.run_row(RequestClass::Admission, 444, 3, "queued");
    for (case, from, to) in [
        ("other-pr", "PR admission 313 ", "PR admission 999 "),
        (
            "other-branch",
            r#""head_branch":"b313""#,
            r#""head_branch":"other""#,
        ),
        ("other-workflow", "routed-rust.yml", "other.yml"),
        (
            "other-repository",
            r#""full_name":"o/r""#,
            r#""full_name":"other/r""#,
        ),
        (
            "main-maintenance",
            "PR admission 313 ",
            "Manual main qualification ",
        ),
        ("unbound-branch", "PR admission 313 ", "Manual workflow "),
        (
            "group",
            r#""event":"workflow_dispatch""#,
            r#""event":"merge_group""#,
        ),
        ("label-metadata", "PR admission 313 ", "Label metadata "),
    ] {
        let unrelated = row.replace(from, to);
        assert_ne!(unrelated, row, "{case}: fixture mutation must engage");
        let pr = Pr {
            state: "clean",
            covered: true,
            runs_response: Some(inventory(&[
                template.run_row(RequestClass::Admission, 277, 2, "completed"),
                unrelated,
            ])),
            ..Pr::dirty(313)
        };
        let outcome = run(&[pr], &format!("unrelated-{case}"))?;
        assert_eq!(outcome.comments, 0, "{}", outcome.summary);
        assert!(
            outcome.summary.contains("covered ("),
            "{case}: {}",
            outcome.summary
        );
        assert_eq!(outcome.log.matches("/attempts/2/jobs?").count(), 1);
        assert!(!outcome.log.contains("/actions/runs/444/"));
    }
    Ok(())
}

#[test]
fn malformed_native_inventory_is_deferred_before_request_filters() -> Result<(), String> {
    let template = Pr::dirty(314);
    let row = template.run_row(RequestClass::Admission, 444, 3, "completed");
    for title in ["PR admission 314 ", "Manual main qualification "] {
        let row = row.replace("PR admission 314 ", title);
        for (case, from, to) in [
            ("missing-branch", r#""head_branch":"b314","#, ""),
            (
                "null-branch",
                r#""head_branch":"b314""#,
                r#""head_branch":null"#,
            ),
            (
                "number-branch",
                r#""head_branch":"b314""#,
                r#""head_branch":42"#,
            ),
            (
                "empty-branch",
                r#""head_branch":"b314""#,
                r#""head_branch":"""#,
            ),
            (
                "missing-path",
                r#""path":".github/workflows/routed-rust.yml","#,
                "",
            ),
            (
                "null-path",
                r#""path":".github/workflows/routed-rust.yml""#,
                r#""path":null"#,
            ),
            (
                "number-path",
                r#""path":".github/workflows/routed-rust.yml""#,
                r#""path":42"#,
            ),
            (
                "empty-path",
                r#""path":".github/workflows/routed-rust.yml""#,
                r#""path":"""#,
            ),
            (
                "null-repository",
                r#""full_name":"o/r""#,
                r#""full_name":null"#,
            ),
            (
                "empty-event",
                r#""event":"workflow_dispatch""#,
                r#""event":"""#,
            ),
            ("bad-attempt", r#""run_attempt":1"#, r#""run_attempt":0"#),
            ("bad-number", r#""run_number":3"#, r#""run_number":0"#),
            ("duplicate-number", r#""run_number":3"#, r#""run_number":2"#),
            (
                "bad-status",
                r#""status":"completed""#,
                r#""status":"unknown""#,
            ),
        ] {
            let malformed = row.replace(from, to);
            assert_ne!(malformed, row, "{case}: fixture mutation must engage");
            let pr = Pr {
                state: "clean",
                covered: true,
                runs_response: Some(inventory(&[
                    template.run_row(RequestClass::Legacy, 277, 2, "completed"),
                    malformed,
                ])),
                ..Pr::dirty(314)
            };
            let outcome = run(
                &[pr],
                &format!("malformed-{case}-{}", title.starts_with("PR")),
            )?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.summary
            );
            assert!(
                outcome.summary.contains("API reads failed: 1"),
                "{case}: {}",
                outcome.summary
            );
            assert!(
                !outcome.summary.contains("covered (") && !outcome.log.contains("/attempts/"),
                "{}",
                outcome.summary
            );
            assert!(
                outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0")
            );
        }
    }
    Ok(())
}

#[test]
fn branch_and_history_profile_are_rechecked_before_observer_writes() -> Result<(), String> {
    for withdrawal in ["branch", "missing-branch", "history"] {
        for state in ["clean", "dirty"] {
            let pr = Pr {
                state,
                prior_statuses: if state == "clean" { OURS_FAILURE } else { "[]" },
                late_withdrawn: Some(withdrawal),
                ..Pr::dirty(315)
            };
            let outcome = run(&[pr], &format!("late-identity-{withdrawal}-{state}"))?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.log
            );
            assert!(!outcome.summary.contains("DARK"), "{}", outcome.summary);
        }
    }
    let pr = Pr {
        state: "clean",
        withdrawn: Some("branch"),
        ..Pr::dirty(315)
    };
    let outcome = run(&[pr], "listed-branch-moved")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    assert!(!outcome.log.contains("/workflows/routed-rust.yml/runs"));
    Ok(())
}

#[test]
fn a_late_explicit_request_blocks_stale_dark_advice() -> Result<(), String> {
    for (kind, request_class, history) in [
        ("ordinary", RequestClass::Admission, false),
        ("history", RequestClass::History, true),
        ("ineligible-history", RequestClass::History, false),
    ] {
        for status in ["queued", "completed"] {
            let mut pr = Pr {
                state: "clean",
                history,
                jobs: Some(RESULT_JOB),
                result: Some(RESULT_CHECK),
                ..Pr::dirty(316)
            };
            pr.late_runs_response = Some(inventory(&[pr.run_row(request_class, 277, 2, status)]));
            let outcome = run(&[pr], &format!("late-explicit-{kind}-{status}"))?;
            assert_eq!(
                (outcome.comments, outcome.failures, outcome.successes),
                (0, 0, 0),
                "{}",
                outcome.summary
            );
            assert!(
                outcome.summary.contains(if kind == "ineligible-history" {
                    "current request ineligible"
                } else if status == "queued" {
                    "in flight ("
                } else {
                    "covered ("
                }),
                "{}",
                outcome.summary
            );
            assert!(
                outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0")
            );
        }
    }
    Ok(())
}

#[test]
fn unreadable_or_mismatched_attempt_evidence_defers_the_head_and_preserves_the_sweep()
-> Result<(), String> {
    for (case, jobs, result) in [
        ("unreadable", "HTTP 502", RESULT_CHECK),
        (
            "incomplete",
            r#"{"total_count":101,"jobs":[]}"#,
            RESULT_CHECK,
        ),
        (
            "wrong-suite",
            RESULT_JOB,
            r#"{"id":278,"name":"Ripr Rust Small Result","head_sha":"{head}","check_suite":{"id":111}}"#,
        ),
        (
            "wrong-attempt",
            r#"{"total_count":1,"jobs":[{"run_id":277,"run_attempt":1,"head_sha":"{head}","name":"Ripr Rust Small Result","check_run_url":"https://api.github.com/repos/o/r/check-runs/278"}]}"#,
            RESULT_CHECK,
        ),
    ] {
        let pr = Pr {
            state: "clean",
            completed_run: true,
            jobs: Some(jobs),
            result: Some(result),
            ..Pr::dirty(271)
        };
        let outcome = run(&[pr, Pr::dirty(272)], case)?;
        assert_eq!(
            (outcome.comments, outcome.failures),
            (1, 1),
            "{}",
            outcome.summary
        );
        assert!(outcome.summary.contains("Result attempt verification"));
        assert!(outcome.summary.contains("deferred to the next sweep"));
        assert!(outcome.summary.contains("conflict reported"));
        assert!(!outcome.log.contains("merge-ready-dark:"));
        assert!(!outcome.stdout.contains("title=Dark merge-ready PR head"));
    }
    Ok(())
}

#[test]
fn a_truncated_routed_run_inventory_cannot_prove_a_head_dark() -> Result<(), String> {
    let pr = Pr {
        state: "clean",
        runs_response: Some(r#"{"total_count":1000,"workflow_runs":[]}"#.to_owned()),
        ..Pr::dirty(273)
    };
    let outcome = run(&[pr], "truncated-runs")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    assert!(
        outcome
            .summary
            .contains("dark merge-ready heads reported: 0")
    );
    assert!(outcome.summary.contains("deferred to the next sweep"));
    assert!(!outcome.log.contains("/check-suites/"));
    Ok(())
}

#[test]
fn a_run_that_becomes_visible_before_the_notice_is_left_alone() -> Result<(), String> {
    // The sweep's first look finds no run; by the time the notice is composed an active
    // request is visible. Re-applying the label would cancel it, so say nothing.
    for status in ["in_progress", "queued"] {
        let delayed = Pr {
            state: "clean",
            late_run: Some(status),
            ..Pr::dirty(30)
        };
        let outcome = run(&[delayed], &format!("late-{status}"))?;
        assert_eq!(outcome.comments, 0, "{status}: {}", outcome.summary);
        // The audit row must not advise a re-apply that would cancel the live run.
        assert!(
            outcome
                .summary
                .contains("in flight (a current PR request became visible"),
            "{status}: {}",
            outcome.summary
        );
        assert!(
            !outcome.summary.contains("needs merge-ready re-applied")
                && !outcome.summary.contains("request notice posted")
                && outcome.summary.contains("request notices: 0"),
            "{status}: {}",
            outcome.summary
        );
    }
    Ok(())
}

#[test]
fn a_failed_lookup_before_the_notice_posts_nothing_and_is_reported() -> Result<(), String> {
    // The second run lookup errors: an unknown run state must not read as "no run", or a
    // request that just started would be told to restart.
    let failing = Pr {
        state: "clean",
        late_fail: true,
        ..Pr::dirty(31)
    };
    let outcome = run(&[failing], "late-fail")?;
    assert_eq!(outcome.comments, 0, "{}", outcome.summary);
    assert!(
        outcome.summary.contains("deferred to the next sweep")
            && outcome.summary.contains("request notices: 0")
            && outcome
                .summary
                .contains("dark merge-ready heads reported: 0")
            && !outcome.stdout.contains("title=Dark merge-ready PR head"),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_failing_status_is_retired_when_the_label_is_removed_or_the_pr_is_a_draft() -> Result<(), String>
{
    let unlabeled = Pr {
        labeled: false,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(22)
    };
    let draft = Pr {
        draft: true,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(23)
    };
    let outcome = run(&[unlabeled, draft], "retire")?;
    assert_eq!(
        (outcome.successes, outcome.failures, outcome.comments),
        (2, 0, 0),
        "{}",
        outcome.summary
    );
    for number in [22, 23] {
        let sha = Pr::dirty(number).sha();
        assert!(
            outcome.log.contains(&format!(
                "repos/o/r/statuses/{sha} -f state=success -f context=merge-ready conflict"
            )),
            "{}",
            outcome.log
        );
    }
    Ok(())
}

#[test]
fn only_the_actions_bots_failure_on_a_same_repo_pr_is_retired() -> Result<(), String> {
    let foreign = Pr {
        labeled: false,
        prior_statuses: r#"[{"context":"merge-ready conflict","state":"failure","creator":{"login":"someone"}}]"#,
        ..Pr::dirty(24)
    };
    let fork = Pr {
        labeled: false,
        repo: "fork/r",
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(25)
    };
    let already_clear = Pr {
        labeled: false,
        prior_statuses: r#"[{"context":"merge-ready conflict","state":"success","creator":{"login":"github-actions[bot]"}},{"context":"merge-ready conflict","state":"failure","creator":{"login":"github-actions[bot]"}}]"#,
        ..Pr::dirty(26)
    };
    let outcome = run(&[foreign, fork, already_clear], "retire-quiet")?;
    assert_eq!(
        (outcome.successes, outcome.failures, outcome.comments),
        (0, 0, 0),
        "{}",
        outcome.summary
    );
    Ok(())
}

#[test]
fn a_request_renewed_since_the_list_call_keeps_its_conflict_failure() -> Result<(), String> {
    let relabeled = Pr {
        labeled: false,
        renewed: true,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(27)
    };
    let readied = Pr {
        draft: true,
        renewed: true,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(28)
    };
    let moved = Pr {
        labeled: false,
        moved: true,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(29)
    };
    let outcome = run(&[relabeled, readied, moved], "retire-renewed")?;
    assert_eq!(
        (outcome.successes, outcome.failures, outcome.comments),
        (0, 0, 0),
        "{}",
        outcome.log
    );
    Ok(())
}

#[test]
fn a_failed_lookup_while_retiring_is_reported_and_writes_nothing() -> Result<(), String> {
    let status_down = Pr {
        labeled: false,
        status_fail: true,
        ..Pr::dirty(32)
    };
    let pull_down = Pr {
        labeled: false,
        pull_fail: true,
        prior_statuses: OURS_FAILURE,
        ..Pr::dirty(33)
    };
    for (case, pr) in [
        ("retire-status-down", status_down),
        ("retire-pull-down", pull_down),
    ] {
        let outcome = run(&[pr], case)?;
        assert_eq!(outcome.successes, 0, "{case}: {}", outcome.log);
        assert!(
            outcome.summary.contains("retire failed"),
            "{case}: {}",
            outcome.summary
        );
    }
    Ok(())
}

#[test]
fn a_failure_on_a_head_shared_with_a_merge_ready_pr_is_kept_in_either_scan_order()
-> Result<(), String> {
    // Commit statuses belong to the SHA: the unlabeled PR must not clear the failure the
    // labeled, conflicting PR on the same head still needs.
    let pair = || {
        (
            Pr {
                prior_statuses: OURS_FAILURE,
                ..Pr::dirty(34)
            },
            Pr {
                labeled: false,
                head_of: Some(34),
                prior_statuses: OURS_FAILURE,
                ..Pr::dirty(35)
            },
        )
    };
    let (requested, withdrawn) = pair();
    let outcome = run(&[requested, withdrawn], "shared-requested-first")?;
    assert_eq!(outcome.successes, 0, "{}", outcome.log);
    let (requested, withdrawn) = pair();
    let outcome = run(&[withdrawn, requested], "shared-withdrawn-first")?;
    assert_eq!(outcome.successes, 0, "{}", outcome.log);
    Ok(())
}

#[test]
fn a_request_withdrawn_since_listing_receives_no_new_status_or_notice() -> Result<(), String> {
    for (index, withdrawn) in ["unlabeled", "draft", "closed"].iter().enumerate() {
        for state in ["dirty", "clean"] {
            let pr = Pr {
                withdrawn: Some(withdrawn),
                state,
                ..Pr::dirty(900 + index as u32)
            };
            let outcome = run(&[pr], &format!("withdrawn-{withdrawn}-{state}"))?;
            if (outcome.comments, outcome.failures, outcome.successes) != (0, 0, 0) {
                return Err(format!(
                    "withdrawn {withdrawn} request ({state}) received writes: {}",
                    outcome.log
                ));
            }
            if !outcome.summary.contains("request withdrawn") {
                return Err(format!(
                    "missing withdrawn-request summary: {}",
                    outcome.summary
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn a_request_withdrawn_or_moved_after_the_initial_live_read_receives_no_write() -> Result<(), String>
{
    for (index, transition) in [
        "unlabeled",
        "draft",
        "closed",
        "moved",
        "retargeted",
        "fork",
    ]
    .iter()
    .enumerate()
    {
        for (state, prior_statuses) in [("dirty", "[]"), ("clean", "[]"), ("clean", OURS_FAILURE)] {
            let pr = Pr {
                late_withdrawn: Some(transition),
                state,
                prior_statuses,
                ..Pr::dirty(950 + index as u32)
            };
            let case = format!(
                "late-withdrawn-{transition}-{state}-{}",
                if prior_statuses == "[]" {
                    "new"
                } else {
                    "flagged"
                }
            );
            let outcome = run(&[pr], &case)?;
            if (outcome.comments, outcome.failures, outcome.successes) != (0, 0, 0) {
                return Err(format!(
                    "late transition {transition} ({state}) received writes: {}",
                    outcome.log
                ));
            }
            if !outcome
                .summary
                .contains("skip: request withdrawn or moved before write")
                || !outcome
                    .summary
                    .contains("dark merge-ready heads reported: 0; conflicts reported on the PR: 0; conflict statuses cleared: 0; request notices: 0.")
            {
                return Err(format!(
                    "unexpected summary for late transition {transition} ({state}): {}",
                    outcome.summary
                ));
            }
        }
    }
    let failed_recheck = Pr {
        late_pull_fail: true,
        ..Pr::dirty(960)
    };
    let outcome = run(&[failed_recheck], "late-pull-fail-dirty")?;
    if (outcome.comments, outcome.failures, outcome.successes) != (0, 0, 0)
        || !outcome
            .summary
            .contains("API read failed (final eligibility)")
        || !outcome
            .summary
            .contains("dark merge-ready heads reported: 0")
        || !outcome.summary.contains("API reads failed: 1")
        || outcome.stdout.contains("title=Dark conflicted PR head")
    {
        return Err(format!(
            "failed write-boundary recheck wrote or misreported: {}",
            outcome.summary
        ));
    }
    for (case, covered, in_flight) in [("covered", true, false), ("in-flight", false, true)] {
        let pr = Pr {
            late_withdrawn: Some("unlabeled"),
            covered,
            in_flight,
            ..Pr::dirty(970)
        };
        let outcome = run(&[pr], &format!("late-withdrawn-dirty-{case}"))?;
        if (outcome.comments, outcome.failures, outcome.successes) != (0, 0, 0)
            || !outcome.summary.contains(
                "in-flight requests: 0; dark merge-ready heads reported: 0; conflicts reported on the PR: 0; conflict statuses cleared: 0; request notices: 0.",
            )
        {
            return Err(format!(
                "dirty {case} late withdrawal miscounted summary: {}",
                outcome.summary
            ));
        }
    }
    Ok(())
}

/// The runs fixture is global, so every head reads the failure: all are deferred, none
/// is told, and the sweep still finishes with its summary instead of aborting.
#[test]
fn a_failed_runs_read_defers_every_head_and_the_sweep_still_finishes() -> Result<(), String> {
    let down = Pr {
        runs_fail: true,
        ..Pr::dirty(711)
    };
    let outcome = run(&[down, Pr::dirty(712)], "api-down-runs-read")?;
    assert_eq!(
        (outcome.comments, outcome.failures),
        (0, 0),
        "{}",
        outcome.log
    );
    assert!(
        outcome.summary.contains("API reads failed: 2")
            && outcome.summary.contains("workflow-runs read"),
        "{}",
        outcome.summary
    );
    Ok(())
}

/// A failed API read of one head (a 502 or a non-JSON gateway body, #14721) defers
/// that head; it must not abort the sweep and lose the other heads' conflict reports.
#[test]
fn a_failed_read_of_one_head_defers_it_and_the_sweep_still_reports_the_rest() -> Result<(), String>
{
    for (case, broken) in [
        (
            "pull-read",
            Pr {
                pull_fail: true,
                ..Pr::dirty(701)
            },
        ),
        (
            "attempt-jobs-read",
            Pr {
                completed_run: true,
                jobs: Some("HTTP 502"),
                ..Pr::dirty(701)
            },
        ),
        (
            "status-read",
            Pr {
                status_fail: true,
                ..Pr::dirty(701)
            },
        ),
    ] {
        let outcome = run(&[broken, Pr::dirty(702)], &format!("api-down-{case}"))?;
        assert!(
            outcome.summary.contains("| #702 |")
                && outcome.summary.contains("conflict reported")
                && !outcome.summary.contains("API reads failed: 0"),
            "{case}: the healthy head must still be swept: {}",
            outcome.summary
        );
        assert_eq!(
            (outcome.comments, outcome.failures),
            (1, 1),
            "{case}: only the healthy head is told: {}",
            outcome.log
        );
        assert!(
            outcome.stdout.contains("title=API read failed"),
            "{case}: the failed read is named: {}",
            outcome.stdout
        );
    }
    Ok(())
}

#[test]
fn an_unreadable_open_pr_list_fails_the_sweep_after_retrying_and_says_so() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("watchdog-list-down-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("bin")).map_err(|e| e.to_string())?;
    fs::write(dir.join("pulls.fail"), "").map_err(|e| e.to_string())?;
    fs::write(dir.join("bin/gh"), FAKE_GH).map_err(|e| e.to_string())?;
    fs::write(dir.join("bin/sleep"), "#!/bin/bash\nexit 0\n").map_err(|e| e.to_string())?;
    fs::write(dir.join("block.sh"), run_block()?).map_err(|e| e.to_string())?;
    for tool in ["gh", "sleep"] {
        let path = dir.join("bin").join(tool);
        let mut mode = fs::metadata(&path)
            .map_err(|e| e.to_string())?
            .permissions();
        mode.set_mode(0o755);
        fs::set_permissions(&path, mode).map_err(|e| e.to_string())?;
    }
    let summary_path = dir.join("summary.md");
    let output = spawn_block(&dir, &summary_path)?;
    let log = fs::read_to_string(dir.join("log")).unwrap_or_default();
    let summary = fs::read_to_string(&summary_path).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        !output.status.success(),
        "an unswept run must not read green"
    );
    assert_eq!(
        log.lines()
            .filter(|l| l.contains("/pulls?state=open"))
            .count(),
        3,
        "{log}"
    );
    assert!(
        summary.contains("Open PR list unreadable after 3 attempts"),
        "{summary}"
    );
    Ok(())
}
