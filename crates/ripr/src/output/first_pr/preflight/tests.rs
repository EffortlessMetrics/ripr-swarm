use super::*;

/// A dangling `ripr.toml` is present but unreadable: first-pr preflight
/// must not claim built-in defaults, matching `load_for_root`.
#[cfg(unix)]
#[test]
fn dangling_ripr_toml_symlink_is_present_not_built_in_defaults() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-first-pr-preflight-dangling-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());

    let absent = preflight_config_check(&root, "first-pr");
    if absent.status != "defaulted" || !absent.message.contains("built-in advisory defaults") {
        return Err(format!(
            "an absent ripr.toml must stay defaulted built-in defaults: {} / {}; regenerate the input with the command that wrote it, then rerun",
            absent.status, absent.message
        ));
    }

    std::os::unix::fs::symlink("no-such-target.toml", root.join("ripr.toml"))
        .map_err(|error| error.to_string())?;
    let load_error = match crate::config::load_for_root(&root) {
        Ok(_) => {
            return Err("load_for_root must refuse a dangling ripr.toml; regenerate the input with the command that wrote it, then rerun".to_string());
        }
        Err(error) => error,
    };
    let check = preflight_config_check(&root, "first-pr");
    if !load_error.contains("ripr.toml") {
        return Err(format!(
            "load_for_root must name ripr.toml for a dangling link: {load_error}; regenerate the input with the command that wrote it, then rerun"
        ));
    }
    if check.status != "needs_attention" {
        return Err(format!(
            "a dangling ripr.toml must need attention, not {}: {}; regenerate the input with the command that wrote it, then rerun",
            check.status, check.message
        ));
    }
    if check.message.contains("built-in advisory defaults") {
        return Err(format!(
            "a dangling ripr.toml must not be described as built-in defaults: {}; regenerate the input with the command that wrote it, then rerun",
            check.message
        ));
    }
    if !check.message.contains("ripr.toml") || !check.message.contains("unreadable") {
        return Err(format!(
            "preflight must name ripr.toml as present but unreadable: {}; regenerate the input with the command that wrote it, then rerun",
            check.message
        ));
    }
    let path = check.path.as_deref().unwrap_or("");
    if !path.contains("ripr.toml") {
        return Err(format!(
            "preflight must attach the ripr.toml path, not {path:?}; regenerate the input with the command that wrote it, then rerun"
        ));
    }
    Ok(())
}

/// A chmod-000 regular `ripr.toml` is still a file, so `Path::is_file()`
/// is not a readability probe. Preflight must not mark it `ok` while
/// `load_for_root` cannot read it.
#[cfg(unix)]
#[test]
fn unreadable_regular_ripr_toml_is_present_not_ok() -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-first-pr-preflight-unreadable-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    struct Cleanup {
        root: std::path::PathBuf,
        file: std::path::PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o644));
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    let config = root.join("ripr.toml");
    std::fs::write(&config, "mode = \"advisory\"\n").map_err(|error| error.to_string())?;
    let _cleanup = Cleanup {
        root: root.clone(),
        file: config.clone(),
    };

    let readable = preflight_config_check(&root, "first-pr");
    if readable.status != "ok" {
        return Err(format!(
            "a readable ripr.toml must stay ok, not {}: {}; regenerate the input with the command that wrote it, then rerun",
            readable.status, readable.message
        ));
    }

    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o000))
        .map_err(|error| format!("chmod ripr.toml 000: {error}"))?;
    // A privileged process can still read mode 000, so the denial this
    // test pins cannot occur. Skip visibly rather than fail production
    // behavior that stays correct for unprivileged users.
    if crate::testing::access_denial::skip_unless_denied(
        "unreadable_regular_ripr_toml_is_present_not_ok",
        crate::testing::access_denial::file_read_denied(&config)?,
    ) {
        return Ok(());
    }
    let load_error = match crate::config::load_for_root(&root) {
        Ok(_) => return Err("load_for_root read a file this process cannot read; regenerate the input with the command that wrote it, then rerun".to_string()),
        Err(error) => error,
    };
    if !load_error.contains("ripr.toml") {
        return Err(format!(
            "load_for_root must name ripr.toml for a chmod-000 file: {load_error}; check that the config loader error includes the file path"
        ));
    }
    let check = preflight_config_check(&root, "first-pr");
    if check.status != "needs_attention" {
        return Err(format!(
            "an unreadable regular ripr.toml must need attention, not {}: {}; regenerate the input with the command that wrote it, then rerun",
            check.status, check.message
        ));
    }
    if check.message.contains("built-in advisory defaults") {
        return Err(format!(
            "an unreadable regular ripr.toml must not be described as built-in defaults: {}; check that `preflight_config_check` reports the unreadable file instead",
            check.message
        ));
    }
    if !check.message.contains("ripr.toml") || !check.message.contains("unreadable") {
        return Err(format!(
            "preflight must name ripr.toml as present but unreadable: {}; check that `preflight_config_check` reports the unreadable file instead",
            check.message
        ));
    }
    Ok(())
}

/// A FIFO named `ripr.toml` is present but not a regular file. Preflight
/// must not open it: `bounded_input::read_to_string` waits for a writer.
#[cfg(unix)]
#[test]
fn fifo_ripr_toml_is_present_not_ok_and_does_not_block() -> Result<(), String> {
    use std::os::unix::fs::FileTypeExt as _;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("clock: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-first-pr-preflight-fifo-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let config = root.join("ripr.toml");
    let status = std::process::Command::new("mkfifo")
        .arg(&config)
        .status()
        .map_err(|error| format!("mkfifo: {error}"))?;
    if !status.success() {
        return Err(format!(
            "mkfifo failed: {status}; regenerate the input with the command that wrote it, then rerun"
        ));
    }
    let file_type = std::fs::symlink_metadata(&config)
        .map_err(|error| format!("inspect FIFO fixture: {error}"))?
        .file_type();
    if !file_type.is_fifo() {
        return Err("fixture must be a FIFO named ripr.toml; regenerate the input with the command that wrote it, then rerun".to_string());
    }
    let check = preflight_config_check(&root, "first-pr");
    if check.status != "needs_attention" {
        return Err(format!(
            "a FIFO ripr.toml must need attention, not {}: {}; regenerate the input with the command that wrote it, then rerun",
            check.status, check.message
        ));
    }
    if check.message.contains("built-in advisory defaults") {
        return Err(format!(
            "a FIFO ripr.toml must not be described as built-in defaults: {}; regenerate the input with the command that wrote it, then rerun",
            check.message
        ));
    }
    Ok(())
}
