//! #17925: the generated workflow's `Fetch the base branch` step, run on a
//! one-commit checkout of a pull request head the way `actions/checkout`
//! leaves it.
use super::fixture_git_output;
use super::replay::{
    bash, git, parse_steps, ripr, tool_available, unique_temp_dir, write_pr_fixture,
};
use std::{error::Error, fs, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const TOKEN: &str = "replay-secret-token";

/// A remote whose `trunk` has 400 commits. `feature` leaves it at commit 300
/// and adds two commits to `feature.txt`; `other` is a branch the run never
/// names. Fetching a commit by id is allowed, as it is on GitHub.
const REMOTE: &str = r#"
git init -q -b trunk .
git config uploadpack.allowAnySHA1InWant true
{
  n=0
  commit() {
    n=$((n + 1))
    printf 'commit %s\nmark :%s\ncommitter t <t@example.invalid> %s +0000\ndata 2\nc\n' "$1" "$n" "$((1700000000 + n))"
    [ -z "$2" ] || printf 'from :%s\n' "$2"
    printf 'M 100644 inline %s\ndata %s\n%s\n' "$3" "${#n}" "$n"
  }
  for _ in $(seq 300); do commit refs/heads/trunk "" trunk.txt; done
  fork=$n
  for _ in $(seq 100); do commit refs/heads/trunk "" trunk.txt; done
  commit refs/heads/feature "$fork" feature.txt
  commit refs/heads/feature "$n" feature.txt
  commit refs/heads/other "$fork" other.txt
} | git fast-import --quiet
git update-ref refs/fork "$(git merge-base trunk feature)"
"#;

/// The step's script, from the workflow `ripr init --ci github` writes.
fn fetch_step(base: &Path) -> Result<String> {
    let root = base.join("init");
    write_pr_fixture(&root)?;
    let init = ripr(&root, &["init", "--root", ".", "--ci", "github"])?;
    assert!(
        init.status.success(),
        "ripr init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    let workflow = fs::read_to_string(root.join(".github/workflows/ripr.yml"))?;
    // The checkout no longer asks for every branch's full history.
    assert!(!workflow.contains("fetch-depth"), "{workflow}");
    let steps = parse_steps(&workflow);
    let names: Vec<&str> = steps.iter().map(|step| step.name.as_str()).collect();
    let fetch = names
        .iter()
        .position(|name| *name == "Fetch the base branch");
    let run = names.iter().position(|name| *name == "Run RIPR");
    assert!(
        fetch.is_some() && fetch < run,
        "the base is fetched before the analysis: {names:?}"
    );
    let step = steps
        .into_iter()
        .find(|step| step.name == "Fetch the base branch")
        .ok_or("missing fetch step")?;
    assert!(step.condition.is_none(), "runs on every event");
    Ok(step.run.ok_or("fetch step has no script")?)
}

/// A checkout of `feature` holding one commit, with `origin` at the remote.
fn shallow_head_checkout(base: &Path, name: &str, remote: &Path) -> Result<std::path::PathBuf> {
    let work = base.join(name);
    fs::create_dir_all(&work)?;
    let head = fixture_git_output(remote, &["rev-parse", "feature"])?;
    git(&work, &["init", "-q"])?;
    let url = format!("file://{}", remote.display());
    git(&work, &["remote", "add", "origin", &url])?;
    git(
        &work,
        &[
            "fetch",
            "-q",
            "--no-tags",
            "--depth=1",
            "origin",
            head.trim(),
        ],
    )?;
    git(&work, &["checkout", "-q", "--detach", "FETCH_HEAD"])?;
    Ok(work)
}

fn step_env(branch: &str) -> Vec<(String, String)> {
    [
        ("GH_TOKEN", TOKEN),
        ("GITHUB_SERVER_URL", "https://github.com"),
        ("RIPR_BASE_BRANCH", branch),
    ]
    .iter()
    .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
    .collect()
}

#[test]
fn fetch_step_meets_the_base_from_a_one_commit_checkout() -> Result<()> {
    for tool in ["bash", "git"] {
        if !tool_available(tool) {
            if std::env::var_os("GITHUB_ACTIONS").is_some() {
                return Err(format!("`{tool}` is not on PATH under GitHub Actions").into());
            }
            eprintln!(
                "SKIPPED fetch_step_meets_the_base_from_a_one_commit_checkout: `{tool}` is not on PATH"
            );
            return Ok(());
        }
    }
    let base = unique_temp_dir("base-fetch")?;
    let script = fetch_step(&base)?;
    let remote = base.join("remote");
    fs::create_dir_all(&remote)?;
    let built = bash(&remote, REMOTE, &[])?;
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let fork = fixture_git_output(&remote, &["rev-parse", "refs/fork"])?;
    let all = fixture_git_output(&remote, &["rev-list", "--count", "--all"])?;
    assert_eq!(all.trim(), "403", "the remote fixture has its commits");

    // The checkout alone cannot be compared with the base branch.
    let work = shallow_head_checkout(&base, "work", &remote)?;
    if fixture_git_output(&work, &["merge-base", "HEAD", "origin/trunk"]).is_ok() {
        return Err("a one-commit checkout already reaches the base".into());
    }

    let run = bash(&work, &script, &step_env("trunk"))?;
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run.status.success(), "{output}");
    assert!(!output.contains("::warning"), "{output}");
    assert!(
        !output.contains(TOKEN),
        "the token is not printed: {output}"
    );
    // The range the analysis reads resolves to the real fork point and
    // holds the pull request's change only.
    assert_eq!(
        fixture_git_output(&work, &["merge-base", "HEAD", "origin/trunk"])?,
        fork
    );
    assert_eq!(
        fixture_git_output(&work, &["diff", "--name-only", "origin/trunk...HEAD"])?.trim(),
        "feature.txt"
    );
    // It stopped there: the history below the fork point and the branch the
    // run never names were not fetched.
    assert_eq!(
        fixture_git_output(&work, &["rev-parse", "--is-shallow-repository"])?.trim(),
        "true"
    );
    let fetched = fixture_git_output(&work, &["rev-list", "--count", "--all"])?;
    assert!(
        fetched.trim().parse::<u32>()? < all.trim().parse::<u32>()?,
        "fetched {fetched} of {all}"
    );
    assert_eq!(
        fixture_git_output(&work, &["for-each-ref", "--format=%(refname)"])?.trim(),
        "refs/remotes/origin/trunk"
    );
    // The token was passed to Git for the step only.
    let config = fs::read_to_string(work.join(".git/config"))?;
    assert!(!config.contains("extraheader"), "{config}");

    // A base branch the remote does not have: the step warns and leaves the
    // refusal to the analysis step instead of failing first.
    let other = shallow_head_checkout(&base, "missing", &remote)?;
    let run = bash(&other, &script, &step_env("no-such-branch"))?;
    let output = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run.status.success(), "{output}");
    assert!(
        output.contains(
            "::warning title=RIPR base branch::could not fetch the tip of 'no-such-branch'"
        ),
        "{output}"
    );
    assert!(!output.contains(TOKEN), "{output}");
    Ok(())
}
