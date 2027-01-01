#![cfg(not(ripr_lib_test_skip = "cli"))]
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

fn argv(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

#[test]
fn conflicting_repeat_of_a_once_flag_names_both_values() {
    let args = argv(&["--out", "a.json", "--quiet", "--out", "b.json"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "evidence-health", &["--out"], &["--root"]),
        Err(
            "evidence-health takes --out once (got 'a.json' and 'b.json'); pass one of them"
                .to_string()
        )
    );
}

#[test]
fn identical_repeat_and_single_use_are_accepted() {
    let args = argv(&["--out", "a.json", "--out", "a.json", "--out-md", "a.md"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "evidence-health", &["--out", "--out-md"], &[]),
        Ok(())
    );
}

#[test]
fn a_later_return_to_the_first_value_does_not_hide_the_conflict() {
    let args = argv(&["--out", "a", "--out", "b", "--out", "a"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "outcome", &["--out"], &[]),
        Err("outcome takes --out once (got 'a' and 'b'); pass one of them".to_string())
    );
}

#[test]
fn flags_outside_the_once_list_keep_repeating() {
    let args = argv(&[
        "--mode", "fast", "--mode", "deep", "--label", "a", "--label", "b",
    ]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "diff", &["--base"], &["--mode", "--label"]),
        Ok(())
    );
}

#[test]
fn a_value_that_spells_a_flag_is_not_read_as_one() {
    // `--note --out` gives the note the text `--out`; it is not an `--out`.
    let args = argv(&[
        "--note", "--out", "--out", "a", "--mode", "--out", "--out", "a",
    ]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "pilot", &["--out"], &["--note", "--mode"]),
        Ok(())
    );
    // The value of a once flag is skipped the same way.
    let args = argv(&["--base", "--out", "--out", "a"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "pilot", &["--base", "--out"], &[]),
        Ok(())
    );
}

#[test]
fn alternate_spellings_count_as_one_flag() {
    let aliases = [("--out-dir", "--output-dir")];
    let args = argv(&["--output-dir", "a", "--out-dir", "b"]);
    assert_eq!(
        refuse_conflicting_repeats_aliased(&args, "first-pr", &["--output-dir"], &aliases, &[]),
        Err("first-pr takes --output-dir once (got 'a' and 'b'); pass one of them".to_string())
    );
    let args = argv(&["--out-dir", "a", "--output-dir", "a"]);
    assert_eq!(
        refuse_conflicting_repeats_aliased(&args, "first-pr", &["--output-dir"], &aliases, &[]),
        Ok(())
    );
}

#[test]
fn a_trailing_flag_without_a_value_is_left_to_the_parser() {
    let args = argv(&["--out", "a", "--out"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "outcome", &["--out"], &[]),
        Ok(())
    );
}

#[test]
fn a_help_request_is_left_to_the_parser_and_a_blank_value_is_a_value() {
    for help in ["--help", "-h"] {
        let args = argv(&["--out", "a", "--out", "b", help]);
        assert_eq!(
            refuse_conflicting_repeats(&args, "explain", &["--out"], &[]),
            Ok(())
        );
    }
    // `--note --help` is a note, not a help request.
    let args = argv(&["--note", "--help", "--out", "a", "--out", "b"]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "explain", &["--out"], &["--note"]),
        Err("explain takes --out once (got 'a' and 'b'); pass one of them".to_string())
    );
    // A blank value is still a value: an unset `$VAR` must not replace `a`.
    let args = argv(&["--base", "a", "--base", ""]);
    assert_eq!(
        refuse_conflicting_repeats(&args, "pilot", &["--base"], &[]),
        Err("pilot takes --base once (got 'a' and ''); pass one of them".to_string())
    );
}
