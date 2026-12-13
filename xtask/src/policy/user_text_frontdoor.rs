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
            let error = super::check_user_text().expect_err("a group needs its frozen inventory");
            assert!(error.contains(EXPECTED), "{error}");
            println!("{EXPECTED}");
            return Ok(());
        }

        // Isolate the Actions event from every other test in this process.
        let output =
            std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
                .args([
                    "docs_group_without_a_frozen_inventory_refuses_before_live_check",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .env("GITHUB_EVENT_NAME", "merge_group")
                .env_remove(repo_policy::qualification_scope::FILE_ENV)
                .output()
                .map_err(|e| e.to_string())?;
        assert!(output.status.success(), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains(EXPECTED));
        Ok(())
    }
}
