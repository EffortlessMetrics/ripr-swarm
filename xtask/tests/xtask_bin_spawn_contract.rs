//! Contract tests for the shared `CARGO_BIN_EXE_xtask` spawn helper (#4293).

#[path = "common/xtask_bin.rs"]
mod xtask_bin;

#[test]
fn publish_no_arg_help_and_unknown_args_do_not_touch_receipt() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("xtask-publish-help-guard-{}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    let package_dir = root.join("target/package");
    std::fs::create_dir_all(&package_dir).map_err(|error| error.to_string())?;
    let receipt = package_dir.join("publish-receipt.json");
    std::fs::write(&receipt, "sentinel\n").map_err(|error| error.to_string())?;

    for command_name in ["publish-dry-run", "publish-precheck"] {
        let help = xtask_bin::output(|command| {
            command.args([command_name, "--help"]).current_dir(&root);
        })?;
        if !help.status.success()
            || !String::from_utf8_lossy(&help.stdout)
                .contains(&format!("Usage: cargo xtask {command_name}"))
        {
            return Err(format!(
                "{command_name} --help did not print help\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&help.stdout),
                String::from_utf8_lossy(&help.stderr)
            ));
        }
        let invalid = xtask_bin::output(|command| {
            command
                .args([command_name, "--definitely-invalid"])
                .current_dir(&root);
        })?;
        if invalid.status.success()
            || !String::from_utf8_lossy(&invalid.stderr)
                .contains(&format!("usage: cargo xtask {command_name}"))
        {
            return Err(format!(
                "{command_name} invalid trailing argument was not refused\nstdout:\n{}\nstderr:\n{}",
                String::from_utf8_lossy(&invalid.stdout),
                String::from_utf8_lossy(&invalid.stderr)
            ));
        }
    }

    let retained = std::fs::read_to_string(&receipt).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    if retained == "sentinel\n" {
        Ok(())
    } else {
        Err("publish command argument handling replaced the receipt sentinel".to_string())
    }
}

#[test]
fn help_hierarchy_spawn_sites_use_the_shared_resilience_contract() -> Result<(), String> {
    let output = xtask_bin::output(|command| {
        command.args(["help", "--all"]);
    })?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "xtask help --all failed\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}
