use super::super::super::commands::check;

struct Guard(std::path::PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn trailing_dot_artifact_name_is_refused_with_the_stripped_name() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-4951-artifact-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let _guard = Guard(root.clone());
    let error = check(&[
        "--root".to_string(),
        root.display().to_string(),
        "--write-artifact".to_string(),
        "artifact.".to_string(),
    ])
    .err()
    .unwrap_or_default();
    assert!(
        error.contains("--write-artifact artifact. would be written as \"artifact\""),
        "{error}"
    );
    assert!(
        error.contains("Windows strips trailing dots and spaces"),
        "{error}"
    );
    assert!(
        error.contains("pass a name without trailing dots or spaces"),
        "{error}"
    );
    // The refusal precedes analysis, so nothing was written under either
    // spelling.
    assert!(
        !root.join("artifact").exists(),
        "artifact must not be written"
    );
    assert!(
        !root.join("artifact.").exists(),
        "artifact. must not be written"
    );
    Ok(())
}

// #4958: an interior stripped component is refused too, naming the
// normalized path the platform would actually write.
#[test]
fn interior_stripped_artifact_component_is_refused_with_the_written_path() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!("ripr-4958-artifact-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let _guard = Guard(root.clone());
    let error = check(&[
        "--root".to_string(),
        root.display().to_string(),
        "--write-artifact".to_string(),
        "a./b.json".to_string(),
    ])
    .err()
    .unwrap_or_default();
    assert!(
        error.contains("--write-artifact a./b.json would be written as"),
        "{error}"
    );
    // The normalized written path is named (path Debug escapes the
    // separator), and the refusal keeps the landed repair hint.
    assert!(error.contains(r"a\\b.json"), "{error}");
    assert!(
        error.contains("Windows strips trailing dots and spaces"),
        "{error}"
    );
    assert!(
        error.contains("pass a name without trailing dots or spaces"),
        "{error}"
    );
    // The refusal precedes analysis, so nothing was written under either
    // interior spelling.
    assert!(
        !root.join("a").exists(),
        "normalized directory must not be written"
    );
    assert!(
        !root.join("a.").exists(),
        "typed directory must not be written"
    );
    Ok(())
}
