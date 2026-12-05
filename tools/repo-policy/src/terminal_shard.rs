//! Confirm an irreversible required-test failure at the hosted gate's checkpoint.
use serde::{Deserialize, de::DeserializeOwned};
use std::{collections::HashSet, env, fs};

const REPO: &str = "EffortlessMetrics/ripr-swarm";
const GATE: &str = "Ripr Rust Small on GitHub Hosted / Rust gates";
const CHECKPOINT: &str = "Check required shard outcome before verdict corpora";
const TESTS: &str = "Ripr Rust Small tests on GitHub Hosted / ";

#[derive(Deserialize)]
struct Repo {
    id: u64,
    full_name: String,
}

#[derive(Deserialize)]
struct Run {
    id: u64,
    run_attempt: u64,
    head_sha: String,
    head_branch: String,
    workflow_id: u64,
    path: String,
    event: String,
    status: String,
    conclusion: serde_json::Value,
    repository: Repo,
    head_repository: Repo,
    run_started_at: String,
    referenced_workflows: Vec<Workflow>,
}

#[derive(Deserialize)]
struct Workflow {
    path: String,
    sha: String,
    #[serde(rename = "ref")]
    git_ref: String,
}

#[derive(Deserialize)]
struct Page {
    total_count: usize,
    jobs: Vec<Job>,
}

#[derive(Deserialize)]
struct Job {
    id: u64,
    run_id: u64,
    run_attempt: u64,
    head_sha: String,
    head_branch: String,
    html_url: String,
    check_run_url: String,
    name: String,
    status: String,
    conclusion: serde_json::Value,
    completed_at: serde_json::Value,
    runner_name: Option<String>,
    #[serde(default)]
    steps: Vec<Step>,
}

#[derive(Deserialize)]
struct Step {
    number: u64,
    name: String,
    status: String,
    conclusion: serde_json::Value,
    completed_at: serde_json::Value,
}

fn frame<T: DeserializeOwned>(path: &str) -> Option<T> {
    let data = fs::read_to_string(path).ok()?.replace("\r\n", "\n");
    let (headers, body) = data.split_once("\n\n")?;
    let mut lines = headers.lines();
    let status_line = lines.next()?;
    if !status_line
        .bytes()
        .all(|c| c == b' ' || c.is_ascii_graphic())
    {
        return None;
    }
    let mut status = status_line.split(' ');
    if !matches!(status.next()?, "HTTP/1.1" | "HTTP/2" | "HTTP/2.0") || status.next()? != "200" {
        return None;
    }
    let mut json = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !value
                .bytes()
                .all(|b| b == b'\t' || b == b' ' || b.is_ascii_graphic())
            || name.eq_ignore_ascii_case("link")
        {
            return None;
        }
        if name.eq_ignore_ascii_case("content-type") {
            if json || value.trim().split(';').next()? != "application/json" {
                return None;
            }
            json = true;
        }
    }
    json.then(|| serde_json::from_str(body).ok()).flatten()
}

fn unique_step<'a>(job: &'a Job, name: &str) -> Option<&'a Step> {
    let mut items = job.steps.iter().filter(|s| s.name == name);
    let first = items.next()?;
    items.next().is_none().then_some(first)
}

// GitHub emits UTC seconds. Only compare lexical order for that exact format.
fn utc_second(value: &str) -> bool {
    value.len() == 20
        && value.ends_with('Z')
        && value
            .parse::<toml::value::Datetime>()
            .is_ok_and(|t| t.to_string() == value)
}

fn env_is(key: &str, value: &str) -> bool {
    env::var(key).is_ok_and(|s| s == value)
}

fn validate_run(run: &Run) -> Option<()> {
    if !env_is("GITHUB_RUN_ID", &run.id.to_string())
        || !env_is("GITHUB_RUN_ATTEMPT", &run.run_attempt.to_string())
        || !env_is("GROUP_SHA", &run.head_sha)
        || !env_is("GROUP_REF", &format!("refs/heads/{}", run.head_branch))
        || run.event != "merge_group"
        || run.status != "in_progress"
        || !run.conclusion.is_null()
        || run.path != ".github/workflows/routed-rust.yml"
        || run.workflow_id != 279777287
        || [&run.repository, &run.head_repository]
            .iter()
            .any(|r| r.id != 1243918801 || r.full_name != REPO)
    {
        return None;
    }
    for workflow in ["rust-gates", "rust-test-shards"] {
        let path = format!("{REPO}/.github/workflows/{workflow}.yml@{}", run.head_sha);
        let mut matches = run.referenced_workflows.iter().filter(|w| w.path == path);
        let owner = matches.next()?;
        if matches.next().is_some()
            || owner.sha != run.head_sha
            || !env_is("GROUP_REF", &owner.git_ref)
        {
            return None;
        }
    }
    Some(())
}

