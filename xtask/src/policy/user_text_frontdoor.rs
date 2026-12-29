//! Compatibility facade for the shared product-independent user-text matcher.

fn changed_paths() -> Result<Vec<String>, String> {
    let mut changed = crate::changed_files_vs_base(std::path::Path::new("."))?;
    changed.extend(crate::git_changed_files(std::path::Path::new("."), "HEAD")?);
    Ok(changed)
}

pub(crate) fn check_user_text_full() -> Result<(), String> {
    check_user_text_with_args(&["--full".to_string()])
}

pub(crate) fn check_user_text() -> Result<(), String> {
    // Docs qualification uses precommit, including on the bootstrap PR. Its
    // source-only H predecessor did not judge any live CLI output.
    let root = std::path::Path::new(".");
    if let Some(scope) = repo_policy::qualification_scope::load_from_env(root)? {
        repo_policy::user_text::check_user_text_with_args(
            &["--full".into()],
            || Ok(scope.paths()),
        )?;
        // A product build can change tracked inputs (for example Cargo.lock).
        if repo_policy::qualification_scope::load_from_env(root)?.as_ref() != Some(&scope) {
            return Err("docs inventory changed while checking live user-text".into());
        }
        return Ok(());
    }
    if std::env::var("GITHUB_EVENT_NAME").as_deref() == Ok("merge_group")
        || std::env::var("GITHUB_JOB").as_deref() == Ok("docs-gate")
    {
        return Err("docs precommit requires the frozen group inventory for live user-text".into());
    }
    check_user_text_with_args(&[])
}

pub(crate) fn check_user_text_with_args(args: &[String]) -> Result<(), String> {
    repo_policy::user_text::check_user_text_with_args(args, changed_paths)
}

#[cfg(test)]
mod group_tests {
    #[test]
    fn docs_group_without_a_frozen_inventory_refuses_before_live_check() -> Result<(), String> {
        const CHILD: &str = "RIPR_TEST_DOCS_USER_TEXT_MISSING_INVENTORY";
        const EXPECTED: &str = "docs precommit requires the frozen group inventory";
        if std::env::var_os(CHILD).is_some() {
            let error = super::check_user_text()
                .err()
                .ok_or("a group needs its frozen inventory")?;
            assert!(error.contains(EXPECTED), "{error}");
            println!("{EXPECTED}");
            return Ok(());
        }

        // Isolate the Actions event from every other test in this process.
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let output = crate::run::capture_bytes_in_dir_with_timeout(
            &executable,
            &[
                "docs_group_without_a_frozen_inventory_refuses_before_live_check",
                "--nocapture",
            ]
            .map(str::to_string),
            std::path::Path::new("."),
            &[(CHILD, "1"), ("GITHUB_EVENT_NAME", "merge_group")],
            &[repo_policy::qualification_scope::FILE_ENV],
            std::time::Duration::from_secs(30),
            "docs inventory refusal",
        )?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            !output.timed_out && output.status.is_some_and(|s| s.success()),
            "{}\n{}",
            stdout,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(stdout.contains(EXPECTED), "{stdout}");
        Ok(())
    }
}
