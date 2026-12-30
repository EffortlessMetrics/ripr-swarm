#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::*;

const POLICY: &str = "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"src/lib.rs\"\nfunction = \"discount\"\nreason = \"Known.\"\nowner = \"shop\"\n";

fn scratch(label: &str) -> Result<std::path::PathBuf, String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-ci-packet-suppression-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|err| err.to_string())?
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).map_err(|err| err.to_string())?;
    Ok(root)
}

#[test]
fn explicit_cli_policy_is_validated_fail_closed() -> Result<(), String> {
    let root = scratch("cli-missing")?;
    let err = resolve_suppression_policy(&root, Some("missing.toml"), "")
        .err()
        .ok_or("missing explicit policy must fail")?;
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        err.contains("missing or invalid") || err.contains("not a regular file"),
        "{err}"
    );
    Ok(())
}

#[test]
fn config_path_applies_only_when_the_file_exists() -> Result<(), String> {
    let root = scratch("config-absent")?;
    assert_eq!(
        resolve_suppression_policy(&root, None, "")?,
        None,
        "no config file means no implicit policy"
    );
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;
    std::fs::write(root.join(".ripr/suppressions.toml"), POLICY).map_err(|err| err.to_string())?;
    assert_eq!(
        resolve_suppression_policy(&root, None, "")?,
        None,
        "a manifest alone without ripr.toml must not auto-apply"
    );
    let _ = std::fs::remove_file(root.join(".ripr/suppressions.toml"));
    let _ = std::fs::remove_dir(root.join(".ripr"));
    std::fs::write(
        root.join("ripr.toml"),
        "[suppressions]\npath = \".ripr/suppressions.toml\"\n",
    )
    .map_err(|err| err.to_string())?;
    assert_eq!(
        resolve_suppression_policy(&root, None, "")?,
        None,
        "configured path without a file stays off"
    );
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;
    std::fs::write(root.join(".ripr/suppressions.toml"), POLICY).map_err(|err| err.to_string())?;
    let applied = resolve_suppression_policy(&root, None, "")?.ok_or("expected policy")?;
    assert_eq!(applied.argv_path, ".ripr/suppressions.toml");
    assert_eq!(applied.source, SuppressionPolicySource::Config);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn config_without_authored_suppressions_path_stays_off() -> Result<(), String> {
    let root = scratch("analysis-only")?;
    std::fs::create_dir_all(root.join(".ripr")).map_err(|err| err.to_string())?;
    std::fs::write(root.join(".ripr/suppressions.toml"), POLICY).map_err(|err| err.to_string())?;
    std::fs::write(root.join("ripr.toml"), "[analysis]\nmode = \"fast\"\n")
        .map_err(|err| err.to_string())?;
    assert_eq!(
        resolve_suppression_policy(&root, None, "")?,
        None,
        "ripr.toml without suppressions.path must not opt into the default manifest"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
#[cfg(unix)]
fn argv_path_is_forwarded_without_normalization() -> Result<(), String> {
    let root = scratch("slash-name")?;
    let path_text = r"policy\choice.toml";
    let escaped = root.join(path_text);
    std::fs::write(&escaped, POLICY).map_err(|err| err.to_string())?;
    let applied =
        resolve_suppression_policy(&root, Some(path_text), "")?.ok_or("expected policy")?;
    assert_eq!(applied.argv_path, path_text);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn whitespace_in_explicit_path_does_not_fall_back_to_trimmed_file() -> Result<(), String> {
    let root = scratch("space-path")?;
    std::fs::write(root.join("policy.toml"), POLICY).map_err(|err| err.to_string())?;
    let err = resolve_suppression_policy(&root, Some(" policy.toml"), "")
        .err()
        .ok_or("leading space path must fail when only policy.toml exists")?;
    assert!(
        err.contains("not a regular file") || err.contains("missing or invalid"),
        "{err}"
    );
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn env_overrides_config() -> Result<(), String> {
    let root = scratch("env-wins")?;
    std::fs::write(
        root.join("ripr.toml"),
        "[suppressions]\npath = \".ripr/suppressions.toml\"\n",
    )
    .map_err(|err| err.to_string())?;
    std::fs::create_dir_all(root.join("policy")).map_err(|err| err.to_string())?;
    std::fs::write(root.join("policy/alt.toml"), POLICY).map_err(|err| err.to_string())?;
    let applied =
        resolve_suppression_policy(&root, None, "policy/alt.toml")?.ok_or("env policy")?;
    assert_eq!(applied.argv_path, "policy/alt.toml");
    assert_eq!(applied.source, SuppressionPolicySource::Env);
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}
