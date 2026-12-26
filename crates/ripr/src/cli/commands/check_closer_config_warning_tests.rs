#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::super::tests::unique_command_test_dir;
use super::skipped_closer_config_warning;
use crate::output;
use std::path::PathBuf;

fn closer_config_fixture(label: &str) -> Result<(PathBuf, PathBuf), String> {
    let workspace = unique_command_test_dir(label);
    let member = workspace.join("crates/alpha");
    std::fs::create_dir_all(&member).map_err(|err| format!("mkdir member: {err}"))?;
    std::fs::write(
        workspace.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/alpha\"]\n",
    )
    .map_err(|err| format!("write workspace manifest: {err}"))?;
    std::fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"alpha\"\nversion = \"0.0.0\"\n",
    )
    .map_err(|err| format!("write member manifest: {err}"))?;
    Ok((workspace, member))
}

/// #7468: implicit check names the skipped member file, the file that
/// governed, and the `--root` recovery.
#[test]
fn skipped_closer_config_warning_names_both_files_and_the_recovery_root() -> Result<(), String> {
    let (workspace, member) = closer_config_fixture("check-closer-both")?;
    std::fs::write(
        workspace.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"deep\"\n",
    )
    .map_err(|err| format!("write workspace config: {err}"))?;
    std::fs::write(
        member.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"instant\"\n",
    )
    .map_err(|err| format!("write member config: {err}"))?;
    let warning = skipped_closer_config_warning(&member, &workspace)
        .ok_or_else(|| "implicit check must warn when it skips the member ripr.toml".to_string())?;
    let shown_workspace_config =
        output::path::human_path(&workspace.join(crate::config::CONFIG_FILE_NAME));
    let shown_member_config =
        output::path::human_path(&member.join(crate::config::CONFIG_FILE_NAME));
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert!(warning.contains("applied"), "{warning}");
    assert!(warning.contains(&shown_workspace_config), "{warning}");
    assert!(warning.contains("ignored closer"), "{warning}");
    assert!(warning.contains(&shown_member_config), "{warning}");
    assert!(
        warning.contains("Pass `--root .`"),
        "recovery must be shell-neutral `--root .`: {warning}"
    );
    assert!(
        !warning.contains("used built-in defaults"),
        "a loaded workspace file must be named: {warning}"
    );
    Ok(())
}

#[test]
fn skipped_closer_config_warning_names_built_in_defaults_when_the_workspace_has_no_file()
-> Result<(), String> {
    let (workspace, member) = closer_config_fixture("check-closer-defaults")?;
    std::fs::write(
        member.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"instant\"\n",
    )
    .map_err(|err| format!("write member config: {err}"))?;
    let warning = skipped_closer_config_warning(&member, &workspace).ok_or_else(|| {
        "implicit check must still warn when the skipped file is the only ripr.toml".to_string()
    })?;
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert!(warning.contains("used built-in defaults"), "{warning}");
    assert!(warning.contains("ignored closer"), "{warning}");
    Ok(())
}

#[test]
fn skipped_closer_config_warning_keeps_root_dot_when_the_invocation_path_has_an_apostrophe()
-> Result<(), String> {
    let (workspace, member) = closer_config_fixture("alice's closer ws")?;
    assert!(
        workspace
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.contains('\'')),
        "fixture name must contain an apostrophe: {}",
        workspace.display()
    );
    std::fs::write(
        member.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"instant\"\n",
    )
    .map_err(|err| format!("write member config: {err}"))?;
    let warning = skipped_closer_config_warning(&member, &workspace)
        .ok_or_else(|| "an apostrophe in the member path must still warn".to_string())?;
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert!(
        warning.contains("Pass `--root .`"),
        "recovery must not Bash-quote the invocation path: {warning}"
    );
    assert!(
        !warning.contains(r"'\''"),
        "PowerShell cannot parse Bash apostrophe quoting: {warning}"
    );
    Ok(())
}

#[test]
fn skipped_closer_config_warning_stays_quiet_at_the_analysis_root() -> Result<(), String> {
    let (workspace, _member) = closer_config_fixture("check-closer-quiet")?;
    std::fs::write(
        workspace.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"deep\"\n",
    )
    .map_err(|err| format!("write workspace config: {err}"))?;
    let warning = skipped_closer_config_warning(&workspace, &workspace);
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert_eq!(warning, None);
    Ok(())
}

/// A member symlink to a different file must name the member entry, not
/// the canonical target `discover_config_path` would load.
#[cfg(unix)]
#[test]
fn skipped_closer_config_warning_names_the_member_entry_when_it_is_a_symlink_to_a_different_file()
-> Result<(), String> {
    let (workspace, member) = closer_config_fixture("check-closer-symlink-elsewhere")?;
    let elsewhere = workspace.join("elsewhere.toml");
    std::fs::write(
        workspace.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"deep\"\n",
    )
    .map_err(|err| format!("write workspace config: {err}"))?;
    std::fs::write(&elsewhere, "[analysis]\nmode = \"instant\"\n")
        .map_err(|err| format!("write elsewhere config: {err}"))?;
    let member_entry = member.join(crate::config::CONFIG_FILE_NAME);
    std::os::unix::fs::symlink(&elsewhere, &member_entry)
        .map_err(|err| format!("symlink member config: {err}"))?;
    let warning = skipped_closer_config_warning(&member, &workspace)
        .ok_or_else(|| "a member symlink to a different file must still warn".to_string())?;
    let shown_member = output::path::human_path(&member_entry);
    let shown_elsewhere = output::path::human_path(&elsewhere);
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert!(
        warning.contains(&shown_member),
        "warning must name the skipped member entry: {warning}"
    );
    assert!(
        !warning.contains(&shown_elsewhere),
        "warning must not substitute the symlink target: {warning}"
    );
    Ok(())
}

/// #17530: from below the directory that holds the closer file, the recovery
/// names that directory (`--root ..`), not the invocation directory, and says
/// that tests outside it are then not read.
#[test]
fn skipped_closer_config_warning_names_the_config_directory_from_below_it() -> Result<(), String> {
    let (workspace, member) = closer_config_fixture("check-closer-deeper")?;
    let source = member.join("src");
    std::fs::create_dir_all(&source).map_err(|err| format!("mkdir src: {err}"))?;
    std::fs::write(
        member.join(crate::config::CONFIG_FILE_NAME),
        "[analysis]\nmode = \"instant\"\n",
    )
    .map_err(|err| format!("write member config: {err}"))?;
    let warning = skipped_closer_config_warning(&source, &workspace)
        .ok_or_else(|| "a member file found from below the member must warn".to_string())?;
    std::fs::remove_dir_all(&workspace).map_err(|err| format!("cleanup: {err}"))?;
    assert!(warning.contains("Pass `--root ..`"), "{warning}");
    assert!(!warning.contains("Pass `--root .`"), "{warning}");
    assert!(
        warning.contains("tests outside it are then not read"),
        "{warning}"
    );
    Ok(())
}
