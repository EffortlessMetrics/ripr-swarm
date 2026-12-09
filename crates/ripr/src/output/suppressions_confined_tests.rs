#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

const VALID_POLICY: &str = "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"probe:inside\"\nreason = \"reviewed\"\nowner = \"team\"\n";
/// Only the unix-only symlink tests write this marker outside the root.
#[cfg(unix)]
const OUTSIDE_SENTINEL: &str = "RIPR_OUTSIDE_SUPPRESSION_SENTINEL_14310";

fn temp_root(name: &str) -> Result<PathBuf, String> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-suppression-confinement-{name}-{}-{nonce}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(root)
}

fn write_policy(root: &Path, relative: &Path, text: &str) -> Result<(), String> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    std::fs::write(path, text).map_err(|err| err.to_string())
}

#[test]
fn removed_root_has_no_policy_to_read() -> Result<(), String> {
    let root = temp_root("removed-root")?;
    std::fs::remove_dir_all(&root).map_err(|err| err.to_string())?;
    assert!(
        load_suppressions_for_root_at(&root, Path::new(".ripr/suppressions.toml"))
            .map_err(|errors| errors.join("\n"))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn direct_in_repository_policy_loads_and_missing_policy_stays_empty() -> Result<(), String> {
    let root = temp_root("direct")?;
    let relative = Path::new(".ripr/suppressions.toml");
    write_policy(&root, relative, VALID_POLICY)?;
    assert_eq!(
        load_suppressions_for_root_at(&root, relative)
            .map_err(|errors| errors.join("\n"))?
            .len(),
        1
    );
    assert!(
        load_suppressions_for_root_at(&root, Path::new(".ripr/missing.toml"))
            .map_err(|errors| errors.join("\n"))?
            .is_empty()
    );
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

#[test]
fn directory_and_parent_traversal_fail_with_the_fixed_refusal() -> Result<(), String> {
    let root = temp_root("invalid-kind")?;
    std::fs::create_dir_all(root.join(".ripr/policy.toml")).map_err(|err| err.to_string())?;
    for relative in [Path::new(".ripr/policy.toml"), Path::new("../outside.toml")] {
        let errors = load_suppressions_for_root_at(&root, relative)
            .err()
            .ok_or("unsafe path must fail closed")?;
        assert_eq!(errors, vec![CONFINEMENT_REFUSAL.to_string()]);
    }
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn in_repository_symlink_to_regular_file_remains_supported() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let root = temp_root("inside-link")?;
    write_policy(&root, Path::new("policies/accepted.toml"), VALID_POLICY)?;
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;
    symlink(
        Path::new("../policies/accepted.toml"),
        root.join(".ripr/suppressions.toml"),
    )
    .map_err(|err| err.to_string())?;
    assert_eq!(
        load_suppressions_for_root_at(&root, Path::new(".ripr/suppressions.toml"))
            .map_err(|errors| errors.join("\n"))?
            .len(),
        1
    );
    std::fs::remove_dir_all(root).map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn outside_symlink_is_refused_before_outside_bytes_are_read() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let sandbox = temp_root("outside-link")?;
    let root = sandbox.join("repo");
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;
    let outside = sandbox.join("outside.toml");
    std::fs::write(&outside, format!("owner = {OUTSIDE_SENTINEL}\n"))
        .map_err(|err| err.to_string())?;
    symlink(&outside, root.join(".ripr/suppressions.toml")).map_err(|err| err.to_string())?;

    let error = load_suppressions_for_root_at(&root, Path::new(".ripr/suppressions.toml"))
        .err()
        .ok_or("outside link must fail closed")?
        .join("\n");
    assert_eq!(error, CONFINEMENT_REFUSAL);
    assert!(!error.contains(OUTSIDE_SENTINEL), "{error}");
    assert!(!error.contains(&outside.display().to_string()), "{error}");
    std::fs::remove_dir_all(sandbox).map_err(|err| err.to_string())?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_looping_and_nested_outside_links_fail_closed() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let sandbox = temp_root("bad-links")?;
    let root = sandbox.join("repo");
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;

    symlink(root.join("missing.toml"), root.join(".ripr/dangling.toml"))
        .map_err(|err| err.to_string())?;
    symlink("loop-b.toml", root.join(".ripr/loop-a.toml")).map_err(|err| err.to_string())?;
    symlink("loop-a.toml", root.join(".ripr/loop-b.toml")).map_err(|err| err.to_string())?;

    let outside_dir = sandbox.join("outside-dir");
    std::fs::create_dir_all(&outside_dir).map_err(|err| err.to_string())?;
    std::fs::write(
        outside_dir.join("suppressions.toml"),
        format!("owner = {OUTSIDE_SENTINEL}\n"),
    )
    .map_err(|err| err.to_string())?;
    symlink(&outside_dir, root.join("linked-policy-dir")).map_err(|err| err.to_string())?;

    for relative in [
        Path::new(".ripr/dangling.toml"),
        Path::new(".ripr/loop-a.toml"),
        Path::new("linked-policy-dir/suppressions.toml"),
    ] {
        let error = load_suppressions_for_root_at(&root, relative)
            .err()
            .ok_or("unsafe link must fail closed")?
            .join("\n");
        assert_eq!(error, CONFINEMENT_REFUSAL);
        assert!(!error.contains(OUTSIDE_SENTINEL), "{error}");
    }

    std::fs::remove_dir_all(sandbox).map_err(|err| err.to_string())?;
    Ok(())
}
