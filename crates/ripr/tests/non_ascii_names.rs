//! #21281: a name's spelling does not change a verdict. Each case renames one
//! name of a fixture everywhere, once with an ASCII letter and once with a
//! non-ASCII one, and both have to read the same. So does a comment that holds
//! a symbol.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Fixture, renamed name. Each of these read differently before #21281.
const CASES: &[(&str, &str)] = &[
    ("err_selected_payload_coincident", "check"),
    ("owner_result_rebound_index_write", "amount"),
    ("rust_lossy_post_operation_pin", "scale"),
    ("return_value_helper_guard_unentered", "api"),
    ("invisible_change_tuple_agreeing_component", "pair"),
    ("rust_deref_receiver_inline_owner", "limit"),
    ("rust_deleted_arm_shared_variant_not_confirmed", "Byte"),
    ("call_wrapped_clamp_separating_input_exposed", "level"),
    ("typescript_effect_unrelated_state_assertion", "audit"),
    ("typescript_guard_skipped_beside_test_constants", "total"),
    ("typescript_replace_all_one_match", "slug"),
    ("typescript_returned_field_same_length", "make"),
    ("typescript_push_escaped_nondiscriminator", "nhi"),
    ("javascript_commonjs_untaken_branch", "price"),
    ("javascript_catch_json_parse_valid_input", "safeParse"),
    ("python_truthiness_swap_no_exposed_credit", "pick"),
    (
        "python_list_slice_omits_changed_element_weakly_exposed",
        "triple",
    ),
    ("typescript_each_rows_leave_guard_unmet", "tier"),
    ("typescript_for_of_empty_array_argument", "sum"),
    (
        "typescript_join_separator_multi_element_row_exposed",
        "joinWords",
    ),
    ("typescript_spy_other_method_call_record", "process"),
];

/// Cases whose reader compares names as they are written. It refuses a letter
/// that has a second spelling, so only [`LETTERS_OF_ONE_SPELLING`] apply.
const COMPARED_AS_WRITTEN: &[(&str, &str)] = &[
    ("python_empty_comprehension_not_credited", "values"),
    ("python_unused_fallback_not_credited", "options"),
    ("python_sort_direction_no_exposed_credit", "xs"),
    ("python_deleted_guarded_assignment_outside", "total"),
    ("python_guard_body_loop_input", "n"),
    ("rust_changed_guard_no_call_separates", "price_cents"),
    (
        "invisible_change_test_file_const_argument",
        "same_const_twice",
    ),
    ("python_bool_method_bare_assert_exposed", "is_dir"),
    ("python_property_membership_getter", "is_redirect"),
    (
        "python_unittest_bool_assert_on_boundary_exposed",
        "is_small",
    ),
    ("python_error_path_shape", "require_positive"),
    ("python_call_chain_credit", "render_ledger"),
    ("python_method_result_local_exposed", "expire"),
    ("python_guarded_field_retained", "note"),
    ("python_guarded_write_entered", "note"),
    ("python_method_result_module_factory_exposed", "bump_pre"),
];

/// A precomposed letter, a decomposed one (`e` and U+0301) and a letter
/// without case.
const LETTERS: &[&str] = &["\u{e9}", "e\u{301}", "日"];

const LETTERS_OF_ONE_SPELLING: &[&str] = &["\u{e9}", "日"];

fn renamed(text: &str, from: &str, to: &str) -> String {
    let is_word = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(from) {
        let after = &rest[at + from.len()..];
        let whole = !rest[..at].ends_with(is_word) && !after.starts_with(is_word);
        out.push_str(&rest[..at]);
        out.push_str(if whole { to } else { from });
        rest = after;
    }
    out + rest
}

fn copy_edited(source: &Path, target: &Path, edit: &dyn Fn(&str) -> String) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|error| error.to_string())?;
    for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
        let path = entry.map_err(|error| error.to_string())?.path();
        let name = path.file_name().ok_or("a directory entry has a name")?;
        let copy = target.join(name);
        if path.is_dir() {
            if name != "target" {
                copy_edited(&path, &copy, edit)?;
            }
            continue;
        }
        let text = fs::read_to_string(&path).map_err(|error| error.to_string())?;
        fs::write(copy, edit(&text)).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The class and line of every finding for `fixture` with `from` named `to`.
fn classes(fixture: &str, from: &str, to: &str) -> Result<Vec<String>, String> {
    classes_edited(fixture, &|text| renamed(text, from, to))
}

