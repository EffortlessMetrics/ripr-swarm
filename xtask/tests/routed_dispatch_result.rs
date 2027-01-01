//! #5394: execute the checked-in Result shell, including a real manual
//! admission producer, without dispatching a workflow or creating a check.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const LIVE_PR: &str = r#"{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"full_name":"EffortlessMetrics/ripr-swarm"}},"base":{"ref":"main","repo":{"full_name":"EffortlessMetrics/ripr-swarm"}},"labels":[{"name":"merge-ready"}]}"#;

const LIVE_GRAPHQL: &str = r#"{"data":{"repository":{"pullRequest":{"headRefOid":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","reviewDecision":"APPROVED","mergeQueueEntry":{"id":"entry-10"},"reviewThreads":{"nodes":[],"pageInfo":{"hasNextPage":false,"endCursor":null}}}}}}"#;

const GROUP_HEAD: &str = "cccccccccccccccccccccccccccccccccccccccc";
const PR_HEAD: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
/// The admitted merge-group constituents the eligibility recheck binds to. A
/// single-entry group is the production shape (`min_entries_to_merge=1`), and
/// its tip must be the PR under test.
const CONSTITUENTS: &str = r#"[{"pr":10,"head":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","queue_entry":"entry-10","docs_only":false}]"#;
const NO_QUEUE_GUARD_JOBS: &str = r#"{"total_count":1,"jobs":[{"name":"Ripr Rust Small Result","conclusion":"failure","steps":[{"name":"Summarize routed result","conclusion":"failure"}]}]}"#;
const REPOSITORY: &str = "EffortlessMetrics/ripr-swarm";

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// A `max-changed-*` value the workflow wires, so the extracted action body
/// certifies the same limits the gate uses instead of a third copy (#14513).
fn wired_input(name: &str) -> Result<String, String> {
    let workflow = fs::read_to_string(root().join(".github/workflows/routed-rust.yml"))
        .map_err(|e| e.to_string())?;
    let key = format!("{name}:");
    let mut values = Vec::new();
    for rest in workflow.split(&key).skip(1) {
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix('\'')
            .ok_or_else(|| format!("{name} value must be quoted"))?;
        let end = rest
            .find('\'')
            .ok_or_else(|| format!("{name} value must close"))?;
        values.push(rest[..end].to_string());
    }
    assert_eq!(values.len(), 2, "expected two {name} inputs");
    assert_eq!(values[0], values[1], "{name} inputs disagree");
    Ok(values[0].clone())
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Self, String> {
        let parent = std::env::temp_dir();
        fs::create_dir_all(&parent).map_err(|e| e.to_string())?;
        let path = parent.join(format!(
            "ripr-dispatch-result-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workflow() -> Result<String, String> {
    fs::read_to_string(root().join(".github/workflows/routed-rust.yml")).map_err(|e| e.to_string())
}

fn result_step(source: &str) -> Result<&str, String> {
    let (_, job) = source
        .split_once("\n  result:\n")
        .ok_or("missing actual result job")?;
    let (_, step) = job
        .split_once("      - name: Summarize routed result\n")
        .ok_or("missing actual Result step")?;
    Ok(step)
}

fn result_shell(step: &str) -> Result<String, String> {
    let (_, body) = step
        .split_once("        run: |\n")
        .ok_or("missing Result shell")?;
    body.lines()
        .map(|line| {
            if line.is_empty() {
                Ok("")
            } else {
                line.strip_prefix("          ")
                    .ok_or("unexpected Result shell nesting")
            }
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|lines| lines.join("\n"))
        .map_err(str::to_string)
}

/// The run identity the eligibility step must find for `event`: the PR head
/// for a label request, the queue-entry commit for a merge-group request.
fn request_identity(event: &str) -> (&'static str, String) {
    if event == "merge_group" {
        (GROUP_HEAD, format!("Merge queue {GROUP_HEAD}"))
    } else {
        (PR_HEAD, format!("Merge-ready request {PR_HEAD}"))
    }
}

fn run_entry(event: &str, id: u64, number: u64, attempt: u64) -> serde_json::Value {
    let (head, title) = request_identity(event);
    serde_json::json!({
        "id": id,
        "run_number": number,
        "run_attempt": attempt,
        "workflow_id": 7,
        "head_sha": head,
        "event": event,
        "display_title": title,
        "repository": {"full_name": REPOSITORY},
    })
}

fn runs_page(total: u64, runs: &[serde_json::Value]) -> String {
    serde_json::json!({"total_count": total, "workflow_runs": runs}).to_string()
}

fn queue_guard_jobs(failed_lanes: &[&str]) -> String {
    let lanes = [
        "Ripr Rust Small on GitHub Hosted / Rust gates",
        "Ripr Rust Small tests on GitHub Hosted / Rust tests shard 1 of 2",
        "Ripr Rust Small tests on GitHub Hosted / Rust tests shard 2 of 2",
    ];
    let jobs: Vec<_> = lanes
        .iter()
        .map(|name| {
            let failed = failed_lanes.contains(name);
            let steps = if failed {
                vec![
                    serde_json::json!({
                        "name": "Check native queue group before test build",
                        "conclusion": "success",
                        "completed_at": "2026-12-06T00:00:00Z",
                    }),
                    serde_json::json!({
                        "name": "Check native queue group before required tests",
                        "conclusion": "failure",
                        "completed_at": "2026-12-06T00:17:00Z",
                    }),
                ]
            } else {
                vec![serde_json::json!({
                    "name": "Check native queue group before required tests",
                    "conclusion": "success",
                    "completed_at": "2026-12-06T00:00:00Z",
                })]
            };
            serde_json::json!({
                "name": name,
                "conclusion": if failed { "failure" } else { "success" },
                "steps": steps,
            })
        })
        .collect();
    serde_json::json!({"total_count": jobs.len(), "jobs": jobs}).to_string()
}

/// This invocation (run 100, number 7, attempt 1) and a page listing only it.
fn current_runs(event: &str) -> (String, String) {
    let own = run_entry(event, 100, 7, 1);
    (own.to_string(), runs_page(1, &[own]))
}

fn run_result(
    source: &str,
    event: &str,
    reference: &str,
    admission: &str,
    status: &str,
    overrides: &[(&str, &str)],
) -> Result<(bool, String), String> {
    let scratch = Scratch::new()?;
    let step = result_step(source)?;
    let mut env = BTreeMap::new();
    let (own_run, first_page) = current_runs(event);
    // Derive the consumed inputs from the actual step, then give its child
    // outcomes a successful fixture. Tests vary authoritative inputs below.
    for line in step
        .split("        run: |\n")
        .next()
        .ok_or("missing env")?
        .lines()
    {
        if let Some((name, _)) = line
            .strip_prefix("          ")
            .and_then(|l| l.split_once(':'))
        {
            env.insert(name.to_string(), "success".to_string());
        }
    }
    for (name, value) in [
        ("EVENT_NAME", event),
        ("WORKFLOW_REF", reference),
        ("ADMISSION_RESULT", admission),
        ("ADMISSION_STATUS", status),
        ("ADMISSION_REASON", "fixture"),
        ("PROOF_PHASE", "qualification"),
        // The H-only policy preflight (#17438) is skipped in every qualification.
        ("ADMISSION_POLICY_RESULT", "skipped"),
        ("TRUSTED_ADMISSION_GENERATION", ""),
        ("REQUEST_BASE_REF", "main"),
        ("ADMISSION_HEAD", PR_HEAD),
        ("TARGET", "github"),
        ("DOCS_ONLY", "false"),
        ("LABEL_NAME", "merge-ready"),
        ("REPOSITORY", "EffortlessMetrics/ripr-swarm"),
        ("PR_NUMBER", "10"),
        ("EXPECTED_HEAD", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        ("EXPECTED_REQUEST", "100-1"),
        ("GITHUB_RUN_ID", "100"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("EXPECTED_QUEUE_ENTRY", "entry-10"),
        ("CONSTITUENTS", CONSTITUENTS),
        ("MOCK_PR", LIVE_PR),
        ("MOCK_GRAPHQL", LIVE_GRAPHQL),
        ("GROUP_HEAD_SHA", GROUP_HEAD),
        ("GITHUB_SHA", GROUP_HEAD),
        ("GROUP_HEAD_REF", "refs/heads/gh-readonly-queue/main/pr-10-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        ("GITHUB_REF", "refs/heads/gh-readonly-queue/main/pr-10-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        ("MOCK_QUEUE_REF", r#"{"ref":"refs/heads/gh-readonly-queue/main/pr-10-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","object":{"type":"commit","sha":"cccccccccccccccccccccccccccccccccccccccc"}}"#),
        ("MOCK_RUN", own_run.as_str()),
        ("MOCK_RUNS_1", first_page.as_str()),
        ("MOCK_JOBS", NO_QUEUE_GUARD_JOBS),
    ]
    .into_iter()
    .chain(overrides.iter().copied())
    {
        env.insert(name.to_string(), value.to_string());
    }
    let expected_formatting = format!(
        "rustfmt-v1:{REPOSITORY}:{GROUP_HEAD}:{}:{}:1.100.0",
        env.get("GITHUB_RUN_ID").ok_or("missing run ID")?,
        env.get("GITHUB_RUN_ATTEMPT").ok_or("missing attempt")?
    );
    env.insert(
        "EXPECTED_FORMATTING_RECEIPT".to_string(),
        expected_formatting.clone(),
    );
    let formatting = if env.get("PROOF_PHASE").map(String::as_str) == Some("qualification")
        && env.get("DOCS_ONLY").map(String::as_str) == Some("false")
    {
        expected_formatting
    } else {
        String::new()
    };
    env.insert("FORMATTING_RECEIPT".to_string(), formatting);
    let summary = scratch.0.join("summary");
    // Passed as a file, not `-c <script>`: Windows argv quoting mangles a
    // multi-line script before bash sees it (#9272).
    let script = scratch.0.join("result.sh");
    fs::write(&script, result_shell(step)?).map_err(|e| e.to_string())?;
    let gh = scratch.0.join("gh");
    fs::write(
        &gh,
        r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "$MOCK_CALLS.log"
# Repeat the last response when a bounded retry exhausts its fixture sequence.
respond() {
  kind=$1
  sequence=$2
  count=0
  [ ! -f "$MOCK_CALLS.$kind" ] || read -r count < "$MOCK_CALLS.$kind"
  printf '%s\n' "$((count + 1))" > "$MOCK_CALLS.$kind"
  response=$(printf '%s' "$sequence" | jq -ce --argjson n "$count" '.[([$n, length - 1] | min)]')
  # Scalars are compared as text; drop a CR a native jq could append.
  delay=$(printf '%s' "$response" | jq -r '.hang_seconds // 0' | tr -d '\r')
  [ "$delay" = 0 ] || /bin/sleep "$delay"
  if printf '%s' "$response" | jq -e 'has("raw_stdout")' >/dev/null; then
    printf '%s' "$response" | jq -jr '.raw_stdout'
  else
    if [ "$kind" = pr ]; then
      status=$(printf '%s' "$response" | jq -r '.status // 200' | tr -d '\r')
      printf 'HTTP/2.0 %s Fixture\ncontent-type: application/json\r\n\r\n' "$status"
    fi
    printf '%s' "$response" | jq -jr '.body'
  fi
  printf '%s' "$response" | jq -r '.error // empty' >&2
  exit "$(printf '%s' "$response" | jq -r '.exit // 0' | tr -d '\r')"
}
endpoint=$2
[ "$endpoint" != --hostname ] || endpoint=$4
case "$endpoint" in
  repos/*/git/ref/heads/gh-readonly-queue/main/pr-10-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb)
    [ "$MOCK_QUEUE_REF" != fail ] || exit 99
    printf '%s\n' "$MOCK_QUEUE_REF" ;;
  graphql)
    [ -z "${MOCK_GRAPHQL_RESPONSES:-}" ] || respond graphql "$MOCK_GRAPHQL_RESPONSES"
    case "$*" in
      *cursor=next*) printf '%s\n' "${MOCK_GRAPHQL_NEXT:-$MOCK_GRAPHQL}" ;;
      *) printf '%s\n' "$MOCK_GRAPHQL" ;;
    esac ;;
  repos/*/actions/runs/100)
    [ "$MOCK_RUN" != fail ] || exit 99
    printf '%s\n' "$MOCK_RUN" ;;
  repos/*/actions/runs/100/jobs?*)
    [ "${MOCK_JOBS-fail}" != fail ] || exit 99
    printf '%s\n' "$MOCK_JOBS" ;;
  repos/*/actions/workflows/*/runs?*)
    case "${endpoint##*page=}" in
      1) page="${MOCK_RUNS_1-fail}" ;;
      2) page="${MOCK_RUNS_2-fail}" ;;
      *) page=fail ;;
    esac
    [ "$page" != fail ] || exit 99
    printf '%s\n' "$page" ;;
  repos/*/pulls/10)
    [ "$#" -eq 5 ] && [ "$3" = --method ] && [ "$4" = GET ] && [ "$5" = --include ] || exit 96
    [ -z "${MOCK_PR_RESPONSES:-}" ] || respond pr "$MOCK_PR_RESPONSES"
    printf 'HTTP/2.0 200 OK\ncontent-type: application/json\r\n\r\n'
    if [ -f "$MOCK_CALLS" ]; then printf '%s\n' "${MOCK_PR_AFTER:-$MOCK_PR}"
    else : > "$MOCK_CALLS"; printf '%s\n' "$MOCK_PR"; fi ;;
  *) exit 97 ;;
esac
"#,
    )
    .map_err(|e| e.to_string())?;
    // A native Windows jq translates LF to CRLF in text mode, corrupting the
    // scalar reads above and the byte-exact raw frames. `-b` (binary) keeps LF
    // and is accepted on every host, so the shell under test and the mock
    // both see the same bytes everywhere.
    let real_jq = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .flat_map(|dir| [dir.join("jq"), dir.join("jq.exe")])
        .find(|candidate| candidate.is_file())
        .ok_or("jq not found on PATH")?;
    env.insert(
        "MOCK_REAL_JQ".to_string(),
        real_jq.to_string_lossy().replace('\\', "/"),
    );
    let jq = scratch.0.join("jq");
    fs::write(&jq, "#!/bin/sh\nexec \"$MOCK_REAL_JQ\" -b \"$@\"\n").map_err(|e| e.to_string())?;
    let sleep = scratch.0.join("sleep");
    fs::write(
        &sleep,
        "#!/bin/sh\n[ \"$#\" -eq 1 ] && [ \"$1\" = 1 ] || exit 96\nprintf 'BACKOFF %s\\n' \"$1\" >> \"$MOCK_CALLS.log\"\n",
    )
    .map_err(|e| e.to_string())?;
    // Production runs on Ubuntu with GNU timeout. Other test hosts only invoke
    // controlled, immediate fixtures; Linux below exercises the real deadline.
    // The step bounds its PR reads at 15s and its queue-jobs read at 10s
    // (#17183); any other spelling is refused so a changed call stays visible.
    #[cfg(not(target_os = "linux"))]
    {
        let timeout = scratch.0.join("timeout");
        fs::write(
            &timeout,
            "#!/bin/sh\n[ \"$1\" = --kill-after=1s ] || exit 96\ncase \"$2\" in 10s|15s) ;; *) exit 96 ;; esac\nshift 2\nexec \"$@\"\n",
        )
        .map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&timeout, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        fs::set_permissions(&sleep, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        fs::set_permissions(&jq, fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    let paths = std::iter::once(scratch.0.clone())
        .chain(std::env::split_paths(
            &std::env::var_os("PATH").ok_or("PATH unavailable")?,
        ))
        .collect::<Vec<_>>();
    env.insert(
        "MOCK_CALLS".to_string(),
        scratch.0.join("calls").to_string_lossy().into_owned(),
    );
    let run_shell = |script: &PathBuf, bindings: &BTreeMap<String, String>| {
        Command::new("bash")
            .arg("-e")
            .arg(script)
            .env_clear()
            .envs(bindings)
            .env(
                "PATH",
                std::env::join_paths(&paths).map_err(|e| e.to_string())?,
            )
            .env("GITHUB_STEP_SUMMARY", &summary)
            .output()
            .map_err(|e| e.to_string())
    };
    let mut eligibility = true;
    let mut eligibility_outcome = "skipped";
    let mut eligibility_log = String::new();
    if admission == "success"
        && status == "admitted"
        && (event == "merge_group"
            || (event == "pull_request"
                && env
                    .get("LABEL_NAME")
                    .is_some_and(|label| label == "merge-ready")))
    {
        let (_, job) = source
            .split_once("      - name: Recheck initially admitted eligibility\n")
            .ok_or("missing actual eligibility step")?;
        let (step, _) = job
            .split_once("      - name: Require the extension e2e result for the admitted head\n")
            .ok_or("missing summary after eligibility")?;
        let eligibility_script = scratch.0.join("eligibility.sh");
        fs::write(&eligibility_script, result_shell(step)?).map_err(|e| e.to_string())?;
        let output = run_shell(&eligibility_script, &env)?;
        eligibility = output.status.success();
        eligibility_log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        eligibility_outcome = if eligibility { "success" } else { "failure" };
    }
    env.insert(
        "ELIGIBILITY_RESULT".to_string(),
        eligibility_outcome.to_string(),
    );
    // The extension e2e step (#12122, #12252) judges this run's own `needs`
    // results for admitted pull_request and merge_group requests; its verdict
    // matrix is exercised by repo-policy's docs_only_routing.
    let env_phase_is_qualification = env
        .get("PROOF_PHASE")
        .is_some_and(|phase| phase == "qualification");
    env.insert(
        "VSCODE_CHECK_RESULT".to_string(),
        if matches!(event, "pull_request" | "merge_group")
            && eligibility_outcome != "skipped"
            && env_phase_is_qualification
        {
            "success"
        } else {
            "skipped"
        }
        .to_string(),
    );
    let output = run_shell(&script, &env)?;
    let report =
        fs::read_to_string(summary).map_err(|e| format!("missing summary: {e}; {output:?}"))?;
    assert!(report.contains("### Ripr Rust Small Result"));
    let calls = fs::read_to_string(scratch.0.join("calls.log")).unwrap_or_default();
    // The eligibility step's own log follows the summary so a test can read
    // the stage it named when it refused (#8858).
    Ok((
        eligibility && output.status.success(),
        format!("{report}\n{eligibility_log}\nAPI calls:\n{calls}"),
    ))
}

#[test]
fn branch_dispatch_cannot_qualify_even_when_every_child_succeeds() -> Result<(), String> {
    for reference in ["refs/heads/fix/5394", "refs/tags/v0.11.0", "", "main"] {
        let (success, report) = run_result(
            &workflow()?,
            "workflow_dispatch",
            reference,
            "success",
            "not_applicable",
            &[],
        )?;
        assert!(
            !success,
            "diagnostic dispatch must not qualify: {reference}: {report}"
        );
        assert!(
            report.contains("diagnostic-only"),
            "must explain the event refusal: {report}"
        );
    }
    Ok(())
}

#[test]
fn ready_and_main_authorities_keep_real_child_result_checks() -> Result<(), String> {
    for (event, reference, status) in [
        ("pull_request", "refs/pull/10/merge", "admitted"),
        (
            "merge_group",
            "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
            "admitted",
        ),
        ("workflow_dispatch", "refs/heads/main", "not_applicable"),
        ("workflow_dispatch", "refs/heads/master", "not_applicable"),
        ("push", "refs/heads/main", "not_applicable"),
    ] {
        assert!(run_result(&workflow()?, event, reference, "success", status, &[])?.0);
        assert!(
            !run_result(
                &workflow()?,
                event,
                reference,
                "success",
                status,
                &[("GITHUB_RESULT", "failure")]
            )?
            .0
        );
    }
    for (admission, status) in [
        ("failure", "admitted"),
        ("success", "refused"),
        ("success", ""),
    ] {
        assert!(
            !run_result(
                &workflow()?,
                "pull_request",
                "refs/pull/10/merge",
                admission,
                status,
                &[]
            )?
            .0
        );
    }
    assert!(
        run_result(
            &workflow()?,
            "pull_request",
            "refs/pull/10/merge",
            "success",
            "admitted",
            &[("DOCS_ONLY", "true")]
        )?
        .0
    );
    assert!(
        !run_result(
            &workflow()?,
            "pull_request",
            "refs/pull/10/merge",
            "success",
            "admitted",
            &[("DOCS_ONLY", "true"), ("DOCS_GATE_RESULT", "skipped")]
        )?
        .0
    );
    Ok(())
}

#[test]
fn refused_admission_summary_names_the_concrete_detail() -> Result<(), String> {
    let detail = "missing or placeholder PR body line(s): Governing issue or accepted claim:, Acceptance delta (one sentence):";
    let (success, report) = run_result(
        &workflow()?,
        "pull_request",
        "refs/pull/10/merge",
        "failure",
        "refused",
        &[
            ("ADMISSION_REASON", "claim_identity_missing"),
            ("ADMISSION_DETAIL", detail),
        ],
    )?;
    assert!(!success, "refused admission must fail the result: {report}");
    assert!(
        report.contains("claim_identity_missing") && report.contains(detail),
        "result summary must name the single concrete refusal reason, got: {report}"
    );
    Ok(())
}

#[test]
fn hard_cut_refusal_of_admitted_candidate_names_the_cut_reason() -> Result<(), String> {
    let cut_detail = "the active hard-cut freeze refuses ordinary qualification";
    let (success, report) = run_result(
        &workflow()?,
        "pull_request",
        "refs/pull/10/merge",
        "failure",
        "admitted",
        &[
            ("ADMISSION_REASON", "candidate_current_unique_bounded"),
            ("ADMISSION_DETAIL", ""),
            ("ADMISSION_CUT_STATUS", "refused"),
            ("ADMISSION_CUT_REASON", "cut_frozen"),
            ("ADMISSION_CUT_DETAIL", cut_detail),
        ],
    )?;
    assert!(!success, "hard-cut refusal must fail the result: {report}");
    assert!(
        report.contains("hard-cut admission refused: cut_frozen")
            && report.contains(cut_detail)
            && report.contains("- admission cut reason: `cut_frozen`"),
        "result must carry the hard-cut refusal reason, got: {report}"
    );
    assert!(
        !report.contains("candidate_current_unique_bounded —"),
        "result must not pair the success reason with the cut detail, got: {report}"
    );
    Ok(())
}

/// #11736 Proposal B v1: the result report carries the live ownership claims
/// next to the competing PRs row, without failing an admitted qualification.
#[test]
fn live_ownership_claims_surface_in_the_result_report() -> Result<(), String> {
    let claims = "root (@steven), updated 40m";
    let (success, report) = run_result(
        &workflow()?,
        "pull_request",
        "refs/pull/10/merge",
        "success",
        "admitted",
        &[
            ("ADMISSION_REASON", "candidate_current_unique_bounded"),
            ("ADMISSION_CONCURRENT_CLAIMS", claims),
        ],
    )?;
    assert!(
        success,
        "a live ownership claim annotates the run, it must not fail it: {report}"
    );
    assert!(
        report.contains(&format!("- concurrent claims: `{claims}`")),
        "result summary must carry the concurrent claims row next to competing PRs, got: {report}"
    );
    Ok(())
}

#[test]
fn manual_admission_producer_does_not_supply_pr_qualification() -> Result<(), String> {
    let scratch = Scratch::new()?;
    let action = root().join(".github/actions/pr-candidate-admission");
    let source = fs::read_to_string(action.join("action.yml")).map_err(|e| e.to_string())?;
    let (_, body) = source
        .split_once("      run: |\n")
        .ok_or("missing action shell")?;
    let shell = body
        .lines()
        .map(|line| line.strip_prefix("        ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    let outputs = scratch.0.join("outputs");
    let script = scratch.0.join("action.sh");
    fs::write(&script, &shell).map_err(|e| e.to_string())?;
    let output = Command::new("bash")
        .arg("-e")
        .arg(&script)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").ok_or("PATH unavailable")?)
        .env("GITHUB_ACTION_PATH", action)
        .env("GITHUB_WORKSPACE", root())
        .env("GITHUB_OUTPUT", &outputs)
        .env("GITHUB_STEP_SUMMARY", scratch.0.join("summary"))
        .env("ADMISSION_MODE", "admit")
        .env("ADMISSION_PR_NUMBER", "")
        .env(
            "ADMISSION_MAX_CHANGED_FILES",
            wired_input("max-changed-files")?,
        )
        .env(
            "ADMISSION_MAX_CHANGED_LINES",
            wired_input("max-changed-lines")?,
        )
        .output()
        .map_err(|e| e.to_string())?;
    assert!(output.status.success(), "{output:?}");
    let outputs = fs::read_to_string(outputs).map_err(|e| e.to_string())?;
    let status = outputs
        .lines()
        .find_map(|line| line.strip_prefix("status="))
        .ok_or("no producer status")?;
    assert_eq!(status, "not_applicable");
    assert!(outputs.contains("cut_reason=cut_non_pull_request_invocation"));
    assert!(
        !run_result(
            &workflow()?,
            "workflow_dispatch",
            "refs/heads/fix/5394",
            "success",
            status,
            &[]
        )?
        .0
    );
    assert!(
        run_result(
            &workflow()?,
            "workflow_dispatch",
            "refs/heads/main",
            "success",
            status,
            &[]
        )?
        .0
    );
    Ok(())
}

#[test]
fn event_identity_is_wired_from_github_not_candidate_inputs() -> Result<(), String> {
    let source = workflow()?;
    let step = result_step(&source)?;
    assert!(step.contains("          EVENT_NAME: ${{ github.event_name }}\n"));
    assert!(step.contains("          WORKFLOW_REF: ${{ github.ref }}\n"));
    assert!(!source.contains("    continue-on-error: true"));
    Ok(())
}

#[test]
fn hosted_result_requires_both_gates_and_complete_sharded_tests() -> Result<(), String> {
    let result = |overrides: &[(&str, &str)]| {
        run_result(
            &workflow()?,
            "pull_request",
            "refs/pull/10/merge",
            "success",
            "admitted",
            overrides,
        )
    };
    // Green hosted gates alone are not a green result (#10507, #14200).
    assert!(result(&[])?.0);
    for tests in ["failure", "cancelled", "skipped", ""] {
        let (success, report) = result(&[("GITHUB_TESTS_RESULT", tests)])?;
        assert!(
            !success,
            "hosted tests `{tests}` must fail the result: {report}"
        );
        assert!(report.contains("sharded tests result"), "{report}");
    }
    // A stale private-host success is no longer a proof authority.
    let (success, report) = result(&[
        ("TARGET", "cx43"),
        ("CX43_RESULT", "success"),
        ("GITHUB_RESULT", "skipped"),
        ("GITHUB_TESTS_RESULT", "skipped"),
    ])?;
    assert!(!success, "retired private-host success qualified: {report}");
    assert!(report.contains("GitHub-hosted job result was skipped"));
    for gates in ["failure", "cancelled", "skipped", ""] {
        let (success, report) = result(&[("GITHUB_RESULT", gates)])?;
        assert!(!success, "hosted gates `{gates}` must fail: {report}");
        assert!(report.contains("GitHub-hosted job result was"));
    }
    Ok(())
}

#[test]
fn superseded_merge_group_is_not_reported_as_hosted_product_failure() -> Result<(), String> {
    let lanes = [
        "Ripr Rust Small on GitHub Hosted / Rust gates",
        "Ripr Rust Small tests on GitHub Hosted / Rust tests shard 1 of 2",
        "Ripr Rust Small tests on GitHub Hosted / Rust tests shard 2 of 2",
    ];
    let superseded = queue_guard_jobs(&lanes);
    let mut superseded_value: serde_json::Value =
        serde_json::from_str(&superseded).map_err(|error| error.to_string())?;
    let jobs = superseded_value
        .get_mut("jobs")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("superseded fixture jobs must be an array")?;
    jobs.push(serde_json::json!({
        "name": "Ripr Rust Small / Stop obsolete group after test failure",
        "conclusion": null,
        "steps": [{"name": "Stop the obsolete group", "conclusion": null}],
    }));
    let total_count = jobs.len();
    superseded_value["total_count"] = serde_json::json!(total_count);
    let superseded = superseded_value.to_string();
    let (success, report) = run_result(
        &workflow()?,
        "merge_group",
        "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
        "success",
        "admitted",
        &[
            ("GITHUB_RESULT", "failure"),
            ("GITHUB_TESTS_RESULT", "failure"),
            ("MOCK_JOBS", superseded.as_str()),
        ],
    )?;
    assert!(!success, "a superseded group cannot qualify: {report}");
    assert!(
        report.contains("merge-group composition superseded"),
        "{report}"
    );
    assert!(
        report.contains("- queue supersession: `superseded:3:3060:guard_only`"),
        "{report}"
    );
    assert!(report.contains("3 lane(s) stopped"), "{report}");
    assert!(
        report.contains("last-current-to-withheld window: 3060 runner-second(s)"),
        "{report}"
    );
    assert!(!report.contains("GitHub-hosted job result was"), "{report}");
    assert!(
        !report.contains("GitHub-hosted sharded tests result was"),
        "{report}"
    );

    let (success, report) = run_result(
        &workflow()?,
        "merge_group",
        "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
        "failure",
        "refused",
        &[
            ("GITHUB_RESULT", "failure"),
            ("MOCK_JOBS", superseded.as_str()),
        ],
    )?;
    assert!(!success, "{report}");
    assert!(
        report.contains("candidate admission result was failure"),
        "guard-only supersession must not hide an admission failure: {report}"
    );
    assert!(
        report.contains("merge-group composition superseded"),
        "{report}"
    );

    let current = queue_guard_jobs(&[]);
    let (success, report) = run_result(
        &workflow()?,
        "merge_group",
        "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
        "success",
        "admitted",
        &[
            ("GITHUB_RESULT", "failure"),
            ("MOCK_JOBS", current.as_str()),
        ],
    )?;
    assert!(!success, "{report}");
    assert!(
        report.contains("GitHub-hosted job result was failure"),
        "{report}"
    );

    let mut mixed_value: serde_json::Value =
        serde_json::from_str(&queue_guard_jobs(&lanes)).map_err(|error| error.to_string())?;
    mixed_value["jobs"][0]["steps"]
        .as_array_mut()
        .ok_or("steps array")?
        .push(serde_json::json!({
            "name": "Run required Rust tests",
            "conclusion": "failure",
            "completed_at": "2026-12-06T00:16:30Z",
        }));
    let mixed = mixed_value.to_string();
    let (success, report) = run_result(
        &workflow()?,
        "merge_group",
        "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
        "success",
        "admitted",
        &[
            ("GITHUB_RESULT", "failure"),
            ("GITHUB_TESTS_RESULT", "failure"),
            ("MOCK_JOBS", mixed.as_str()),
        ],
    )?;
    assert!(!success, "{report}");
    assert!(
        report.contains("GitHub-hosted job result was failure; merge-group composition superseded"),
        "an exact-tree failure remains primary, with supersession separate: {report}"
    );
    assert!(
        report.contains("- queue supersession: `superseded:3:3060:product_or_lane_failure`"),
        "{report}"
    );

    // #20606: a failed step of the PR evidence or Perl library tests job is a
    // product failure too; a job of another name is not a proof lane.
    for (name, kind) in [
        (
            "Ripr Rust Small on GitHub Hosted / PR evidence",
            "product_or_lane_failure",
        ),
        (
            "Ripr Rust Small on GitHub Hosted / Perl library tests",
            "product_or_lane_failure",
        ),
        ("Ripr Rust Small / PR evidence notes", "guard_only"),
    ] {
        let mut value: serde_json::Value =
            serde_json::from_str(&queue_guard_jobs(&lanes)).map_err(|error| error.to_string())?;
        let jobs = value["jobs"].as_array_mut().ok_or("jobs array")?;
        jobs.push(serde_json::json!({
            "name": name,
            "conclusion": "failure",
            "steps": [{
                "name": "PR evidence",
                "conclusion": "failure",
                "completed_at": "2026-12-06T00:16:30Z",
            }],
        }));
        let total = jobs.len();
        value["total_count"] = serde_json::json!(total);
        let frame = value.to_string();
        let (success, report) = run_result(
            &workflow()?,
            "merge_group",
            "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
            "success",
            "admitted",
            &[
                ("GITHUB_RESULT", "failure"),
                ("GITHUB_TESTS_RESULT", "failure"),
                ("MOCK_JOBS", frame.as_str()),
            ],
        )?;
        assert!(!success, "{report}");
        assert!(
            report.contains(&format!("- queue supersession: `superseded:3:3060:{kind}`")),
            "{name}: {report}"
        );
    }

    for malformed in [
        "{}",
        r#"{"total_count":2,"jobs":[]}"#,
        r#"{"total_count":1,"jobs":[{"name":"lane","steps":[{"name":"Check native queue group","conclusion":7}]}]}"#,
        "not json",
    ] {
        let (success, report) = run_result(
            &workflow()?,
            "merge_group",
            "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
            "success",
            "admitted",
            &[("GITHUB_RESULT", "failure"), ("MOCK_JOBS", malformed)],
        )?;
        assert!(!success, "{report}");
        assert!(
            report.contains("- queue supersession: `unknown`"),
            "{report}"
        );
        assert!(
            report.contains("GitHub-hosted job result was failure"),
            "{report}"
        );
    }
    Ok(())
}

#[test]
fn final_eligibility_requires_the_live_exact_queue_ref() -> Result<(), String> {
    let source = workflow()?;
    let run = |controls: &[(&str, &str)]| {
        run_result(
            &source,
            "merge_group",
            "refs/heads/main",
            "success",
            "admitted",
            controls,
        )
    };
    let (success, report) = run(&[])?;
    assert!(success, "current queue ref: {report}");
    for control in [
        ("MOCK_QUEUE_REF", "fail"),
        ("MOCK_QUEUE_REF", "{}"),
        (
            "MOCK_QUEUE_REF",
            r#"{"ref":"refs/heads/gh-readonly-queue/main/pr-10-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","object":{"type":"commit","sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}}"#,
        ),
        (
            "MOCK_QUEUE_REF",
            r#"{"ref":"refs/heads/main","object":{"type":"commit","sha":"cccccccccccccccccccccccccccccccccccccccc"}}"#,
        ),
        ("GITHUB_SHA", PR_HEAD),
        ("GITHUB_REF", "refs/heads/main"),
    ] {
        let (passed, log) = run(&[control])?;
        assert!(
            !passed && log.contains("stage queue_ref "),
            "control {control:?}: {log}"
        );
    }
    Ok(())
}

#[test]
fn terminal_result_rejects_late_eligibility_changes_and_old_attempts() -> Result<(), String> {
    let source = workflow()?;
    let bad_prs = [
        LIVE_PR.replace("\"open\"", "\"closed\""),
        LIVE_PR.replace("\"draft\":false", "\"draft\":true"),
        LIVE_PR.replace(&"a".repeat(40), &"b".repeat(40)),
        LIVE_PR.replace("\"main\"", "\"other\""),
    ];
    let bad_frames = [
        "{}".to_string(),
        r#"{"errors":[{"message":"refused"}]}"#.to_string(),
        LIVE_GRAPHQL.replace("APPROVED", "CHANGES_REQUESTED"),
        LIVE_GRAPHQL.replace(r#""reviewDecision":"APPROVED","#, ""),
        LIVE_GRAPHQL.replace("\"nodes\":[]", "\"nodes\":[{\"isResolved\":false}]"),
        LIVE_GRAPHQL.replace("\"hasNextPage\":false", "\"hasNextPage\":null"),
    ];
    for event in ["pull_request", "merge_group"] {
        for (name, value) in bad_prs
            .iter()
            .map(|v| ("MOCK_PR", v.as_str()))
            .chain(bad_frames.iter().map(|v| ("MOCK_GRAPHQL", v.as_str())))
            .chain([
                ("EXPECTED_HEAD", ""),
                ("EXPECTED_REQUEST", "100-0"),
                ("GITHUB_RUN_ATTEMPT", "2"),
            ])
        {
            let (success, report) = run_result(
                &source,
                event,
                "refs/pull/10/merge",
                "success",
                "admitted",
                &[(name, value)],
            )?;
            assert!(
                !success,
                "late {name}={value} must refuse {event}: {report}"
            );
        }
        let changed = LIVE_PR.replace(&"a".repeat(40), &"b".repeat(40));
        assert!(
            !run_result(
                &source,
                event,
                "refs/pull/10/merge",
                "success",
                "admitted",
                &[("MOCK_PR_AFTER", &changed)]
            )?
            .0,
            "a head change during final review must refuse"
        );
    }
    let no_required_review = LIVE_GRAPHQL.replace("\"APPROVED\"", "null");
    assert!(
        run_result(
            &source,
            "pull_request",
            "pr",
            "success",
            "admitted",
            &[("MOCK_GRAPHQL", &no_required_review)]
        )?
        .0,
        "a present nullable decision remains valid"
    );
    let withdrawn = LIVE_PR.replace(r#"[{"name":"merge-ready"}]"#, "[]");
    assert!(
        !run_result(
            &source,
            "pull_request",
            "refs/pull/10/merge",
            "success",
            "admitted",
            &[("MOCK_PR", &withdrawn)]
        )?
        .0
    );
    for frame in [
        LIVE_GRAPHQL.replace("entry-10", "entry-11"),
        LIVE_GRAPHQL.replace(r#"{"id":"entry-10"}"#, "null"),
    ] {
        assert!(
            !run_result(
                &source,
                "merge_group",
                "queue",
                "success",
                "admitted",
                &[("MOCK_GRAPHQL", &frame)]
            )?
            .0,
            "withdrawn/replaced queue entry must refuse"
        );
    }
    let page = LIVE_GRAPHQL.replace(
        r#""hasNextPage":false,"endCursor":null"#,
        r#""hasNextPage":true,"endCursor":"next""#,
    );
    let blocked = LIVE_GRAPHQL.replace(r#""nodes":[]"#, r#""nodes":[{"isResolved":false}]"#);
    assert!(
        run_result(
            &source,
            "pull_request",
            "pr",
            "success",
            "admitted",
            &[("MOCK_GRAPHQL", &page), ("MOCK_GRAPHQL_NEXT", LIVE_GRAPHQL)]
        )?
        .0
    );
    assert!(
        !run_result(
            &source,
            "pull_request",
            "pr",
            "success",
            "admitted",
            &[("MOCK_GRAPHQL", &page), ("MOCK_GRAPHQL_NEXT", &blocked)]
        )?
        .0
    );
    Ok(())
}

#[test]
fn h_only_policy_preflight_cannot_run_in_a_qualification() -> Result<(), String> {
    // #17438: the policy preflight job belongs to H admission. A qualification
    // that reports it as anything but skipped is not the expected layout.
    let source = workflow()?;
    for event in ["pull_request", "merge_group"] {
        let (success, report) = run_result(&source, event, "pr", "success", "admitted", &[])?;
        assert!(
            success,
            "{event}: skipped policy preflight should qualify: {report}"
        );
        for outcome in ["success", "failure", "cancelled", ""] {
            let (success, report) = run_result(
                &source,
                event,
                "pr",
                "success",
                "admitted",
                &[("ADMISSION_POLICY_RESULT", outcome)],
            )?;
            assert!(
                !success,
                "{event}: qualification accepted policy {outcome:?}: {report}"
            );
        }
    }
    Ok(())
}

#[test]
fn native_h_admission_keeps_the_real_terminal_currentness_guard() -> Result<(), String> {
    let source = workflow()?;
    let mut bindings = vec![
        ("PROOF_PHASE", "admission"),
        ("TRUSTED_ADMISSION_GENERATION", "native-h-admission-v1"),
        ("GITHUB_RESULT", "skipped"),
        ("GITHUB_TESTS_RESULT", "skipped"),
        ("DOCS_GATE_RESULT", "skipped"),
        ("VSCODE_SELECT_RESULT", "skipped"),
        ("VSCODE_E2E_RESULT", "skipped"),
        ("GITHUB_PR_EVIDENCE", ""),
        ("ADMISSION_POLICY_RESULT", "success"),
    ];
    let result = |source: &str, bindings: &[(&str, &str)]| {
        run_result(
            source,
            "pull_request",
            "pr",
            "success",
            "admitted",
            bindings,
        )
    };
    let (success, report) = result(&source, &bindings)?;
    assert!(success, "current H admission should pass: {report}");
    assert!(report.contains("current H admitted"));
    let closed = LIVE_PR.replace("\"open\"", "\"closed\"");
    let draft = LIVE_PR.replace("\"draft\":false", "\"draft\":true");
    let moved = LIVE_PR.replace(PR_HEAD, &"b".repeat(40));
    let withdrawn = LIVE_PR.replace(r#"[{"name":"merge-ready"}]"#, "[]");
    let blocking_review = LIVE_GRAPHQL.replace("APPROVED", "CHANGES_REQUESTED");
    let unresolved = LIVE_GRAPHQL.replace("\"nodes\":[]", "\"nodes\":[{\"isResolved\":false}]");
    let page = LIVE_GRAPHQL.replace(
        r#""hasNextPage":false,"endCursor":null"#,
        r#""hasNextPage":true,"endCursor":"next""#,
    );
    for (name, value) in [
        ("MOCK_PR", closed.as_str()),
        ("MOCK_PR", draft.as_str()),
        ("MOCK_PR", moved.as_str()),
        ("MOCK_PR", withdrawn.as_str()),
        ("MOCK_PR_AFTER", moved.as_str()),
        ("MOCK_GRAPHQL", blocking_review.as_str()),
        ("MOCK_GRAPHQL", unresolved.as_str()),
        ("EXPECTED_HEAD", ""),
        ("EXPECTED_REQUEST", "100-0"),
        ("GITHUB_RUN_ATTEMPT", "2"),
        ("REQUEST_BASE_REF", "maintenance"),
        ("REQUEST_BASE_REF", "master"),
        ("REQUEST_BASE_REF", ""),
        ("SOURCE_REVIEW_RESULT", "failure"),
        ("SOURCE_REVIEW_RESULT", "skipped"),
        ("SOURCE_REVIEW_RESULT", ""),
        ("ADMISSION_POLICY_RESULT", "failure"),
        ("ADMISSION_POLICY_RESULT", "cancelled"),
        ("ADMISSION_POLICY_RESULT", "skipped"),
        ("ADMISSION_POLICY_RESULT", ""),
    ] {
        bindings.push((name, value));
        let (success, report) = result(&source, &bindings)?;
        assert!(!success, "H admission accepted {name}={value}: {report}");
        bindings.pop();
    }
    bindings.extend([
        ("MOCK_GRAPHQL", page.as_str()),
        ("MOCK_GRAPHQL_NEXT", unresolved.as_str()),
    ]);
    assert!(
        !result(&source, &bindings)?.0,
        "later unresolved page must refuse H"
    );
    bindings.truncate(bindings.len() - 2);
    let own = run_entry("pull_request", 100, 7, 1);
    let newer = run_entry("pull_request", 101, 8, 1);
    let runs = runs_page(2, &[own, newer]);
    bindings.push(("MOCK_RUNS_1", &runs));
    assert!(
        !result(&source, &bindings)?.0,
        "superseded H admission must refuse"
    );
    bindings.pop();

    // Same negative, deliberately removed production guard: the behavioral
    // check must expose the false green instead of merely counting an error.
    let guard = "            if current_eligibility; then break; else rc=$?; fi\n";
    assert_eq!(source.matches(guard).count(), 1);
    let removed = source.replace(guard, "            break\n");
    bindings.push(("MOCK_PR", &closed));
    assert!(
        result(&removed, &bindings)?.0,
        "control must expose stale H success"
    );
    Ok(())
}

#[test]
fn refused_eligibility_names_the_stage_that_refused() -> Result<(), String> {
    let source = workflow()?;
    let closed = LIVE_PR.replace("\"open\"", "\"closed\"");
    let unresolved = LIVE_GRAPHQL.replace("\"nodes\":[]", "\"nodes\":[{\"isResolved\":false}]");
    // This invocation is attempt 1; a run read showing attempt 2 is superseded.
    let advanced = run_entry("pull_request", 100, 7, 2);
    let advanced_run = advanced.to_string();
    let advanced_page = runs_page(1, &[advanced]);
    for (overrides, stage) in [
        (
            vec![("MOCK_PR_AFTER", closed.as_str())],
            "pull_request_state_after_threads",
        ),
        (
            vec![
                ("MOCK_RUN", advanced_run.as_str()),
                ("MOCK_RUNS_1", advanced_page.as_str()),
            ],
            "same_head_succession",
        ),
        (vec![("MOCK_PR", closed.as_str())], "pull_request_state"),
        (
            vec![("MOCK_GRAPHQL", unresolved.as_str())],
            "review_decision_and_threads",
        ),
        (vec![("EXPECTED_REQUEST", "100-0")], "admission_binding"),
    ] {
        let (success, report) = run_result(
            &source,
            "pull_request",
            "refs/pull/10/merge",
            "success",
            "admitted",
            &overrides,
        )?;
        assert!(!success, "{stage} must still refuse");
        assert!(
            report.contains(&format!("eligibility recheck refused at stage {stage} ")),
            "the refused stage must be named: {stage}\n{report}"
        );
    }
    // A partial retry can inherit admission from any earlier attempt.
    // A label cannot qualify a queue group, so recovery depends on the event.
    for (event, reference, attempt, request) in [
        ("pull_request", "refs/pull/10/merge", "2", "100-1"),
        ("merge_group", "queue", "2", "100-1"),
        ("merge_group", "queue", "3", "100-2"),
        ("merge_group", "queue", "3", "101-3"),
    ] {
        let (success, report) = run_result(
            &source,
            event,
            reference,
            "success",
            "admitted",
            &[
                ("GITHUB_RUN_ATTEMPT", attempt),
                ("EXPECTED_REQUEST", request),
            ],
        )?;
        assert!(!success, "a mismatched request must still refuse");
        assert!(
            report.contains("eligibility recheck refused at stage admission_binding")
                && report.contains(&format!("does not match run 100 attempt {attempt}."))
                && !report.contains("minted by attempt"),
            "{report}"
        );
        assert_eq!(
            report.contains("Re-queue the pull request"),
            event == "merge_group",
            "{report}"
        );
        assert_eq!(
            report.contains("re-add merge-ready"),
            event == "pull_request",
            "{report}"
        );
    }
    let (success, report) = run_result(
        &source,
        "pull_request",
        "refs/pull/10/merge",
        "success",
        "admitted",
        &[],
    )?;
    assert!(success, "a live request is unchanged");
    assert!(!report.contains("eligibility recheck refused"));
    assert!(!report.contains("Admission does not match"));
    Ok(())
}

fn read_response(body: &str, status: u16, exit: u8) -> serde_json::Value {
    serde_json::json!({"body": body, "status": status, "exit": exit})
}

fn with_read_responses(
    source: &str,
    event: &str,
    prs: &[serde_json::Value],
    graphs: &[serde_json::Value],
    extra: &[(&str, &str)],
) -> Result<(bool, String), String> {
    let prs = serde_json::to_string(prs).map_err(|e| e.to_string())?;
    let graph_sequence = serde_json::to_string(graphs).map_err(|e| e.to_string())?;
    let mut overrides = vec![("MOCK_PR_RESPONSES", prs.as_str())];
    if !graphs.is_empty() {
        overrides.push(("MOCK_GRAPHQL_RESPONSES", graph_sequence.as_str()));
    }
    overrides.extend_from_slice(extra);
    run_result(source, event, "pr", "success", "admitted", &overrides)
}

fn assert_read_counts(report: &str, prs: usize, graphs: usize, backoffs: usize) {
    for (prefix, expected) in [
        ("api repos/EffortlessMetrics/ripr-swarm/pulls/10 ", prs),
        ("api graphql ", graphs),
        ("BACKOFF 1", backoffs),
    ] {
        assert_eq!(
            report
                .lines()
                .filter(|line| line.starts_with(prefix))
                .count(),
            expected,
            "wrong count for {prefix}: {report}"
        );
    }
}

#[test]
fn transient_pr_reads_recollect_within_the_same_admission() -> Result<(), String> {
    let source = workflow()?;
    for event in ["pull_request", "merge_group"] {
        for status in [502, 503, 504] {
            for second_read in [false, true] {
                let mut prs = Vec::new();
                if second_read {
                    prs.push(read_response(LIVE_PR, 200, 0));
                }
                prs.push(read_response("unavailable", status, 1));
                prs.push(read_response(LIVE_PR, 200, 0));
                let (success, report) = with_read_responses(&source, event, &prs, &[], &[])?;
                assert!(success, "{event}, HTTP {status}: {report}");
                assert_read_counts(
                    &report,
                    if second_read { 4 } else { 3 },
                    if second_read { 2 } else { 1 },
                    1,
                );
                assert!(report.contains(&format!("native exit 1, HTTP {status}")));
            }
        }
    }
    Ok(())
}

#[test]
fn empty_transient_frames_recover() -> Result<(), String> {
    let source = workflow()?;
    let event = "pull_request";
    for status in [502, 503, 504] {
        for headers in ["content-type: application/json\r\n", ""] {
            let raw = format!("HTTP/2.0 {status} Fixture\n{headers}\r\n");
            let transient = serde_json::json!({"raw_stdout": raw, "exit": 1});
            for second_read in [false, true] {
                let mut prs = Vec::new();
                if second_read {
                    prs.push(read_response(LIVE_PR, 200, 0));
                }
                prs.push(transient.clone());
                prs.push(read_response(LIVE_PR, 200, 0));
                let (success, report) = with_read_responses(&source, event, &prs, &[], &[])?;
                assert!(success, "bodyless HTTP {status}: {report}");
                assert_read_counts(
                    &report,
                    if second_read { 4 } else { 3 },
                    if second_read { 2 } else { 1 },
                    1,
                );
                assert!(report.contains(&format!("native exit 1, HTTP {status}")));
            }
        }
    }
    Ok(())
}

#[test]
fn second_pr_read_retry_discards_reviews_threads_queue_and_pagination() -> Result<(), String> {
    let source = workflow()?;
    let page = LIVE_GRAPHQL.replace(
        r#""hasNextPage":false,"endCursor":null"#,
        r#""hasNextPage":true,"endCursor":"next""#,
    );
    for (event, changed) in [
        (
            "pull_request",
            LIVE_GRAPHQL.replace("APPROVED", "CHANGES_REQUESTED"),
        ),
        (
            "pull_request",
            LIVE_GRAPHQL.replace("\"nodes\":[]", "\"nodes\":[{\"isResolved\":false}]"),
        ),
        (
            "merge_group",
            LIVE_GRAPHQL.replace(r#"{"id":"entry-10"}"#, "null"),
        ),
    ] {
        let prs = [
            read_response(LIVE_PR, 200, 0),
            read_response("unavailable", 503, 1),
            read_response(LIVE_PR, 200, 0),
        ];
        let graphs = [
            read_response(&page, 200, 0),
            read_response(LIVE_GRAPHQL, 200, 0),
            read_response(&changed, 200, 0),
        ];
        let (success, report) = with_read_responses(&source, event, &prs, &graphs, &[])?;
        assert!(
            !success,
            "state changed during second-read backoff: {report}"
        );
        assert_read_counts(&report, 3, 3, 1);
        let cursors = report
            .lines()
            .filter(|line| line.starts_with("api graphql "))
            .map(|line| line.rsplit_once("cursor=").map(|(_, cursor)| cursor))
            .collect::<Vec<_>>();
        assert_eq!(cursors, [Some("null"), Some("next"), Some("null")]);
        assert!(report.contains("stage review_decision_and_threads"));
        assert!(!report.contains("api repos/EffortlessMetrics/ripr-swarm/actions/"));
    }
    Ok(())
}

#[test]
fn retrying_only_the_second_pr_read_exposes_the_stale_review_false_green() -> Result<(), String> {
    let source = workflow()?;
    let refusal = "                pr=; return \"$native\"\n";
    assert_eq!(source.matches(refusal).count(), 1);
    let only_pr_retry = source.replace(
        refusal,
        "                if [ \"$retry_pr_read\" = true ]; then retry_pr_read=false; sleep 1; read_pr \"$target_pr\" \"$target_head\"; return; fi\n                pr=; return \"$native\"\n",
    );
    let blocked = LIVE_GRAPHQL.replace("APPROVED", "CHANGES_REQUESTED");
    let prs = [
        read_response(LIVE_PR, 200, 0),
        read_response("unavailable", 503, 1),
        read_response(LIVE_PR, 200, 0),
    ];
    let graphs = [
        read_response(LIVE_GRAPHQL, 200, 0),
        read_response(&blocked, 200, 0),
    ];
    let (success, report) =
        with_read_responses(&only_pr_retry, "pull_request", &prs, &graphs, &[])?;
    assert!(
        success,
        "the wrong retry must expose the old-frame false green: {report}"
    );
    assert_read_counts(&report, 3, 1, 1);
    assert!(!with_read_responses(&source, "pull_request", &prs, &graphs, &[])?.0);
    Ok(())
}

#[test]
fn recovered_pr_read_still_refuses_changed_semantics_and_succession() -> Result<(), String> {
    let source = workflow()?;
    for changed in [
        LIVE_PR.replace("\"open\"", "\"closed\""),
        LIVE_PR.replace("\"draft\":false", "\"draft\":true"),
        LIVE_PR.replace(PR_HEAD, GROUP_HEAD),
        LIVE_PR.replace("\"main\"", "\"other\""),
        LIVE_PR.replace(REPOSITORY, "other/repository"),
        LIVE_PR.replace(r#"[{"name":"merge-ready"}]"#, "[]"),
    ] {
        let prs = [
            read_response("unavailable", 503, 1),
            read_response(&changed, 200, 0),
            read_response(LIVE_PR, 200, 0),
        ];
        let (success, report) = with_read_responses(&source, "pull_request", &prs, &[], &[])?;
        assert!(!success, "fresh PR predicates must refuse: {report}");
        assert_read_counts(&report, 2, 0, 1);
    }
    let advanced = run_entry("pull_request", 100, 7, 2).to_string();
    let prs = [
        read_response("unavailable", 503, 1),
        read_response(LIVE_PR, 200, 0),
    ];
    let (success, report) = with_read_responses(
        &source,
        "pull_request",
        &prs,
        &[],
        &[("MOCK_RUN", &advanced)],
    )?;
    assert!(!success, "a superseding attempt still refuses: {report}");
    assert_read_counts(&report, 3, 1, 1);
    assert!(report.contains("stage same_head_succession"));
    Ok(())
}

#[test]
fn freshly_admitted_attempt_two_can_recover_without_adopting_another_request() -> Result<(), String>
{
    let source = workflow()?;
    for event in ["pull_request", "merge_group"] {
        let own = run_entry(event, 100, 7, 2);
        let run = own.to_string();
        let page = runs_page(1, &[own]);
        let prs = [
            read_response("unavailable", 503, 1),
            read_response(LIVE_PR, 200, 0),
        ];
        let (success, report) = with_read_responses(
            &source,
            event,
            &prs,
            &[],
            &[
                ("GITHUB_RUN_ATTEMPT", "2"),
                ("EXPECTED_REQUEST", "100-2"),
                ("MOCK_RUN", &run),
                ("MOCK_RUNS_1", &page),
            ],
        )?;
        assert!(
            success,
            "a matching fresh admission remains valid: {report}"
        );
        assert_read_counts(&report, 3, 1, 1);
        assert!(report.contains("admission 100-2 is unchanged"));
    }
    Ok(())
}

#[test]
fn only_framed_transient_pr_failures_are_retried() -> Result<(), String> {
    let source = workflow()?;
    let mut terminal = Vec::new();
    for status in [401, 403, 404, 422, 429, 500] {
        let mut response = read_response("HTTP 503", status, 1);
        response["error"] = "gh: HTTP 503".into();
        terminal.push(response);
    }
    for exit in [0, 2, 99, 124, 137] {
        terminal.push(read_response(LIVE_PR, 503, exit));
        terminal.push(serde_json::json!({
            "raw_stdout": "HTTP/2.0 503 Fixture\n\r\n",
            "exit": exit
        }));
    }
    for body in [
        "{".to_string(),
        "".to_string(),
        "{}".to_string(),
        format!("{LIVE_PR}\n{LIVE_PR}"),
        format!("{{}}\n{LIVE_PR}"),
    ] {
        terminal.push(read_response(&body, 200, 0));
    }
    for raw in [
        LIVE_PR.to_string(),
        format!("HTTP/2.0 unknown\ncontent-type: application/json\r\n\r\n{LIVE_PR}"),
        format!("HTTP/2.0 200 OK\ncontent-type: application/json\r\n{LIVE_PR}"),
        format!("HTTP/2.0 503 Unavailable\nHTTP/2.0 200 OK\r\n\r\n{LIVE_PR}"),
        "HTTP/2.0 503 Unavailable\ncontent-type: application/json\r\n\r".to_string(),
        "HTTP/2.0 503 Unavailable\n\r".to_string(),
    ] {
        terminal.push(serde_json::json!({"raw_stdout": raw, "exit": 1}));
    }
    for response in terminal {
        let prs = [response.clone(), read_response(LIVE_PR, 200, 0)];
        let (success, report) = with_read_responses(&source, "pull_request", &prs, &[], &[])?;
        assert!(
            !success,
            "terminal response {response} must refuse: {report}"
        );
        assert_read_counts(&report, 1, 0, 0);
    }
    // A valid-looking body from a failed call cannot supply the next read.
    let prs = [read_response(LIVE_PR, 503, 1), read_response("{}", 200, 0)];
    let (success, report) = with_read_responses(&source, "pull_request", &prs, &[], &[])?;
    assert!(!success, "failed data must be discarded: {report}");
    assert_read_counts(&report, 2, 0, 1);
    Ok(())
}

#[test]
fn transient_budget_exhaustion_and_non_pr_errors_remain_terminal() -> Result<(), String> {
    let source = workflow()?;
    let transient = read_response("unavailable", 503, 1);
    for second_read in [false, true] {
        let prs = if second_read {
            (0..3)
                .flat_map(|_| [read_response(LIVE_PR, 200, 0), transient.clone()])
                .collect::<Vec<_>>()
        } else {
            vec![transient.clone()]
        };
        let (success, report) = with_read_responses(&source, "pull_request", &prs, &[], &[])?;
        assert!(!success, "exhaustion must refuse: {report}");
        assert_read_counts(
            &report,
            if second_read { 6 } else { 3 },
            if second_read { 3 } else { 0 },
            2,
        );
        assert!(report.contains("collection 3/3"));
    }
    // A GraphQL error may have the same native exit as a retryable PR read.
    // Even after a previous PR retry, it must not enter the retry path.
    let prs = [transient.clone(), read_response(LIVE_PR, 200, 0)];
    for native in [1, 75] {
        let graphs = [
            read_response("unavailable", 503, native),
            read_response(LIVE_GRAPHQL, 200, 0),
        ];
        let (success, report) = with_read_responses(&source, "pull_request", &prs, &graphs, &[])?;
        assert!(!success, "non-PR failure must remain terminal: {report}");
        assert_read_counts(&report, 2, 1, 1);
        assert!(report.contains(&format!(
            "stage review_decision_and_threads (exit {native})"
        )));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn stalled_pr_transport_is_bounded_and_keeps_its_native_exit_cause() -> Result<(), String> {
    let source = workflow()?;
    let mut stalled = read_response(LIVE_PR, 200, 0);
    stalled["hang_seconds"] = 30.into();
    let started = std::time::Instant::now();
    let (success, report) = with_read_responses(&source, "pull_request", &[stalled], &[], &[])?;
    assert!(!success, "a stalled transport must refuse: {report}");
    assert_read_counts(&report, 1, 0, 0);
    assert!(report.contains("native exit 124"), "{report}");
    assert!(report.contains("stage pull_request_state (exit 124)"));
    assert!(started.elapsed() < std::time::Duration::from_secs(25));
    Ok(())
}

#[test]
fn removed_terminal_guard_exposes_the_same_closed_pr_false_green() -> Result<(), String> {
    let source = workflow()?;
    let guard = "            if current_eligibility; then break; else rc=$?; fi\n";
    assert_eq!(source.matches(guard).count(), 1);
    let removed = source.replace(guard, "            break\n");
    let closed = LIVE_PR.replace("\"open\"", "\"closed\"");
    assert!(
        run_result(
            &removed,
            "pull_request",
            "pr",
            "success",
            "admitted",
            &[("MOCK_PR", &closed)]
        )?
        .0,
        "removing the actual guard must expose the unchanged negative"
    );
    assert!(source.contains("ELIGIBILITY_RESULT: ${{ steps.eligibility.outcome }}"));
    for output in ["pr", "head", "queue_entry", "request"] {
        assert!(source.contains(&format!(
            "{output}: ${{{{ steps.entry.outputs.{output} }}}}"
        )));
    }
    Ok(())
}

/// Runs eligibility and the Result for `event` with a custom own-run read and
/// run-list pages, returning whether the whole Result passed.
fn with_runs(event: &str, own: &str, pages: &[String]) -> Result<bool, String> {
    let mut overrides = vec![("MOCK_RUN", own)];
    if let Some(page) = pages.first() {
        overrides.push(("MOCK_RUNS_1", page.as_str()));
    }
    if let Some(page) = pages.get(1) {
        overrides.push(("MOCK_RUNS_2", page.as_str()));
    }
    run_result(
        &workflow()?,
        event,
        "refs/pull/10/merge",
        "success",
        "admitted",
        &overrides,
    )
    .map(|(success, _)| success)
}

#[test]
fn current_invocation_is_accepted_and_older_or_unrelated_runs_do_not_revoke_it()
-> Result<(), String> {
    for event in ["pull_request", "merge_group"] {
        let own = run_entry(event, 100, 7, 1);
        let mut other_head = run_entry(event, 101, 9, 1);
        other_head["head_sha"] = "b".repeat(40).into();
        let mut other_event = run_entry(event, 102, 10, 1);
        other_event["event"] = if event == "merge_group" {
            "pull_request"
        } else {
            "merge_group"
        }
        .into();
        let mut other_workflow = run_entry(event, 103, 11, 1);
        other_workflow["workflow_id"] = 8.into();
        let mut other_repository = run_entry(event, 104, 12, 1);
        other_repository["repository"]["full_name"] = "someone/else".into();
        // An ordinary label event is a newer run on the same head, but it is a
        // different request kind (`Label metadata <id>`) and must revoke nothing.
        let mut label_metadata = run_entry(event, 105, 13, 1);
        label_metadata["display_title"] = "Label metadata 105".into();
        let older = run_entry(event, 90, 3, 5);
        let cases = [
            ("alone", vec![own.clone()]),
            ("older run on the same head", vec![older, own.clone()]),
            ("newer run on another head", vec![own.clone(), other_head]),
            ("newer run of another event", vec![own.clone(), other_event]),
            (
                "newer run of another workflow",
                vec![own.clone(), other_workflow],
            ),
            (
                "newer run of another repository",
                vec![own.clone(), other_repository],
            ),
            (
                "newer label-metadata run",
                vec![own.clone(), label_metadata],
            ),
        ];
        for (name, runs) in cases {
            let page = runs_page(runs.len() as u64, &runs);
            assert!(
                with_runs(event, &own.to_string(), &[page])?,
                "{event}: {name} must not revoke the current invocation"
            );
        }
    }
    Ok(())
}

#[test]
fn a_newer_run_or_attempt_on_the_same_head_revokes_the_superseded_invocation() -> Result<(), String>
{
    for event in ["pull_request", "merge_group"] {
        let own = run_entry(event, 100, 7, 1);
        // Newer runs revoke regardless of their own outcome or attempt count.
        for (name, newer) in [
            ("newer run", run_entry(event, 101, 8, 1)),
            ("newer run, later attempt", run_entry(event, 101, 8, 3)),
            ("much newer run", run_entry(event, 250, 99, 1)),
            (
                "same number, other id (ambiguous order)",
                run_entry(event, 101, 7, 1),
            ),
        ] {
            let mut failed = newer.clone();
            failed["conclusion"] = "failure".into();
            for candidate in [newer, failed] {
                let runs = [own.clone(), candidate];
                assert!(
                    !with_runs(event, &own.to_string(), &[runs_page(2, &runs)])?,
                    "{event}: {name} must revoke the superseded run"
                );
            }
        }
        // A newer attempt of this very run: GitHub reports only the latest
        // attempt, so both the run read and the listing show attempt 2 while
        // this invocation is attempt 1.
        let advanced = run_entry(event, 100, 7, 2);
        assert!(
            !with_runs(
                event,
                &advanced.to_string(),
                &[runs_page(1, std::slice::from_ref(&advanced))]
            )?,
            "{event}: a newer attempt must revoke the superseded attempt"
        );
        // Run read is current but the listing already shows the advanced attempt.
        assert!(
            !with_runs(event, &own.to_string(), &[runs_page(1, &[advanced])])?,
            "{event}: an attempt that advances between reads must refuse"
        );
    }
    Ok(())
}

#[test]
fn succession_reads_follow_every_page_and_fail_closed() -> Result<(), String> {
    for event in ["pull_request", "merge_group"] {
        let own = run_entry(event, 100, 7, 1);
        let own_text = own.to_string();
        let filler = |first: u64, count: u64| -> Vec<serde_json::Value> {
            (0..count)
                .map(|i| run_entry(event, first + i, 1, 1))
                .collect()
        };
        // A clean multi-page inventory is accepted.
        let mut page_one = filler(1000, 99);
        page_one.push(own.clone());
        let page_two = filler(2000, 5);
        assert!(
            with_runs(
                event,
                &own_text,
                &[runs_page(104, &page_one), runs_page(104, &page_two)]
            )?,
            "{event}: complete clean pagination"
        );
        // A newer request that is only on a later page still revokes.
        let mut late = page_two.clone();
        late.push(run_entry(event, 300, 50, 1));
        assert!(
            !with_runs(
                event,
                &own_text,
                &[runs_page(105, &page_one), runs_page(105, &late)]
            )?,
            "{event}: a newer run on page two revokes"
        );
        let single = runs_page(1, std::slice::from_ref(&own));
        let malformed_newer = {
            let mut bad = run_entry(event, 101, 8, 1);
            bad["display_title"] = serde_json::Value::Null;
            bad
        };
        let missing_number = {
            let mut bad = run_entry(event, 101, 8, 1);
            bad.as_object_mut().ok_or("object")?.remove("run_number");
            bad
        };
        let mut wrong_title = own.clone();
        wrong_title["display_title"] = "Label metadata 100".into();
        let mut wrong_head = own.clone();
        wrong_head["head_sha"] = "b".repeat(40).into();
        let mut wrong_event = own.clone();
        wrong_event["event"] = "workflow_dispatch".into();
        let mut no_attempt = own.clone();
        no_attempt
            .as_object_mut()
            .ok_or("object")?
            .remove("run_attempt");
        let mut lower_attempt = own.clone();
        lower_attempt["run_attempt"] = 0.into();
        let mut other_repository = own.clone();
        other_repository["repository"]["full_name"] = "someone/else".into();
        let cases: Vec<(&str, String, Vec<String>)> = vec![
            ("own run read fails", "fail".into(), vec![single.clone()]),
            ("own run read is not JSON", "{".into(), vec![single.clone()]),
            ("own run read is empty", "".into(), vec![single.clone()]),
            (
                "own run has a foreign title",
                wrong_title.to_string(),
                vec![single.clone()],
            ),
            (
                "own run has a foreign head",
                wrong_head.to_string(),
                vec![single.clone()],
            ),
            (
                "own run has a foreign event",
                wrong_event.to_string(),
                vec![single.clone()],
            ),
            (
                "own run lacks an attempt",
                no_attempt.to_string(),
                vec![single.clone()],
            ),
            (
                "own run attempt is lower than the invocation",
                lower_attempt.to_string(),
                vec![single.clone()],
            ),
            (
                "own run is another repository",
                other_repository.to_string(),
                vec![single.clone()],
            ),
            ("listing read fails", own_text.clone(), vec!["fail".into()]),
            ("listing is not JSON", own_text.clone(), vec!["{".into()]),
            (
                "listing has no total_count",
                own_text.clone(),
                vec![serde_json::json!({"workflow_runs": [own]}).to_string()],
            ),
            (
                "listing has no workflow_runs",
                own_text.clone(),
                vec![serde_json::json!({"total_count": 1}).to_string()],
            ),
            (
                "listing omits this run",
                own_text.clone(),
                vec![runs_page(0, &[])],
            ),
            (
                "listing is an inconsistent count",
                own_text.clone(),
                vec![runs_page(2, std::slice::from_ref(&own))],
            ),
            (
                "later page read fails",
                own_text.clone(),
                vec![runs_page(104, &page_one), "fail".into()],
            ),
            (
                "later page is empty before the total",
                own_text.clone(),
                vec![runs_page(104, &page_one), runs_page(104, &[])],
            ),
            (
                "duplicate run ids across pages",
                own_text.clone(),
                vec![
                    runs_page(101, &page_one),
                    runs_page(101, std::slice::from_ref(&own)),
                ],
            ),
            (
                "newer run lacks a title",
                own_text.clone(),
                vec![runs_page(2, &[own.clone(), malformed_newer])],
            ),
            (
                "newer run lacks a run number",
                own_text.clone(),
                vec![runs_page(2, &[own.clone(), missing_number])],
            ),
        ];
        for (name, own_read, pages) in cases {
            assert!(
                !with_runs(event, &own_read, &pages)?,
                "{event}: {name} must fail closed"
            );
        }
        // Truncation: the inventory claims more runs than the bounded read
        // will page through.
        let hundred = filler(5000, 100);
        let mut first = hundred.clone();
        first[0] = own.clone();
        assert!(
            !with_runs(
                event,
                &own_text,
                &[runs_page(5000, &first), runs_page(5000, &hundred)]
            )?,
            "{event}: a truncated inventory must refuse"
        );
    }
    Ok(())
}

#[test]
fn succession_reads_are_pinned_read_only_gets_of_the_same_workflow_head_and_event()
-> Result<(), String> {
    // The step must only GET its own run and the same-workflow listing for the
    // same head and event; a mutation or a broader listing would be a new
    // authority.
    let source = workflow()?;
    let (_, job) = source
        .split_once("      - name: Recheck initially admitted eligibility\n")
        .ok_or("missing eligibility step")?;
    let (step, _) = job
        .split_once("      - name: Require the extension e2e result for the admitted head\n")
        .ok_or("missing summary")?;
    for needle in [
        "gh api \"repos/$REPOSITORY/actions/runs/$GITHUB_RUN_ID\"",
        "gh api \"repos/$REPOSITORY/actions/workflows/$wf/runs?head_sha=$run_head&event=$EVENT_NAME&per_page=100&page=$spage\"",
    ] {
        assert!(step.contains(needle), "missing read-only call: {needle}");
    }
    for forbidden in [
        "-X ",
        "--method",
        "-f ",
        "-F ",
        "--input",
        "gh run ",
        "gh workflow",
    ] {
        let mutated = step
            .lines()
            .filter(|line| line.contains("actions/") && line.contains(forbidden))
            .count();
        assert_eq!(mutated, 0, "Actions reads must not use {forbidden}");
    }
    assert!(!step.contains("permissions:"));
    Ok(())
}

#[test]
fn removed_succession_guard_exposes_the_superseded_false_green() -> Result<(), String> {
    let source = workflow()?;
    let guard = "            read_succession\n          }\n";
    assert_eq!(source.matches(guard).count(), 1);
    let removed = source.replace(guard, "            true\n          }\n");
    for event in ["pull_request", "merge_group"] {
        let own = run_entry(event, 100, 7, 1);
        let newer = run_entry(event, 101, 8, 1);
        let page = runs_page(2, &[own.clone(), newer]);
        let overrides = [("MOCK_RUN", own.to_string()), ("MOCK_RUNS_1", page)];
        let overrides = overrides
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect::<Vec<_>>();
        let attempt = run_entry(event, 100, 7, 2);
        let advanced = [
            ("MOCK_RUN", attempt.to_string()),
            ("MOCK_RUNS_1", runs_page(1, &[attempt])),
        ];
        let advanced = advanced
            .iter()
            .map(|(k, v)| (*k, v.as_str()))
            .collect::<Vec<_>>();
        for (name, case) in [("newer run", overrides), ("newer attempt", advanced)] {
            let run = |wf: &str| {
                run_result(
                    wf,
                    event,
                    "refs/pull/10/merge",
                    "success",
                    "admitted",
                    &case,
                )
                .map(|(success, _)| success)
            };
            assert!(!run(&source)?, "{event}: {name} refuses with the guard");
            assert!(
                run(&removed)?,
                "{event}: {name} passes without the guard, so the control discriminates"
            );
        }
    }
    // The decision reaches the real consumer: the Result step reads the
    // eligibility outcome, and a failed outcome fails the Result.
    assert!(source.contains("ELIGIBILITY_RESULT: ${{ steps.eligibility.outcome }}"));
    assert!(source.contains("GROUP_HEAD_SHA: ${{ github.event.merge_group.head_sha }}"));
    Ok(())
}

/// #12437: the live PR as the eligibility recheck reads it for a history-sync
/// admission: both the request label and the route label are still present.
const SYNC_LIVE_PR: &str = r#"{"number":10,"state":"open","draft":false,"head":{"sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","repo":{"full_name":"EffortlessMetrics/ripr-swarm"}},"base":{"ref":"main","repo":{"full_name":"EffortlessMetrics/ripr-swarm"}},"labels":[{"name":"merge-ready"},{"name":"history-sync"}]}"#;

fn sync_record(head: &str) -> String {
    format!("not_applicable:history_sync:{head}")
}

/// A merge-ready pull_request on the hosted route: the gates and sharded tests
/// succeeded, and the gates job recorded `evidence` for its PR-evidence step.
fn sync_result(
    reason: &str,
    evidence: &str,
    extra: &[(&str, &str)],
) -> Result<(bool, String), String> {
    let admitted_sync = reason == "history_sync_admitted";
    let mut overrides = vec![
        ("ADMISSION_REASON", reason),
        (
            "ADMISSION_HISTORY_SYNC",
            if admitted_sync { "validated" } else { "" },
        ),
        (
            "HISTORY_SYNC_LIVE_RESULT",
            if admitted_sync { "success" } else { "skipped" },
        ),
        ("ADMISSION_HEAD", PR_HEAD),
        ("MOCK_PR", SYNC_LIVE_PR),
        ("GITHUB_PR_EVIDENCE", evidence),
    ];
    overrides.extend_from_slice(extra);
    run_result(
        &workflow()?,
        "pull_request",
        "refs/pull/10/merge",
        "success",
        "admitted",
        &overrides,
    )
}

#[test]
fn history_sync_skip_qualifies_only_for_a_history_sync_admission_of_the_same_head()
-> Result<(), String> {
    let record = sync_record(PR_HEAD);
    let (success, report) = sync_result("history_sync_admitted", &record, &[])?;
    assert!(
        success,
        "the typed skip for the admitted head qualifies: {report}"
    );
    assert!(
        report.contains(&format!("- github pr evidence: `{record}`")),
        "{report}"
    );
    // The positive needs the actual admission profile, protected live
    // authorization/composition outcome, and full non-docs qualification.
    // A successful job with a missing or downgraded authority cannot confer it.
    for (name, value, reason) in [
        (
            "ADMISSION_HISTORY_SYNC",
            "",
            "consistent exact-head admission",
        ),
        (
            "ADMISSION_HISTORY_SYNC",
            "rejected",
            "consistent exact-head admission",
        ),
        ("DOCS_ONLY", "true", "full product scope"),
        (
            "HISTORY_SYNC_LIVE_RESULT",
            "failure",
            "authorization or composition continuity",
        ),
    ] {
        let (success, report) = sync_result("history_sync_admitted", &record, &[(name, value)])?;
        assert!(!success, "{name}={value:?} was accepted: {report}");
        assert!(report.contains(reason), "{report}");
    }
    // The same typed skip under any other admission reason fails the Result.
    for reason in ["candidate_current_unique_bounded", "fixture", ""] {
        let (success, report) = sync_result(reason, &record, &[])?;
        assert!(
            !success,
            "{reason:?}: a skip without the history-sync admission must fail: {report}"
        );
        assert!(
            report.contains("without a history-sync admission"),
            "{report}"
        );
    }
    // A record bound to another head fails, as does a missing record or the
    // ordinary producer marker under a history-sync admission.
    for evidence in [
        sync_record(&"b".repeat(40)),
        String::new(),
        "produced".to_string(),
        "not_applicable:history_sync:".to_string(),
    ] {
        let (success, report) = sync_result("history_sync_admitted", &evidence, &[])?;
        assert!(
            !success,
            "{evidence:?}: must not qualify a history-sync admission: {report}"
        );
    }
    // A malformed admitted head can never match a record.
    let (success, report) = sync_result(
        "history_sync_admitted",
        &record,
        &[("ADMISSION_HEAD", "short")],
    )?;
    assert!(!success, "{report}");
    // A mandatory lane failure still fails a history-sync subject.
    for (lane, outcome) in [
        ("GITHUB_RESULT", "failure"),
        ("GITHUB_TESTS_RESULT", "failure"),
    ] {
        let (success, report) = sync_result("history_sync_admitted", &record, &[(lane, outcome)])?;
        assert!(!success, "{lane}={outcome} must fail: {report}");
    }
    // A history-sync admission needs its label at the late recheck too.
    let (success, report) = sync_result("history_sync_admitted", &record, &[("MOCK_PR", LIVE_PR)])?;
    assert!(
        !success,
        "a removed history-sync label must fail the recheck: {report}"
    );
    assert!(report.contains("stage pull_request_state"), "{report}");
    // An ordinary admission keeps today's behavior with the ordinary producer.
    let (success, report) = sync_result(
        "candidate_current_unique_bounded",
        "produced",
        &[("MOCK_PR", LIVE_PR)],
    )?;
    assert!(success, "{report}");
    Ok(())
}

#[test]
fn history_sync_skip_cannot_qualify_a_merge_group() -> Result<(), String> {
    let record = sync_record(PR_HEAD);
    let (success, report) = run_result(
        &workflow()?,
        "merge_group",
        "refs/heads/gh-readonly-queue/main/pr-10-aaaa",
        "success",
        "admitted",
        &[
            ("ADMISSION_REASON", "history_sync_admitted"),
            ("ADMISSION_HISTORY_SYNC", "validated"),
            ("HISTORY_SYNC_LIVE_RESULT", "success"),
            ("ADMISSION_HEAD", PR_HEAD),
            ("GITHUB_PR_EVIDENCE", record.as_str()),
        ],
    )?;
    assert!(
        !success,
        "a merge group never takes the history-sync skip: {report}"
    );
    Ok(())
}

/// The commit identities of a scratch sync history (#12437): B is the declared
/// destination base, S the declared source (unrelated history, as from the other
/// repository), M the sync merge, H a single-parent repair commit on top of M,
/// T the moved base tip, and G the tested commit `layout` builds from T and H.
struct SyncHistory {
    base: String,
    source: String,
    head: String,
    tested: String,
}

/// `layout`: `good` is G = (T, H); `swapped` reverses G's parents; `contains`
/// builds G on a base tip that already merged S; `single` makes G = H.
fn sync_history(dir: &std::path::Path, layout: &str) -> Result<SyncHistory, String> {
    let setup = r#"set -e
git init -q .
git config user.email ci@example.invalid
git config user.name ci
tree=$(git mktree </dev/null)
c() { git commit-tree "$tree" "$@"; }
b=$(c -m B)
s=$(c -m S)
m=$(c -p "$b" -p "$s" -m sync)
h=$(c -p "$m" -m repair)
t=$(c -p "$b" -m tip)
case "$LAYOUT" in
  good) g=$(c -p "$t" -p "$h" -m G) ;;
  swapped) g=$(c -p "$h" -p "$t" -m G) ;;
  contains) t2=$(c -p "$t" -p "$s" -m earlier-sync); g=$(c -p "$t2" -p "$h" -m G) ;;
  single) g=$h ;;
esac
git checkout -q --detach "$g"
printf '%s %s %s %s\n' "$b" "$s" "$h" "$g"
"#;
    // A file, not `-c <script>`: Windows argv quoting mangles multi-line scripts (#9272).
    let script = dir.join("setup.sh");
    fs::write(&script, setup).map_err(|e| e.to_string())?;
    // An explicit PATH makes Windows resolve Git's bash from PATH, not System32's.
    let output = Command::new("bash")
        .arg(&script)
        .current_dir(dir)
        .env("PATH", std::env::var_os("PATH").ok_or("PATH unavailable")?)
        .env("LAYOUT", layout)
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let ids = String::from_utf8_lossy(&output.stdout).into_owned();
    let mut ids = ids.split_whitespace().map(str::to_string);
    let mut next = || ids.next().ok_or("missing commit id".to_string());
    Ok(SyncHistory {
        base: next()?,
        source: next()?,
        head: next()?,
        tested: next()?,
    })
}

/// Runs the real rust-gates PR-evidence shell with a recording `cargo` stub in
/// a scratch repository checked out at G. `env` overrides the bound identities.
/// Returns (exit success, GITHUB_OUTPUT text, recorded cargo argv lines).
fn pr_evidence_step(
    layout: &str,
    env: &dyn Fn(&SyncHistory) -> Vec<(&'static str, String)>,
) -> Result<(bool, String, String, SyncHistory), String> {
    let source = fs::read_to_string(root().join(".github/workflows/rust-gates.yml"))
        .map_err(|e| e.to_string())?;
    let (_, step) = source
        .split_once("      - name: PR evidence\n")
        .ok_or("missing PR evidence step")?;
    let (_, body) = step
        .split_once("        run: |\n")
        .ok_or("missing PR evidence shell")?;
    let script = body
        .lines()
        .take_while(|line| line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(script.contains("cargo xtask ripr-annotations --check"));
    let scratch = Scratch::new()?;
    let history = sync_history(&scratch.0, layout)?;
    let output_file = scratch.0.join("output");
    let script_path = scratch.0.join("evidence.sh");
    fs::write(
        &script_path,
        format!("cargo() {{ printf '%s\\n' \"$*\" >> cargo-calls; }}\n{script}\n"),
    )
    .map_err(|e| e.to_string())?;
    let mut bindings = BTreeMap::from([
        ("EVENT_NAME", "pull_request".to_string()),
        ("ADMISSION_REASON", "history_sync_admitted".to_string()),
        ("ADMISSION_HEAD", history.head.clone()),
        ("HEAD_SHA", history.head.clone()),
        ("BASE_SHA", history.base.clone()),
        (
            "SYNC_SOURCE",
            format!("EffortlessMetrics/ripr@{}", history.source),
        ),
        ("SYNC_BASE", history.base.clone()),
    ]);
    bindings.extend(env(&history));
    let output = Command::new("bash")
        .arg("-e")
        .arg(&script_path)
        .current_dir(&scratch.0)
        .env("PATH", std::env::var_os("PATH").ok_or("PATH unavailable")?)
        .envs(&bindings)
        .env("GITHUB_OUTPUT", &output_file)
        .env("GITHUB_STEP_SUMMARY", scratch.0.join("summary"))
        .output()
        .map_err(|e| e.to_string())?;
    let outputs = fs::read_to_string(&output_file).unwrap_or_default();
    let cargo = fs::read_to_string(scratch.0.join("cargo-calls")).unwrap_or_default();
    Ok((output.status.success(), outputs, cargo, history))
}

#[test]
fn rust_gates_skips_pr_evidence_only_for_a_bound_history_sync_admission() -> Result<(), String> {
    // A single-parent repair commit H on top of the sync merge, tested as G.
    let (success, outputs, cargo, history) = pr_evidence_step("good", &|_| Vec::new())?;
    assert!(success, "{outputs}");
    assert_eq!(
        outputs.trim(),
        format!("evidence={}", sync_record(&history.head))
    );
    assert!(cargo.is_empty(), "no diff-scoped producer runs: {cargo}");
    // Every unbound identity fails the step before any record is written.
    type Override = fn(&SyncHistory) -> Vec<(&'static str, String)>;
    let unbound: [(&str, &str, Override); 9] = [
        ("merge group", "good", |_| {
            vec![("EVENT_NAME", "merge_group".to_string())]
        }),
        ("other admitted head", "good", |_| {
            vec![("ADMISSION_HEAD", "b".repeat(40))]
        }),
        ("no admitted head", "good", |_| {
            vec![("ADMISSION_HEAD", String::new())]
        }),
        ("abbreviated source", "good", |h| {
            vec![(
                "SYNC_SOURCE",
                format!(
                    "EffortlessMetrics/ripr@{}",
                    h.source.get(..12).unwrap_or_default()
                ),
            )]
        }),
        ("no destination base", "good", |_| {
            vec![("SYNC_BASE", String::new())]
        }),
        ("G parents reversed", "swapped", |_| Vec::new()),
        ("G is not a merge onto the base", "single", |_| Vec::new()),
        ("S already in the tested base tip", "contains", |_| {
            Vec::new()
        }),
        ("B not in the tested base tip", "good", |h| {
            vec![("SYNC_BASE", h.tested.clone())]
        }),
    ];
    for (name, layout, env) in unbound {
        let (success, outputs, cargo, _) = pr_evidence_step(layout, &env)?;
        assert!(
            !success,
            "{name}: an unbound history-sync admission must fail the step"
        );
        assert!(
            outputs.is_empty() && cargo.is_empty(),
            "{name}: {outputs}{cargo}"
        );
    }
    // Any other reason runs the ordinary producers, whatever the declared S/B.
    for reason in [
        "candidate_current_unique_bounded",
        "",
        "history_sync",
        "HISTORY_SYNC_ADMITTED",
    ] {
        let (success, outputs, cargo, _) =
            pr_evidence_step("good", &|_| vec![("ADMISSION_REASON", reason.to_string())])?;
        assert!(success, "{reason:?}");
        assert_eq!(outputs.trim(), "evidence=produced", "{reason:?}");
        assert!(
            cargo.starts_with("xtask ripr-pr --base"),
            "{reason:?}: the producers run: {cargo}"
        );
        assert!(cargo.contains("xtask ripr-annotations --check"), "{cargo}");
    }
    Ok(())
}
