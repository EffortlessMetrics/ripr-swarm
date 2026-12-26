use super::{git_init_root, run_command, unique_temp_workspace};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn init_ci_followup_explains_adoption_for_created_and_refreshed_workflows() -> TestResult {
    let scratch = unique_temp_workspace("init-ci-guidance");
    let result: TestResult = (|| {
        for refresh in [false, true] {
            let root = scratch.join(if refresh {
                "refresh répo it's"
            } else {
                "new répo it's"
            });
            std::fs::create_dir_all(&root)?;
            let config = "[analysis]\nmode = \"instant\"\n";
            std::fs::write(root.join("ripr.toml"), config)?;
            git_init_root(&root)?;
            let workflow = root.join(".github/workflows/ripr.yml");
            if refresh {
                std::fs::create_dir_all(workflow.parent().ok_or("workflow parent")?)?;
                std::fs::write(&workflow, "name: old workflow\n")?;
            }
            let root_arg = root.to_str().ok_or("fixture root must be UTF-8")?;
            let mut args = vec!["init", "--root", root_arg, "--ci", "github"];
            if refresh {
                args.push("--force");
            }
            let output = run_command(env!("CARGO_BIN_EXE_ripr"), None, &args)?;
            assert!(output.status.success(), "{output:?}");
            assert!(workflow.is_file());
            assert_eq!(std::fs::read_to_string(root.join("ripr.toml"))?, config);
            let stdout = String::from_utf8(output.stdout)?;
            let stderr = String::from_utf8(output.stderr)?;
            let guidance = stdout.lines().find(|line| line.starts_with("CI next:"));
            let guidance =
                guidance.ok_or_else(|| format!("missing workflow adoption guidance: {stdout}"))?;
            let shown = workflow
                .to_str()
                .ok_or("workflow must be UTF-8")?
                .replace('\\', "/");
            assert!(guidance.contains(&format!("review `{shown}`")), "{stdout}");
            for expected in [
                "advisory by default",
                "RIPR_GATE_MODE",
                "opt-in",
                "pull request",
                "job summary",
            ] {
                assert!(guidance.contains(expected), "missing {expected}: {stdout}");
            }
            if stderr.contains("is a development version") {
                assert!(
                    stderr.contains("hold off committing the workflow"),
                    "development warning must keep its hold-off guidance: {stderr}"
                );
                assert!(
                    guidance.contains("hold off committing the generated files"),
                    "stdout must not contradict the warning: {stdout}"
                );
                assert!(
                    guidance.contains(&format!(
                        "until ripr {} is published and the workflow is refreshed",
                        env!("CARGO_PKG_VERSION")
                    )),
                    "stdout must name the same repair as the warning: {stdout}"
                );
                assert!(
                    !guidance.contains("commit the generated files, then"),
                    "stdout must not give the released-build adoption instruction: {stdout}"
                );
            } else {
                assert!(
                    guidance
                        .contains("commit the generated files, then open or update a pull request"),
                    "released-build guidance must retain the adoption instruction: {stdout}"
                );
            }
            assert!(stdout.contains("ripr doctor --root"), "{stdout}");
            assert!(stdout.contains("ripr check --root"), "{stdout}");
            // The POSIX form quotes the apostrophe as `'\''`, which PowerShell
            // needs translated; the Windows console form (#7729) already
            // pastes unchanged, so no PowerShell line follows it.
            for command in ["ripr doctor --root", "ripr check --root"] {
                assert_eq!(
                    stdout.contains(&format!("(PowerShell) {command}")),
                    !cfg!(windows),
                    "{stdout}"
                );
            }
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&scratch)?;
    result
}

#[test]
fn init_ci_followup_does_not_claim_adoption_for_config_only_or_preview() -> TestResult {
    let root = unique_temp_workspace("init-ci-guidance-controls");
    std::fs::create_dir_all(&root)?;
    let result: TestResult = (|| {
        git_init_root(&root)?;
        let root_arg = root.to_str().ok_or("fixture root must be UTF-8")?;
        for args in [
            vec!["init", "--root", root_arg],
            vec!["init", "--root", root_arg, "--ci", "github", "--dry-run"],
        ] {
            let output = run_command(env!("CARGO_BIN_EXE_ripr"), None, &args)?;
            assert!(output.status.success(), "{output:?}");
            let stdout = String::from_utf8(output.stdout)?;
            assert!(!stdout.contains("CI next:"), "{stdout}");
            assert!(!root.join(".github/workflows/ripr.yml").exists());
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)?;
    result
}

/// #20374: a development build pins an older release, so the GitLab job must
/// not pass it a flag it rejects, and the preview must say what was left out.
#[test]
fn init_ci_gitlab_preview_matches_the_flags_of_its_pinned_release() -> TestResult {
    let root = unique_temp_workspace("init-ci-gitlab-pin-flags");
    std::fs::create_dir_all(&root)?;
    let result: TestResult = (|| {
        git_init_root(&root)?;
        let root_arg = root.to_str().ok_or("fixture root must be UTF-8")?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            None,
            &["init", "--root", root_arg, "--ci", "gitlab", "--dry-run"],
        )?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout)?;
        let stderr = String::from_utf8(output.stderr)?;
        let review = stdout
            .lines()
            .find(|line| line.trim_start().starts_with("ripr review-comments "))
            .ok_or_else(|| format!("missing review-comments line: {stdout}"))?;
        let own_pin = format!("version=\"{}\"", env!("CARGO_PKG_VERSION"));
        if stdout.contains(&own_pin) {
            assert!(review.contains("--check-output "), "{review}");
            assert!(!stderr.contains("without `--check-output`"), "{stderr}");
        } else {
            assert!(!review.contains("--check-output"), "{review}");
            assert!(stderr.contains("without `--check-output`"), "{stderr}");
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)?;
    result
}

/// A fixture Git repository with a nested crate, for the #15389 refusal.
fn init_ci_subdir_repo(label: &str) -> Result<std::path::PathBuf, Box<dyn std::error::Error>> {
    let repo = unique_temp_workspace(label);
    std::fs::create_dir_all(repo.join("crates/core"))?;
    std::fs::write(
        repo.join("crates/core/Cargo.toml"),
        "[package]\nname = \"core\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    git_init_root(&repo)?;
    Ok(repo)
}

#[test]
fn init_ci_refuses_a_root_below_the_git_toplevel_and_writes_nothing() -> TestResult {
    let repo = init_ci_subdir_repo("init-ci-subdir-refuse")?;
    let result: TestResult = (|| {
        let sub = repo.join("crates/core");
        let sub_arg = sub.to_str().ok_or("fixture root must be UTF-8")?;
        let repo_name = repo
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("fixture name must be UTF-8")?;
        for provider in ["github", "gitlab"] {
            for dry in [true, false] {
                let mut args = vec!["init", "--ci", provider, "--root", sub_arg];
                if dry {
                    args.push("--dry-run");
                }
                let output = run_command(env!("CARGO_BIN_EXE_ripr"), None, &args)?;
                assert_eq!(
                    output.status.code(),
                    Some(2),
                    "{provider} dry={dry} {output:?}"
                );
                assert!(output.stdout.is_empty(), "{output:?}");
                let stderr = String::from_utf8(output.stderr)?;
                let step = format!("Run `ripr init --ci {provider} --root ");
                let tail = stderr
                    .split_once(&step)
                    .map(|(_, tail)| tail)
                    .ok_or_else(|| format!("next step missing: {stderr}"))?;
                let named_root = tail
                    .split('`')
                    .next()
                    .unwrap_or_default()
                    .trim_matches(['\'', '"']);
                assert!(
                    named_root.ends_with(repo_name),
                    "next step must name the repository root: {stderr}"
                );
                #[cfg(unix)]
                assert_eq!(
                    std::path::Path::new(named_root),
                    std::fs::canonicalize(&repo)?,
                    "next step must name the canonical repository root: {stderr}"
                );
                assert!(stderr.contains("at the repository root"), "{stderr}");
            }
        }
        assert!(!sub.join(".github").exists());
        assert!(!sub.join(".gitlab-ci.yml").exists());
        assert!(
            !sub.join("ripr.toml").exists(),
            "refusal must write nothing"
        );
        for top_level_file in [".github", ".gitlab-ci.yml", "ripr.toml"] {
            assert!(
                !repo.join(top_level_file).exists(),
                "refusal must not redirect the write to the top level: {top_level_file}"
            );
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&repo)?;
    result
}

#[test]
fn init_ci_keeps_the_toplevel_root_and_subdir_without_ci() -> TestResult {
    let repo = init_ci_subdir_repo("init-ci-subdir-controls")?;
    let result: TestResult = (|| {
        let root_arg = repo.to_str().ok_or("fixture root must be UTF-8")?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            None,
            &["init", "--ci", "github", "--root", root_arg, "--dry-run"],
        )?;
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8(output.stdout)?.contains(".github/workflows/ripr.yml"));
        let sub = repo.join("crates/core");
        let sub_arg = sub.to_str().ok_or("fixture root must be UTF-8")?;
        let output = run_command(
            env!("CARGO_BIN_EXE_ripr"),
            None,
            &["init", "--root", sub_arg, "--dry-run"],
        )?;
        assert!(output.status.success(), "{output:?}");
        Ok(())
    })();
    std::fs::remove_dir_all(&repo)?;
    result
}