/// The class and line of every finding for `fixture` with `edit` applied to
/// its sources and its diff.
fn classes_edited(fixture: &str, edit: &dyn Fn(&str) -> String) -> Result<Vec<String>, String> {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(fixture);
    let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
    let root = dir.path().join("repo");
    copy_edited(&fixture.join("input"), &root, edit)?;
    let diff = fs::read_to_string(fixture.join("diff.patch")).map_err(|error| error.to_string())?;
    let patch = dir.path().join("diff.patch");
    fs::write(&patch, edit(&diff)).map_err(|error| error.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .args(["check", "--format", "json", "--root"])
        .arg(&root)
        .arg("--diff")
        .arg(&patch)
        .output()
        .map_err(|error| error.to_string())?;
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("{error}: {}", String::from_utf8_lossy(&output.stderr)))?;
    let findings = report["findings"].as_array().ok_or("a findings array")?;
    let mut classes: Vec<String> = findings
        .iter()
        .map(|finding| format!("{} {}", finding["probe"]["line"], finding["classification"]))
        .collect();
    classes.sort();
    Ok(classes)
}

/// Where `fixture` reads differently once `name` holds a non-ASCII letter.
fn differences((fixture, name): &(&str, &str), letters: &[&str]) -> Result<Vec<String>, String> {
    let expected = classes(fixture, name, &format!("{name}z"))?;
    if expected.is_empty() {
        return Err(format!("{fixture} has no finding"));
    }
    let mut wrong = Vec::new();
    for letter in letters {
        for spelled in [format!("{name}{letter}"), format!("{letter}{name}")] {
            let found = classes(fixture, name, &spelled)?;
            if found != expected {
                wrong.push(format!("{fixture} {spelled}: {found:?}, not {expected:?}"));
            }
        }
    }
    Ok(wrong)
}

/// Whether this build reads the language of `fixture`: the Rust-only build
/// leaves the preview languages out (#20634).
fn is_read((fixture, _): &&(&str, &str)) -> bool {
    match fixture.split('_').next() {
        Some("typescript" | "javascript") => cfg!(feature = "lang-typescript"),
        Some("python") => cfg!(feature = "lang-python"),
        _ => true,
    }
}

#[test]
fn a_non_ascii_letter_in_a_name_keeps_the_verdict() -> Result<(), String> {
    keep_their_verdicts(CASES, LETTERS)
}

#[test]
fn a_letter_of_one_spelling_keeps_the_verdict_where_names_are_compared() -> Result<(), String> {
    keep_their_verdicts(COMPARED_AS_WRITTEN, LETTERS_OF_ONE_SPELLING)
}

fn keep_their_verdicts(cases: &[(&str, &str)], letters: &[&str]) -> Result<(), String> {
    let mut wrong = Vec::new();
    let cases: Vec<_> = cases.iter().filter(is_read).collect();
    for cases in cases.chunks(4) {
        let results = std::thread::scope(|scope| {
            let runs: Vec<_> = cases
                .iter()
                .map(|&case| scope.spawn(move || differences(case, letters)))
                .collect();
            runs.into_iter()
                .map(|run| {
                    run.join()
                        .unwrap_or_else(|_panic| Err("a case panicked".to_string()))
                })
                .collect::<Result<Vec<_>, String>>()
        })?;
        wrong.extend(results.into_iter().flatten());
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// Python reads the fullwidth `\u{ff52}` as `r`, so two names in one file can
/// be the same without looking so. Such a name still withholds the credit.
#[test]
fn a_letter_that_python_folds_still_withholds_the_credit() -> Result<(), String> {
    let mut wrong = Vec::new();
    for (fixture, name) in [
        ("python_bool_method_bare_assert_exposed", "is_dir"),
        (
            "python_unittest_bool_assert_on_boundary_exposed",
            "is_small",
        ),
        ("python_method_result_local_exposed", "expire"),
    ] {
        let found = classes(fixture, name, &format!("{name}\u{ff52}"))?;
        if found.is_empty() || found.iter().any(|class| class.ends_with("\"exposed\"")) {
            wrong.push(format!("{fixture}: {found:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

/// `text`, a Python file or a diff of one, with `comment` at the end of its
/// `def`, `class` and `assert` lines.
fn commented(text: &str, comment: &str) -> String {
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let code = line.trim_end_matches('\n');
        out.push_str(code);
        let start = code.trim_start_matches(['+', '-', ' ']);
        if ["def ", "class ", "assert "]
            .iter()
            .any(|word| start.starts_with(word))
        {
            out.push_str("  # ");
            out.push_str(comment);
        }
        out.push_str(&line[code.len()..]);
    }
    out
}

/// A comment spells no name, so an arrow or a currency sign in it changes no
/// verdict.
#[test]
fn a_symbol_in_a_comment_keeps_the_verdict() -> Result<(), String> {
    let mut wrong = Vec::new();
    for fixture in [
        "python_dunder_truthiness_integer",
        "python_init_default_return_arrow_no_boundary",
        "python_method_result_alternate_constructor_exposed",
        "python_method_result_local_exposed",
        "python_method_result_module_factory_exposed",
        "python_property_membership_getter",
    ] {
        let expected = classes_edited(fixture, &|text| commented(text, "to 5 EUR"))?;
        let found = classes_edited(fixture, &|text| commented(text, "\u{2192} 5 \u{20ac}"))?;
        if expected.is_empty() || found != expected {
            wrong.push(format!("{fixture}: {found:?}, not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}
