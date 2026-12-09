//! #17756: in a GitHub Actions pull-request job, a bare `ripr check` keeps
//! its default base but names the branch the pull request merges into when
//! the default is a different branch, and an unresolved default base names
//! the fetch for that branch.
use super::{DeclaredHunkScratch, run_command_with_env, run_git, unique_temp_workspace};
use std::fs;
use std::path::Path;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const NOTE: &str = "this pull request merges into `develop` (GITHUB_BASE_REF)";

fn commit(root: &Path, message: &str) -> Result<(), String> {
    run_git(root, &["add", "-A"])?;
    run_git(
        root,
        &[
            "-c",
            "user.name=RIPR test",
            "-c",
            "user.email=ripr@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            message,
        ],
    )
}

/// An `upstream` repository with `main` and a `develop` branch that has one
/// commit of its own, cloned to `work`, where `feature` branches from
/// `origin/develop` and changes `src/lib.rs`.
fn pull_request_into_develop(root: &Path) -> TestResult<std::path::PathBuf> {
    let upstream = root.join("upstream");
    fs::create_dir_all(upstream.join("src"))?;
    fs::write(
        upstream.join("Cargo.toml"),
        "[package]\nname = \"pricing\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )?;
    fs::write(
        upstream.join("src/lib.rs"),
        "pub fn price(n: u32) -> u32 {\n    n + 1\n}\n\n#[test]\nfn price_adds_one() {\n    assert_eq!(price(1), 2);\n}\n",
    )?;
    run_git(&upstream, &["init", "-q", "-b", "main"])?;
    commit(&upstream, "init")?;
    run_git(&upstream, &["checkout", "-q", "-b", "develop"])?;
    fs::write(
        upstream.join("src/develop_only.rs"),
        "pub fn d() -> u8 { 1 }\n",
    )?;
    commit(&upstream, "develop only")?;
    run_git(&upstream, &["checkout", "-q", "main"])?;

    let upstream_text = upstream.to_str().ok_or("upstream path must be UTF-8")?;
    run_git(root, &["clone", "-q", upstream_text, "work"])?;
    let work = root.join("work");
    run_git(
        &work,
        &["checkout", "-q", "-b", "feature", "origin/develop"],
    )?;
    fs::write(
        work.join("src/lib.rs"),
        "pub fn price(n: u32) -> u32 {\n    n + 2\n}\n\n#[test]\nfn price_adds_one() {\n    assert_eq!(price(1), 2);\n}\n",
    )?;
    commit(&work, "change price")?;
    Ok(work)
}

fn check(work: &Path, args: &[&str], env: &[(&str, &str)]) -> TestResult<std::process::Output> {
    let mut all = vec!["check", "--root", ".", "--format", "github"];
    all.extend_from_slice(args);
    let mut env_all = vec![
        ("RIPR_CACHE_DIR", ""),
        ("GITHUB_ACTIONS", ""),
        ("GITHUB_BASE_REF", ""),
    ];
    env_all.extend_from_slice(env);
    Ok(run_command_with_env(
        env!("CARGO_BIN_EXE_ripr"),
        work,
        &all,
        &env_all,
    )?)
}

#[test]
fn pull_request_job_names_its_target_when_the_default_base_differs() -> TestResult {
    let root = unique_temp_workspace("pr-target-base");
    fs::create_dir_all(&root)?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let work = pull_request_into_develop(&root)?;

    let in_job = check(
        &work,
        &[],
        &[("GITHUB_ACTIONS", "true"), ("GITHUB_BASE_REF", "develop")],
    )?;
    let stderr = String::from_utf8_lossy(&in_job.stderr);
    let stdout = String::from_utf8_lossy(&in_job.stdout);
    assert_eq!(in_job.status.code(), Some(0), "{stderr}");
    assert!(stderr.contains(NOTE), "{stderr}");
    assert!(
        stderr.contains("the default base is `origin/main`"),
        "{stderr}"
    );
    assert!(
        stderr.contains("`ripr check --base origin/develop`"),
        "{stderr}"
    );
    assert!(!stderr.contains("git fetch origin develop"), "{stderr}");
    // The default base itself is unchanged: the run still compared against
    // `origin/main`, so develop's own commit is in the diff.
    assert!(stdout.contains("base origin/main"), "{stdout}");

    // Controls: the same clone outside Actions, a pull request into the
    // default branch, and an explicit `--base` print no note.
    for (args, env) in [
        (&[][..], &[("GITHUB_BASE_REF", "develop")][..]),
        (
            &[][..],
            &[("GITHUB_ACTIONS", "true"), ("GITHUB_BASE_REF", "main")][..],
        ),
        (
            &["--base", "origin/develop"][..],
            &[("GITHUB_ACTIONS", "true"), ("GITHUB_BASE_REF", "develop")][..],
        ),
    ] {
        let output = check(&work, args, env)?;
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{args:?} {env:?}: {stderr}");
        assert!(
            !stderr.contains("GITHUB_BASE_REF"),
            "{args:?} {env:?}: {stderr}"
        );
    }
    Ok(())
}

#[test]
fn pull_request_job_without_a_default_base_names_the_target_branch() -> TestResult {
    let root = unique_temp_workspace("pr-target-unresolved");
    fs::create_dir_all(&root)?;
    let _cleanup = DeclaredHunkScratch(root.clone());
    let work = pull_request_into_develop(&root)?;
    // A checkout that kept only its own branch: no origin refs, no main.
    run_git(&work, &["remote", "remove", "origin"])?;
    run_git(&work, &["branch", "-q", "-D", "main"])?;

    let in_job = check(
        &work,
        &[],
        &[("GITHUB_ACTIONS", "true"), ("GITHUB_BASE_REF", "develop")],
    )?;
    let stderr = String::from_utf8_lossy(&in_job.stderr);
    assert_eq!(in_job.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("could not resolve a default base"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "This pull request merges into `develop` (GITHUB_BASE_REF): fetch it with `git fetch origin develop` and pass `--base origin/develop`."
        ),
        "{stderr}"
    );

    // Control: outside a pull-request job the refusal is unchanged.
    let outside = check(&work, &[], &[])?;
    let stderr = String::from_utf8_lossy(&outside.stderr);
    assert_eq!(outside.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("could not resolve a default base"),
        "{stderr}"
    );
    assert!(!stderr.contains("GITHUB_BASE_REF"), "{stderr}");
    Ok(())
}
