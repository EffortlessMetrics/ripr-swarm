#![cfg(not(ripr_lib_test_skip = "app"))]
use super::recorded_workflow_path_matches;

#[test]
fn producer_root_spellings_and_escape_decoys_are_distinct() -> Result<(), String> {
    let root = std::env::current_dir()
        .and_then(|path| path.canonicalize())
        .map_err(|error| error.to_string())?;
    let relative = "target/ripr/workflow/after.check-findings.json";
    for (recorded, actual) in [
        (".", relative),
        (
            "./project",
            "project/target/ripr/workflow/after.check-findings.json",
        ),
        (
            "../project",
            "../project/target/ripr/workflow/after.check-findings.json",
        ),
    ] {
        if !recorded_workflow_path_matches(&root, recorded, Some(actual), relative)? {
            return Err(format!("valid spelling {recorded} was refused"));
        }
    }
    let absolute = root.join(relative);
    let root_text = root.to_str().ok_or("root is not UTF-8")?;
    let actual = absolute.to_str().ok_or("path is not UTF-8")?;
    let other_root = root.parent().ok_or("root has no parent")?;
    let other_text = other_root.to_str().ok_or("other root is not UTF-8")?;
    let other_path = other_root.join(relative);
    let other_path = other_path.to_str().ok_or("other path is not UTF-8")?;
    if !recorded_workflow_path_matches(&root, root_text, Some(actual), relative)?
        || recorded_workflow_path_matches(
            &root,
            ".",
            Some("../target/ripr/workflow/after.check-findings.json"),
            relative,
        )?
        || recorded_workflow_path_matches(
            &root,
            ".",
            Some("target/ripr/workflow/other.json"),
            relative,
        )?
        || recorded_workflow_path_matches(&root, other_text, Some(other_path), relative)?
    {
        return Err("root or escape decoy compared incorrectly".to_string());
    }
    Ok(())
}

/// #19173: a recorded relative root keeps its leading `..` chain, so `../..`
/// binds `../../target/..` but not a path with fewer `..`.
#[test]
fn a_leading_parent_chain_in_the_recorded_root_is_kept() -> Result<(), String> {
    let root = std::env::current_dir()
        .and_then(|path| path.canonicalize())
        .map_err(|error| error.to_string())?;
    let relative = "target/ripr/workflow/after.check-findings.json";
    let deep = format!("../../{relative}");
    let shallow = format!("../{relative}");
    if !recorded_workflow_path_matches(&root, "../..", Some(&deep), relative)? {
        return Err("../.. did not bind ../../target/...".to_string());
    }
    if recorded_workflow_path_matches(&root, "../..", Some(&shallow), relative)? {
        return Err("../.. bound ../target/...".to_string());
    }
    Ok(())
}

/// #11444: the canonical root is a verbatim `\\?\D:\..` path on Windows,
/// while the producer records the invoked spelling (a drive-letter path, either
/// separator). Both name one place and must bind.
#[cfg(windows)]
#[test]
fn verbatim_and_plain_windows_spellings_bind_the_same_path() -> Result<(), String> {
    let root = std::env::current_dir()
        .and_then(|path| path.canonicalize())
        .map_err(|error| error.to_string())?;
    let verbatim = root.to_str().ok_or("root is not UTF-8")?.to_string();
    let plain = verbatim.trim_start_matches(r"\\?\").to_string();
    assert!(verbatim.starts_with(r"\\?\"), "{verbatim}");
    let relative = "target/ripr/workflow/after.check-findings.json";
    let slashed = plain.replace('\\', "/");
    for (recorded, observed) in [
        (&verbatim, format!("{slashed}/{relative}")),
        (&plain, format!("{slashed}/{relative}")),
        (
            &slashed,
            format!("{plain}\\target\\ripr\\workflow\\after.check-findings.json"),
        ),
        (
            &verbatim,
            format!("{verbatim}\\target\\ripr\\workflow\\after.check-findings.json"),
        ),
    ] {
        if !recorded_workflow_path_matches(&root, recorded, Some(&observed), relative)? {
            return Err(format!("{recorded} did not bind {observed}"));
        }
    }
    if recorded_workflow_path_matches(
        &root,
        &verbatim,
        Some(&format!("{slashed}/target/ripr/workflow/other.json")),
        relative,
    )? {
        return Err("a different file bound".to_string());
    }
    Ok(())
}
