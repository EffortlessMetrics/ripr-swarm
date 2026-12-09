#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::*;

#[test]
fn default_output_follows_a_named_root_and_keeps_the_dot_spelling() {
    let default = "target/ripr/review/comments.json";
    assert_eq!(
        default_output_under_root(Path::new("."), default),
        PathBuf::from(default)
    );
    assert_eq!(
        default_output_under_root(Path::new("crates/itoa"), default),
        Path::new("crates/itoa").join(default)
    );
}

#[test]
fn first_root_sets_the_value_from_the_implicit_default() -> Result<(), String> {
    let reconciled = reconcile_root(Path::new("."), false, "workspace", "check")?;
    if reconciled.as_path() != Path::new("workspace") {
        return Err(format!("first --root was not stored: {reconciled:?}"));
    }
    Ok(())
}

#[test]
fn identical_repeat_is_absorbed() -> Result<(), String> {
    let reconciled = reconcile_root(Path::new("workspace"), true, "workspace", "check")?;
    if reconciled.as_path() != Path::new("workspace") {
        return Err(format!("identical repeat changed the root: {reconciled:?}"));
    }
    Ok(())
}

#[test]
fn conflicting_repeat_refuses_and_names_both_values() -> Result<(), String> {
    match reconcile_root(Path::new("a"), true, "b", "check") {
        Err(error) if error == "check takes --root once (got 'a' and 'b')" => Ok(()),
        other => Err(format!(
            "conflicting repeat was not refused as expected: {other:?}"
        )),
    }
}

#[test]
fn upgrade_from_implicit_default_then_conflict_refuses() -> Result<(), String> {
    // `--root x` upgrades the implicit default `.`...
    let first = reconcile_root(Path::new("."), false, "x", "status")?;
    if first.as_path() != Path::new("x") {
        return Err(format!("first --root was not stored: {first:?}"));
    }
    // ...so a later `--root y` conflicts with x, not with the default.
    match reconcile_root(Path::new("x"), true, "y", "status") {
        Err(error) if error == "status takes --root once (got 'x' and 'y')" => Ok(()),
        other => Err(format!(
            "second explicit --root with a different value was not refused: {other:?}"
        )),
    }
}

#[test]
fn implicit_default_never_conflicts_with_itself() -> Result<(), String> {
    // No explicit --root yet: any first value is accepted, including the
    // default spelled out (`--root .` on a `.`-defaulted parser).
    let reconciled = reconcile_root(Path::new("."), false, ".", "doctor")?;
    if reconciled.as_path() != Path::new(".") {
        return Err(format!(
            "--root . on the implicit default changed the root: {reconciled:?}"
        ));
    }
    Ok(())
}