fn gate_boundary(gate: &Job) -> Option<&str> {
    if gate.status != "in_progress"
        || !gate.conclusion.is_null()
        || !gate.completed_at.is_null()
        || !env_is("RUNNER_NAME", gate.runner_name.as_deref()?)
    {
        return None;
    }
    // GitHub can publish the checkpoint late or omit pending steps. Its
    // immediate predecessor must already be green on this same gate runner.
    // A checkpoint reported as finished is evidence of a stale operation.
    let ready = unique_step(gate, "Capability registry docs block")?;
    let boundary = ready.completed_at.as_str()?;
    if ready.status != "completed"
        || ready.conclusion != "success"
        || !utc_second(boundary)
        || ready.number == 0
        || gate.steps.iter().any(|s| {
            if s.name == CHECKPOINT {
                return ready.number.checked_add(1) != Some(s.number)
                    || !matches!(s.status.as_str(), "queued" | "pending" | "in_progress")
                    || !s.conclusion.is_null()
                    || !s.completed_at.is_null();
            }
            s.number > ready.number
                && (!matches!(s.status.as_str(), "queued" | "pending")
                    || !s.conclusion.is_null()
                    || !s.completed_at.is_null())
        })
        || gate
            .steps
            .iter()
            .map(|s| s.number)
            .collect::<HashSet<_>>()
            .len()
            != gate.steps.len()
    {
        return None;
    }
    Some(boundary)
}

fn confirm(run: Run, page: Page) -> Option<u64> {
    validate_run(&run)?;
    if page.total_count != page.jobs.len() || !(3..=100).contains(&page.total_count) {
        return None;
    }
    let shard_name = |n| format!("{TESTS}Rust tests shard {n} of 2");
    let siblings = [
        shard_name(1),
        shard_name(2),
        format!("{TESTS}Rust test shards verify"),
    ];
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for j in &page.jobs {
        if (j.name.starts_with(TESTS) && !siblings.contains(&j.name))
            || j.id == 0
            || !ids.insert(j.id)
            || !names.insert(j.name.as_str())
            || j.run_id != run.id
            || j.run_attempt != run.run_attempt
            || j.head_sha != run.head_sha
            || j.head_branch != run.head_branch
            || j.html_url
                != format!(
                    "https://github.com/{REPO}/actions/runs/{}/job/{}",
                    run.id, j.id
                )
            || j.check_run_url != format!("https://api.github.com/repos/{REPO}/check-runs/{}", j.id)
        {
            return None;
        }
    }
    let job = |name: &str| page.jobs.iter().find(|j| j.name == name);
    let gate = job(GATE)?;
    let boundary = gate_boundary(gate)?;
    let mut failed = None;
    for index in 1..=2 {
        let shard = job(&shard_name(index))?;
        if shard.status == "completed" && shard.conclusion == "failure" {
            let step = unique_step(shard, &format!("Required Rust tests (shard {index} of 2)"))?;
            let finished = shard.completed_at.as_str()?;
            let tested = step.completed_at.as_str()?;
            if step.status == "completed"
                && step.conclusion == "failure"
                && utc_second(tested)
                && utc_second(finished)
                && utc_second(&run.run_started_at)
                && run.run_started_at.as_str() <= tested
                && tested <= finished
                && finished <= boundary
            {
                failed = Some(shard.id);
            }
        }
    }
    failed
}

pub fn command() -> Result<(), String> {
    let args: Vec<_> = env::args().skip(2).collect();
    let [run, jobs] = args.as_slice() else {
        return Err("expected run and attempt jobs frames".into());
    };
    if let Some(id) = frame(run).zip(frame(jobs)).and_then(|(r, j)| confirm(r, j)) {
        println!("confirmed-required-shard-failure={id}");
    }
    Ok(())
}
