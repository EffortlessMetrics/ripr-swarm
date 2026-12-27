//! #22084: doctor base-branch probing with many branches and no `main`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

fn unique_repo(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "ripr-doctor-base-branch-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ))
}

fn run_git(dir: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn init_trunk_repo(dir: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir.join("src")).map_err(|error| error.to_string())?;
    std::fs::write(
        dir.join("Cargo.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(dir.join("src/lib.rs"), "pub fn probe() -> u32 { 1 }\n")
        .map_err(|error| error.to_string())?;
    if run_git(dir, &["init", "--initial-branch", "trunk"]).is_err() {
        run_git(dir, &["init"])?;
        run_git(dir, &["symbolic-ref", "HEAD", "refs/heads/trunk"])?;
    }
    run_git(dir, &["add", "."])?;
    run_git(dir, &["commit", "-m", "init"])?;
    Ok(())
}

fn recommended_first_command(screen: &str) -> Option<&str> {
    screen.lines().find_map(|line| {
        line.strip_prefix("- Recommended first command: ")
            .map(str::trim)
    })
}

fn doctor_screen(root: &Path, env: &[(&str, &str)]) -> Result<String, String> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ripr"));
    command
        .args(["doctor", "--root"])
        .arg(root)
        .env_remove("GITHUB_ACTIONS");
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().map_err(|error| error.to_string())?;
    let screen = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if screen.trim().is_empty() {
        return Err(format!(
            "doctor produced no output (status {:?})",
            output.status.code()
        ));
    }
    Ok(screen)
}

#[test]
fn doctor_base_branch_probe_honors_ripr_git_timeout() -> Result<(), String> {
    let dir = unique_repo("timeout");
    init_trunk_repo(&dir)?;
    for index in 0..4 {
        run_git(&dir, &["branch", &format!("peer{index}")])?;
    }
    let start = std::time::Instant::now();
    let _screen = doctor_screen(&dir, &[("RIPR_GIT_TIMEOUT", "0")])?;
    let elapsed = start.elapsed();
    if elapsed > std::time::Duration::from_secs(3) {
        return Err(format!(
            "doctor took {elapsed:?} with RIPR_GIT_TIMEOUT=0; expected a prompt return"
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn doctor_recommends_nearest_branch_among_many_without_main() -> Result<(), String> {
    let dir = unique_repo("many");
    init_trunk_repo(&dir)?;
    for index in 0..50 {
        run_git(
            &dir,
            &["commit", "--allow-empty", "-m", &format!("layer-{index}")],
        )?;
        run_git(&dir, &["branch", &format!("decoy{index:02}")])?;
        run_git(&dir, &["checkout", "trunk"])?;
    }
    run_git(&dir, &["commit", "--allow-empty", "-m", "pre-tip"])?;
    run_git(&dir, &["branch", "anearest", "HEAD"])?;
    run_git(&dir, &["commit", "--allow-empty", "-m", "tip"])?;

    let screen = doctor_screen(&dir, &[])?;
    let command = recommended_first_command(&screen)
        .ok_or_else(|| format!("doctor screen missing a recommended first command:\n{screen}"))?;
    if !command.contains("--base anearest") {
        return Err(format!(
            "expected `--base anearest` in the recommended command, got: {command}\n{screen}"
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn doctor_skips_branch_whose_short_name_is_also_a_tag() -> Result<(), String> {
    let dir = unique_repo("tag");
    init_trunk_repo(&dir)?;
    run_git(&dir, &["commit", "--allow-empty", "-m", "second"])?;
    run_git(&dir, &["branch", "shadowed", "HEAD~1"])?;
    run_git(&dir, &["tag", "shadowed", "HEAD~1"])?;
    run_git(&dir, &["branch", "usable", "HEAD~1"])?;
    run_git(&dir, &["checkout", "trunk"])?;

    let screen = doctor_screen(&dir, &[])?;
    let command = recommended_first_command(&screen)
        .ok_or_else(|| format!("doctor screen missing a recommended first command:\n{screen}"))?;
    if !command.contains("--base usable") || command.contains("shadowed") {
        return Err(format!(
            "expected recommended `--base usable`, got: {command}\n{screen}"
        ));
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
