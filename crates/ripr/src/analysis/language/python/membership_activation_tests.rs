#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Pins for the literal-collection membership member rule (#15632).
//!
//! An edit to the members of `val in (...)` credits `exposed` only when a
//! strong related call passes an altered member; each case below has a
//! control that keeps the credit once such an input exists.

use super::classify::{PythonNoBehaviorContext, classify_change_with_context};
use super::owners_tests::{extract_owners, extract_tests};
use super::*;
use std::path::Path;

const OWNER_FILE: &str = "src/conv.py";
const TEST_FILE: &str = "tests/test_conv.py";
const IMPORTS: &str = "import pytest\nfrom src.conv import to_bool";

/// The attrs `to_bool` shape after removing `"y"` from the truthy set; the
/// changed line is line 5.
const TO_BOOL: &str = "def to_bool(val):\n    if isinstance(val, str):\n        val = val.lower()\n\n    if val in (True, \"true\", \"t\", \"yes\", \"on\", \"1\", 1):\n        return True\n    if val in (False, \"false\", \"f\", \"no\", \"n\", \"off\", \"0\", 0):\n        return False\n\n    raise ValueError(val)\n";
const TO_BOOL_OLD: &str =
    "    if val in (True, \"true\", \"t\", \"yes\", \"y\", \"on\", \"1\", 1):";

fn finding_at(
    owner: &str,
    line: usize,
    old_line: &str,
    test_body: &str,
) -> Result<Finding, String> {
    let new_line = owner
        .lines()
        .nth(line - 1)
        .ok_or_else(|| format!("owner has no line {line}"))?;
    let owners = extract_owners(Path::new(OWNER_FILE), owner);
    let tests = extract_tests(Path::new(TEST_FILE), &format!("{IMPORTS}\n\n\n{test_body}"));
    if tests.is_empty() {
        return Err("fixture should parse at least one test".to_string());
    }
    classify_change_with_context(
        Path::new(OWNER_FILE),
        line,
        new_line,
        Some(old_line),
        &owners,
        &tests,
        PythonNoBehaviorContext::default(),
        Some(owner),
    )
    .ok_or_else(|| "changed line should classify".to_string())
}

fn class_at(
    owner: &str,
    line: usize,
    old_line: &str,
    test_body: &str,
) -> Result<ExposureClass, String> {
    finding_at(owner, line, old_line, test_body).map(|finding| finding.class)
}

fn discriminators(finding: &Finding) -> Vec<String> {
    finding
        .activation
        .missing_discriminators
        .iter()
        .map(|fact| fact.value.clone())
        .collect()
}

fn truthy_cases(cases: &str) -> String {
    format!(
        "@pytest.mark.parametrize(\"val\", [{cases}])\ndef test_truthy(val):\n    assert to_bool(val) == True\n"
    )
}

/// Exercise the production classifier and its run memo. A table row looks
/// like a membership element until the enclosing comparison is checked.
#[test]
fn changed_rows_share_the_module_parse_but_keep_individual_edits() -> Result<(), String> {
    use super::membership_activation::SITE_PARSES;

    let tests = extract_tests(
        Path::new(TEST_FILE),
        &format!("{IMPORTS}\n\n{}", truthy_cases("14")),
    );
    assert!(!tests.is_empty());
    for (source, membership) in [
        (
            "def to_bool(val):\n    rows = [\n        11,\n        12,\n        13,\n    ]\n    return val in rows\n",
            false,
        ),
        (
            "def to_bool(val):\n    return val in (\n        11,\n        12,\n        13,\n    )\n",
            true,
        ),
    ] {
        let file = Path::new(OWNER_FILE);
        let owners = extract_owners(file, source);
        let mut origins = crate::value_origins::ValueOrigins::default();
        let mut memo = related_tests::RelatedCandidateMemo::default();
        SITE_PARSES.with(|count| count.set(0));
        for (line, new, old) in [(3, 11, 21), (4, 12, 22), (5, 13, 23)] {
            let finding = classify_change_with_value_origins(
                file,
                line,
                &format!("        {new},"),
                Some(&format!("        {old},")),
                &owners,
                &tests,
                PythonNoBehaviorContext::default(),
                Some(source),
                &mut origins,
                Some(&mut memo),
            )
            .ok_or_else(|| format!("line {line} should classify"))?;
            if membership {
                assert_eq!(finding.class, ExposureClass::WeaklyExposed);
                assert_eq!(discriminators(&finding), vec![format!("val == {old}")]);
            }
        }
        assert_eq!(SITE_PARSES.with(std::cell::Cell::get), 1, "{source}");
    }
    Ok(())
}

/// A cached parse error must neither trigger repeated work nor mask a
/// comparison at the same coordinates in the next file (#19109).
#[test]
fn membership_parse_failures_stay_with_their_file() -> Result<(), String> {
    use super::membership_activation::{SITE_PARSES, python_membership_member_gap};

    let valid = "def to_bool(val):\n    return val in (\n        11,\n        12,\n    )\n";
    let invalid = valid.replace("val):", "val)");
    let owners = extract_owners(Path::new(OWNER_FILE), valid);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "to_bool")
        .ok_or_else(|| "missing to_bool".to_string())?;
    let mut memo = related_tests::RelatedCandidateMemo::default();
    SITE_PARSES.with(|count| count.set(0));
    for (line, new, old) in [
        (3, "        11,", "        21,"),
        (4, "        12,", "        22,"),
    ] {
        let focus = assertion_selection::PythonAssertionFocus::for_change(
            crate::domain::ProbeFamily::Predicate,
            new,
            Some(old),
        );
        for (path, source, expected) in [
            ("src/broken.py", invalid.as_str(), false),
            (OWNER_FILE, valid, true),
        ] {
            let sites = memo.membership_sites(Path::new(path));
            let gap = python_membership_member_gap(
                &sites,
                owner,
                source,
                line,
                new,
                old,
                None,
                &[],
                &focus,
            );
            assert_eq!(gap.is_some(), expected, "{path}:{line}");
        }
    }
    assert_eq!(SITE_PARSES.with(std::cell::Cell::get), 2);
    Ok(())
}

#[test]
fn deleted_members_share_one_parse_per_revision() -> Result<(), String> {
    use super::membership_activation::{
        MembershipSites, SITE_PARSES, python_membership_deleted_gap,
    };

    let old = "def to_bool(val):\n    return val in (\n        1,\n        2,\n        3,\n        4,\n    )\n";
    let new = "def to_bool(val):\n    return val in (\n        1,\n        4,\n    )\n";
    let owners = extract_owners(Path::new(OWNER_FILE), new);
    let owner = owners
        .iter()
        .find(|owner| owner.name == "to_bool")
        .ok_or_else(|| "fixture should have a function owner".to_string())?;
    let sites = MembershipSites::default();
    SITE_PARSES.with(|count| count.set(0));
    for (line, removed) in [(4, "        2,"), (5, "        3,")] {
        let focus = assertion_selection::PythonAssertionFocus::for_change(
            crate::domain::ProbeFamily::Predicate,
            removed,
            None,
        );
        let gap =
            python_membership_deleted_gap(&sites, owner, old, line, new, 4, removed, &[], &focus);
        assert!(gap.is_some(), "missing gap on old line {line}");
    }
    assert_eq!(SITE_PARSES.with(std::cell::Cell::get), 2);
    Ok(())
}

#[test]
fn a_removed_member_no_case_passes_does_not_credit() -> Result<(), String> {
    let body = truthy_cases("\"true\", \"t\", \"yes\", \"on\", \"1\"");
    let finding = finding_at(TO_BOOL, 5, TO_BOOL_OLD, &body)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    // A case that passes the removed member discriminates the edit.
    let reached = truthy_cases("\"true\", \"y\", \"on\"");
    assert_eq!(
        class_at(TO_BOOL, 5, TO_BOOL_OLD, &reached)?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn a_case_the_normalization_changes_is_not_placed_on_the_member() -> Result<(), String> {
    // `"Y"` lowers to `"y"` before the test, so it never reaches a removed
    // `"Y"` member, and it is not placed on a removed `"y"` either.
    let old_upper = "    if val in (True, \"true\", \"t\", \"yes\", \"Y\", \"on\", \"1\", 1):";
    let body = truthy_cases("\"true\", \"Y\"");
    assert_eq!(
        class_at(TO_BOOL, 5, old_upper, &body)?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class_at(TO_BOOL, 5, TO_BOOL_OLD, &body)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_non_string_counts_only_under_an_isinstance_guarded_normalization() -> Result<(), String> {
    let old = "    if val in (True, \"true\", \"t\", \"yes\", \"on\", \"1\", 1, 2):";
    let body = truthy_cases("\"yes\", 2");
    assert_eq!(class_at(TO_BOOL, 5, old, &body)?, ExposureClass::Exposed);
    // Without the guard `2 .lower()` raises before the membership test.
    let unguarded = "def to_bool(val):\n    val = val.lower()\n    if val in (\"yes\", \"on\"):\n        return True\n    return False\n";
    let old = "    if val in (\"yes\", \"on\", 2):";
    assert_eq!(
        class_at(unguarded, 3, old, &body)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

const PLAIN: &str = "def to_bool(val):\n    if val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";

#[test]
fn an_added_member_needs_a_case_that_passes_it() -> Result<(), String> {
    let old = "    if val in (True, \"yes\"):";
    let missed = truthy_cases("True, \"yes\", \"off\"");
    let finding = finding_at(PLAIN, 2, old, &missed)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), vec!["val == \"on\"".to_string()]);
    let reached = truthy_cases("\"yes\", \"on\"");
    assert_eq!(class_at(PLAIN, 2, old, &reached)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_changed_member_needs_a_case_for_one_side() -> Result<(), String> {
    let old = "    if val in (True, \"yes\", \"y\"):";
    // Neither the removed `"y"` nor the added `"on"` is passed.
    let neither = truthy_cases("True, \"yes\"");
    let finding = finding_at(PLAIN, 2, old, &neither)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    // Either one gets another result from the edit (#21441).
    for passed in ["\"yes\", \"y\"", "\"yes\", \"on\"", "\"y\", \"on\""] {
        let class = class_at(PLAIN, 2, old, &truthy_cases(passed))?;
        assert_eq!(class, ExposureClass::Exposed, "{passed}");
    }
    // Two members changed at once are two edits: each needs its own case.
    let two = "    if val in (True, \"n\", \"y\"):";
    let half = truthy_cases("\"yes\", \"n\"");
    let finding = finding_at(PLAIN, 2, two, &half)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    Ok(())
}

#[test]
fn not_in_list_and_set_displays_read_the_same_way() -> Result<(), String> {
    for (new, old) in [
        (
            "    if val not in [\"yes\", \"on\"]:",
            "    if val not in [\"yes\", \"y\", \"on\"]:",
        ),
        (
            "    if val in {\"yes\", \"on\"}:",
            "    if val in {\"yes\", \"y\", \"on\"}:",
        ),
    ] {
        let owner = format!("def to_bool(val):\n{new}\n        return True\n    return False\n");
        let missed = truthy_cases("\"yes\", \"no\"");
        let finding = finding_at(&owner, 2, old, &missed)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{new}");
        assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
        let reached = truthy_cases("\"yes\", \"y\"");
        assert_eq!(
            class_at(&owner, 2, old, &reached)?,
            ExposureClass::Exposed,
            "{new}"
        );
    }
    Ok(())
}

#[test]
fn a_member_an_equal_bool_still_holds_is_not_hit_by_its_alias() -> Result<(), String> {
    // Removing `"y"` and `1` while `True` stays: a case passing `1` still
    // takes the branch (`1 == True`), so it does not discriminate the edit.
    let owner = "def to_bool(val):\n    if val in (True, \"yes\"):\n        return True\n    return False\n";
    let old = "    if val in (True, \"yes\", \"y\", 1):";
    let aliased = truthy_cases("\"yes\", 1");
    let finding = finding_at(owner, 2, old, &aliased)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    let reached = truthy_cases("\"yes\", \"y\", 1");
    assert_eq!(class_at(owner, 2, old, &reached)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_subject_that_is_not_a_parameter_keeps_the_existing_verdict() -> Result<(), String> {
    let owner = "MODE = \"yes\"\n\n\ndef to_bool(val):\n    if MODE in (\"yes\", \"on\"):\n        return val\n    return None\n";
    let old = "    if MODE in (\"yes\", \"y\", \"on\"):";
    let body = "def test_truthy():\n    assert to_bool(3) == 3\n";
    assert_eq!(class_at(owner, 5, old, body)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_non_literal_display_keeps_the_existing_verdict() -> Result<(), String> {
    let owner = "TRUTHY = (\"yes\", \"on\")\n\n\ndef to_bool(val):\n    if val in TRUTHY + (\"t\",):\n        return True\n    return False\n";
    let old = "    if val in TRUTHY + (\"t\", \"y\"):";
    let body = truthy_cases("\"yes\", \"t\"");
    assert_eq!(class_at(owner, 5, old, &body)?, ExposureClass::Exposed);
    Ok(())
}

#[test]
fn a_whole_collection_replacement_keeps_the_existing_verdict() -> Result<(), String> {
    let old = "    if val in (\"y\", \"n\"):";
    let body = truthy_cases("True, \"yes\"");
    assert_eq!(class_at(PLAIN, 2, old, &body)?, ExposureClass::Exposed);
    Ok(())
}

/// `owner` reads `weakly_exposed` naming `discriminator` when the rows pass
/// only `missed`, and `exposed` once `hit` passes the altered member.
fn pins_member(
    owner: &str,
    line: usize,
    old: &str,
    (missed, hit): (&str, &str),
    discriminator: &str,
) -> Result<(), String> {
    let finding = finding_at(owner, line, old, &truthy_cases(missed))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{owner}");
    assert_eq!(
        discriminators(&finding),
        vec![discriminator.to_string()],
        "{owner}"
    );
    assert_eq!(
        class_at(owner, line, old, &truthy_cases(hit))?,
        ExposureClass::Exposed,
        "{owner}"
    );
    Ok(())
}

const CASES: (&str, &str) = ("\"yes\", \"on\"", "\"yes\", \"y\"");

#[test]
fn a_compound_or_wrapped_condition_reads_the_same_way() -> Result<(), String> {
    for (new, old) in [
        (
            "    if val in (True, \"yes\", \"on\") and flag:",
            "    if val in (True, \"yes\", \"y\", \"on\") and flag:",
        ),
        (
            "    if flag or val in (True, \"yes\", \"on\"):",
            "    if flag or val in (True, \"yes\", \"y\", \"on\"):",
        ),
        (
            "    if (val in (True, \"yes\", \"on\")):",
            "    if (val in (True, \"yes\", \"y\", \"on\")):",
        ),
    ] {
        let owner = format!(
            "def to_bool(val, flag=False):\n{new}\n        return True\n    return False\n"
        );
        pins_member(&owner, 2, old, CASES, "val == \"y\"")?;
    }
    // `flag` defaults to True here, so `and flag` holds for every row.
    let owner = "def to_bool(val, flag=True):\n    if val in (True, \"yes\", \"on\") and flag:\n        return True\n    return False\n";
    pins_member(
        owner,
        2,
        "    if val in (True, \"yes\", \"y\", \"on\") and flag:",
        CASES,
        "val == \"y\"",
    )
}

#[test]
fn a_negated_membership_reads_the_same_way() -> Result<(), String> {
    let owner = "def to_bool(val):\n    if not val in (True, \"yes\", \"on\"):\n        return False\n    return True\n";
    pins_member(
        owner,
        2,
        "    if not val in (True, \"yes\", \"y\", \"on\"):",
        CASES,
        "val == \"y\"",
    )
}

#[test]
fn a_returned_or_assigned_membership_reads_the_same_way() -> Result<(), String> {
    let returned = "def to_bool(val):\n    return val in (True, \"yes\", \"on\")\n";
    pins_member(
        returned,
        2,
        "    return val in (True, \"yes\", \"y\", \"on\")",
        CASES,
        "val == \"y\"",
    )?;
    let assigned = "def to_bool(val):\n    ok = val in (True, \"yes\", \"on\")\n    return ok\n";
    pins_member(
        assigned,
        2,
        "    ok = val in (True, \"yes\", \"y\", \"on\")",
        CASES,
        "val == \"y\"",
    )
}

#[test]
fn a_one_line_if_and_an_elif_read_the_same_way() -> Result<(), String> {
    let one_line =
        "def to_bool(val):\n    if val in (True, \"yes\", \"on\"): return True\n    return False\n";
    pins_member(
        one_line,
        2,
        "    if val in (True, \"yes\", \"y\", \"on\"): return True",
        CASES,
        "val == \"y\"",
    )?;
    let elif = "def to_bool(val):\n    if val is None:\n        return False\n    elif val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";
    pins_member(
        elif,
        4,
        "    elif val in (True, \"yes\", \"y\", \"on\"):",
        CASES,
        "val == \"y\"",
    )
}

#[test]
fn a_transformed_subject_places_only_strings_it_leaves_unchanged() -> Result<(), String> {
    for (subject, discriminator) in [
        ("val.lower()", "val.lower() == \"y\""),
        ("val.casefold()", "val.casefold() == \"y\""),
        ("val.strip()", "val.strip() == \"y\""),
        ("str(val)", "str(val) == \"y\""),
    ] {
        let owner = format!(
            "def to_bool(val):\n    if {subject} in (\"yes\", \"on\"):\n        return True\n    return False\n"
        );
        let old = format!("    if {subject} in (\"yes\", \"y\", \"on\"):");
        pins_member(&owner, 2, &old, CASES, discriminator)?;
    }
    // A row equal to the removed member that the transform changes never
    // compares as that member (`"Y".lower()` is `"y"`), and a non-string row
    // is never placed under a transforming subject (`str(1)` is `"1"`).
    for (subject, member) in [
        ("val.lower()", "\"Y\""),
        ("val.strip()", "\" y\""),
        ("str(val)", "1"),
    ] {
        let owner = format!(
            "def to_bool(val):\n    if {subject} in (\"yes\", \"on\"):\n        return True\n    return False\n"
        );
        let old = format!("    if {subject} in (\"yes\", {member}, \"on\"):");
        let body = truthy_cases(&format!("\"yes\", {member}"));
        assert_eq!(
            class_at(&owner, 2, &old, &body)?,
            ExposureClass::WeaklyExposed,
            "{subject}"
        );
    }
    Ok(())
}

#[test]
fn a_member_line_inside_a_multi_line_display_reads_the_same_way() -> Result<(), String> {
    let owner = "def to_bool(val):\n    if val in (\n        True,\n        \"yes\",\n        \"on\",\n    ):\n        return True\n    return False\n";
    pins_member(owner, 4, "        \"yes\", \"y\",", CASES, "val == \"y\"")?;
    // A changed member line in the middle of the display.
    pins_member(
        owner,
        4,
        "        \"y\",",
        ("\"on\", True", "\"y\", True"),
        "val == \"y\"",
    )
}

#[test]
fn an_unmodelled_rebinding_withholds_credit_even_when_a_row_passes_the_member() -> Result<(), String>
{
    let owner = "def to_bool(val):\n    val = normalize(val)\n    if val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";
    let old = "    if val in (True, \"yes\", \"y\", \"on\"):";
    for cases in [CASES.0, CASES.1] {
        let finding = finding_at(owner, 3, old, &truthy_cases(cases))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{cases}");
        assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    }
    Ok(())
}

#[test]
fn a_line_that_also_changes_outside_the_display_withholds_credit() -> Result<(), String> {
    // A second edit on the line: even a row that passes the removed member
    // does not establish that the whole edit is observed.
    for (new, old) in [
        (
            "    if val in (True, \"yes\", \"on\") and flag:",
            "    if val in (True, \"yes\", \"y\", \"on\") or flag:",
        ),
        (
            "    if not val in (True, \"yes\", \"on\"):",
            "    if val in (True, \"yes\", \"y\", \"on\"):",
        ),
        (
            "    if (val in (True, \"yes\", \"on\")) and flag:",
            "    if val in (True, \"yes\", \"y\", \"on\") and flag:",
        ),
        (
            "    if val in (True, \"yes\", \"on\"): return False",
            "    if val in (True, \"yes\", \"y\", \"on\"): return True",
        ),
    ] {
        let body = if new.ends_with(':') {
            "        return True\n    return False\n"
        } else {
            "    return False\n"
        };
        let owner = format!("def to_bool(val, flag=True):\n{new}\n{body}");
        for cases in [CASES.0, CASES.1] {
            let finding = finding_at(&owner, 2, old, &truthy_cases(cases))?;
            assert_eq!(
                finding.class,
                ExposureClass::WeaklyExposed,
                "{new} / {cases}"
            );
            assert_eq!(
                discriminators(&finding),
                vec!["val == \"y\"".to_string()],
                "{new}"
            );
        }
    }
    Ok(())
}

#[test]
fn an_unreadable_member_withholds_credit() -> Result<(), String> {
    let owner = "def to_bool(val):\n    if val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";
    // Removing an escaped string: static evidence does not read `"\t"`.
    let escaped = "    if val in (True, \"yes\", \"\\t\", \"on\"):";
    for cases in [CASES.0, "\"yes\", \"\\t\""] {
        assert_eq!(
            class_at(owner, 2, escaped, &truthy_cases(cases))?,
            ExposureClass::WeaklyExposed,
            "{cases}"
        );
    }
    // Adding a name: no readable member to name, still no credit.
    let named = "EXTRA = \"y\"\n\n\ndef to_bool(val):\n    if val in (True, \"yes\", \"on\", EXTRA):\n        return True\n    return False\n";
    let finding = finding_at(
        named,
        5,
        "    if val in (True, \"yes\", \"on\"):",
        &truthy_cases(CASES.1),
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert!(discriminators(&finding).is_empty(), "{finding:?}");
    Ok(())
}

#[test]
fn a_member_line_whose_old_side_cannot_be_paired_withholds_credit() -> Result<(), String> {
    // The old line also closed the display, so the restored old source does
    // not parse; the changed line still only edits literal members.
    let owner = "def to_bool(val):\n    if val in (\n        True,\n        \"yes\",\n        \"on\",\n    ):\n        return True\n    return False\n";
    for cases in [CASES.0, CASES.1] {
        let finding = finding_at(owner, 4, "        \"yes\", \"y\",)", &truthy_cases(cases))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{cases}");
        assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    }
    Ok(())
}

#[test]
fn a_walrus_or_while_body_rebinding_withholds_credit_even_when_a_row_passes_the_member()
-> Result<(), String> {
    // A walrus on the comparison line rebinds the subject before `in` reads
    // it, and a `while` comparison re-reads it after its body rebinds it.
    let walrus = "def to_bool(val):\n    if (val := normalize(val)) and val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";
    let walrus_old = "    if (val := normalize(val)) and val in (True, \"yes\", \"y\", \"on\"):";
    let looped = "def to_bool(val):\n    while val in (True, \"yes\", \"on\"):\n        val = normalize(val)\n    return False\n";
    let looped_old = "    while val in (True, \"yes\", \"y\", \"on\"):";
    let chained =
        "def to_bool(val):\n    val = normalize(val); return val in (True, \"yes\", \"on\")\n";
    let chained_old = "    val = normalize(val); return val in (True, \"yes\", \"y\", \"on\")";
    for (owner, old) in [
        (walrus, walrus_old),
        (looped, looped_old),
        (chained, chained_old),
    ] {
        let finding = finding_at(owner, 2, old, &truthy_cases(CASES.1))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{owner}");
        assert_eq!(discriminators(&finding), vec!["val == \"y\"".to_string()]);
    }
    // Control: a plain self-assignment binds only after `in` has read the
    // call input, so a row passing the removed member keeps the credit.
    let assigned = "def to_bool(val):\n    val = val in (True, \"yes\", \"on\")\n    return val\n";
    let assigned_old = "    val = val in (True, \"yes\", \"y\", \"on\")";
    assert_eq!(
        class_at(assigned, 2, assigned_old, &truthy_cases(CASES.1))?,
        ExposureClass::Exposed
    );
    // Control: the same `while` without a body rebinding keeps the credit.
    let plain = "def to_bool(val):\n    while val in (True, \"yes\", \"on\"):\n        return True\n    return False\n";
    assert_eq!(
        class_at(plain, 2, looped_old, &truthy_cases(CASES.1))?,
        ExposureClass::Exposed
    );
    Ok(())
}

/// #17643: the python-dotenv shape, a subject read once from the environment.
const ENV_OWNER: &str = "import os\n\n\ndef disabled():\n    value = os.environ.get(\"PKG_DISABLED\", \"\")\n    return value.casefold() in {\"1\", \"true\"}\n";
const ENV_OLD: &str = "    return value.casefold() in {\"1\", \"true\", \"y\"}";

fn env_tests(flag_values: &str) -> String {
    format!(
        "import os\nfrom src.conv import disabled\n\n\n@pytest.mark.parametrize(\"flag\", [{flag_values}])\ndef test_disabled(flag, monkeypatch):\n    monkeypatch.setenv(\"PKG_DISABLED\", flag)\n    assert disabled() is True\n"
    )
}

#[test]
fn an_environment_read_subject_withholds_credit() -> Result<(), String> {
    let finding = finding_at(ENV_OWNER, 6, ENV_OLD, &env_tests("\"1\", \"true\""))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        discriminators(&finding),
        vec!["value.casefold() == \"y\"".to_string()]
    );
    // `os.getenv`, a subscript read, a method chain on the read and a
    // trailing comment engage the same way.
    for read in [
        "os.getenv(\"PKG_DISABLED\", \"\")",
        "os.environ[\"PKG_DISABLED\"]",
        "os.getenv(\"PKG_DISABLED\", \"\").strip()",
        "os.environ.get(\"PKG_DISABLED\", \"\")  # one flag",
    ] {
        let owner = ENV_OWNER.replace("os.environ.get(\"PKG_DISABLED\", \"\")", read);
        assert_eq!(
            class_at(&owner, 6, ENV_OLD, &env_tests("\"1\", \"true\""))?,
            ExposureClass::WeaklyExposed,
            "{read}"
        );
    }
    // An annotated binding reads the same value (CodeRabbit on #17702).
    let annotated = ENV_OWNER.replace("    value = os.environ", "    value: str = os.environ");
    assert_eq!(
        class_at(&annotated, 6, ENV_OLD, &env_tests("\"1\", \"true\""))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn the_advised_environment_case_clears_the_gap() -> Result<(), String> {
    // #17706: a case that sets the removed member may place it, so the rule
    // no longer names it and the other rules' verdict stands. `casefold()`
    // admits the upper-case spelling.
    for flag in ["\"y\"", "\"Y\""] {
        assert_eq!(
            class_at(ENV_OWNER, 6, ENV_OLD, &env_tests(&format!("\"1\", {flag}")))?,
            ExposureClass::Exposed,
            "{flag}"
        );
    }
    // A test that sets nothing uses the read's own default.
    let default = ENV_OWNER.replace("\"PKG_DISABLED\", \"\"", "\"PKG_DISABLED\", \"y\"");
    let unset =
        "from src.conv import disabled\n\n\ndef test_default():\n    assert disabled() is True\n";
    assert_eq!(
        class_at(&default, 6, ENV_OLD, unset)?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_at(ENV_OWNER, 6, ENV_OLD, unset)?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn an_environment_patched_in_the_test_body_still_names_the_member() -> Result<(), String> {
    // `mock.patch.dict` in the body is readable text, so nothing hides `"y"`.
    let tests = "import os\nfrom unittest import mock\n\nfrom src.conv import disabled\n\n\ndef test_disabled():\n    with mock.patch.dict(os.environ, {\"PKG_DISABLED\": \"1\"}, clear=True):\n        assert disabled() is True\n";
    let finding = finding_at(ENV_OWNER, 6, ENV_OLD, tests)?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        discriminators(&finding),
        vec!["value.casefold() == \"y\"".to_string()]
    );
    Ok(())
}

#[test]
fn an_environment_value_set_outside_the_test_body_names_no_member() -> Result<(), String> {
    // Each of these already runs the owner with the removed `"y"`, from text
    // the test body does not show: no case is advised.
    let body = "    assert disabled() is True\n";
    for (name, tests) in [
        (
            "a named case table",
            format!(
                "CASES = [\"1\", \"y\"]\n\n\n@pytest.mark.parametrize(\"flag\", CASES)\ndef test_disabled(flag, monkeypatch):\n    monkeypatch.setenv(\"PKG_DISABLED\", flag)\n{body}"
            ),
        ),
        (
            "a patch decorator",
            format!(
                "@mock.patch.dict(os.environ, {{\"PKG_DISABLED\": \"y\"}})\ndef test_disabled():\n{body}"
            ),
        ),
        (
            "an autouse fixture",
            format!(
                "@pytest.fixture(autouse=True)\ndef flag(monkeypatch):\n    monkeypatch.setenv(\"PKG_DISABLED\", \"y\")\n\n\ndef test_disabled():\n{body}"
            ),
        ),
        (
            "a fixture named by a mark",
            format!("@pytest.mark.usefixtures(\"disabled_flag\")\ndef test_disabled():\n{body}"),
        ),
        (
            "a fixture with no attached definition",
            format!("def test_disabled(disabled_flag):\n{body}"),
        ),
    ] {
        let tests = format!(
            "import os\nfrom unittest import mock\n\nimport pytest\nfrom src.conv import disabled\n\n\n{tests}"
        );
        let finding = finding_at(ENV_OWNER, 6, ENV_OLD, &tests)?;
        assert_ne!(finding.class, ExposureClass::Exposed, "{name}");
        assert!(
            discriminators(&finding)
                .iter()
                .all(|value| !value.contains("\"y\"")),
            "{name}: {finding:?}"
        );
    }
    Ok(())
}

#[test]
fn an_environment_value_from_unread_text_names_no_member() -> Result<(), String> {
    // The table, the constant or the computed value may already be `"y"`:
    // credit is withheld and no case is advised.
    for value in [
        "FLAGS[0]",
        "FLAG",
        "settings.FLAG",
        "chr(121)",
        "\"\" + \"\"",
        "make_flag()",
    ] {
        let tests = format!(
            "from src.conv import disabled\nfrom tests.support import FLAG, FLAGS, make_flag, settings\n\n\ndef test_disabled(monkeypatch):\n    monkeypatch.setenv(\"PKG_DISABLED\", {value})\n    assert disabled() is True\n"
        );
        let finding = finding_at(ENV_OWNER, 6, ENV_OLD, &tests)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{value}");
        assert!(
            discriminators(&finding)
                .iter()
                .all(|named| !named.starts_with("value.casefold()")),
            "{value}: {:?}",
            discriminators(&finding)
        );
    }
    Ok(())
}

#[test]
fn a_local_from_another_source_keeps_the_existing_verdict() -> Result<(), String> {
    // Not an environment read: the rule does not engage, so the verdict is
    // whatever the other rules give (today `exposed` through the owner name).
    let other = ENV_OWNER.replace(
        "os.environ.get(\"PKG_DISABLED\", \"\")",
        "load_flag(\"PKG_DISABLED\")",
    );
    let finding = finding_at(&other, 6, ENV_OLD, &env_tests("\"1\", \"true\""))?;
    assert!(
        discriminators(&finding)
            .iter()
            .all(|value| !value.starts_with("value.casefold()")),
        "{:?}",
        discriminators(&finding)
    );
    // A right-hand side that can select a value other than the environment
    // read (#17682 review): a test passing `supplied` directly checks the
    // edit, so the rule must not engage and claim no input reaches it.
    for selecting in [
        "os.getenv(\"PKG_DISABLED\") if from_env else supplied",
        "os.getenv(\"PKG_DISABLED\") or supplied",
        "os.environ.get(\"PKG_DISABLED\", \"\") + supplied",
        "os.getenv(\"A\"), os.getenv(\"B\")",
    ] {
        let owner = ENV_OWNER.replace("os.environ.get(\"PKG_DISABLED\", \"\")", selecting);
        let finding = finding_at(&owner, 6, ENV_OLD, &env_tests("\"1\", \"true\""))?;
        assert!(
            discriminators(&finding)
                .iter()
                .all(|value| !value.starts_with("value.casefold()")),
            "{selecting}: {:?}",
            discriminators(&finding)
        );
    }
    // An environment read bound twice is not one environment value.
    let rebound = ENV_OWNER.replace(
        "    value = os.environ.get(\"PKG_DISABLED\", \"\")\n",
        "    value = os.environ.get(\"PKG_DISABLED\", \"\")\n    value = value or \"0\"\n",
    );
    let rebound_finding = finding_at(&rebound, 7, ENV_OLD, &env_tests("\"1\", \"true\""))?;
    assert!(
        discriminators(&rebound_finding)
            .iter()
            .all(|value| !value.starts_with("value.casefold()"))
    );
    Ok(())
}

/// #17686: a membership subject that is an attribute of a parameter.
const ATTR_OWNER: &str = "class Response:\n    def __init__(self, status):\n        self.status_code = status\n\n\ndef cacheable(response):\n    return response.status_code in (200, 500)\n";
const ATTR_OLD: &str = "    return response.status_code in (200, 500, 404)";

fn attr_tests(status: &str) -> String {
    format!(
        "from src.conv import Response, cacheable\n\n\ndef test_cacheable():\n    assert cacheable(Response({status})) is True\n"
    )
}

#[test]
fn a_parameter_attribute_subject_withholds_credit() -> Result<(), String> {
    let finding = finding_at(ATTR_OWNER, 7, ATTR_OLD, &attr_tests("200"))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        discriminators(&finding),
        vec!["response.status_code == 404".to_string()]
    );
    // The advised case clears the gap (#17706): the object may carry the
    // removed member, so the other rules' verdict stands.
    assert_eq!(
        class_at(ATTR_OWNER, 7, ATTR_OLD, &attr_tests("404"))?,
        ExposureClass::Exposed
    );
    // `not in` engages the same way.
    let negated = ATTR_OWNER.replace(" in (200, 500)", " not in (200, 500)");
    assert_eq!(
        class_at(
            &negated,
            7,
            &ATTR_OLD.replace(" in (", " not in ("),
            &attr_tests("200").replace("is True", "is False")
        )?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_self_or_nested_attribute_subject_keeps_the_existing_verdict() -> Result<(), String> {
    // `self.attr` and `p.a.b` do not engage: no attribute discriminator.
    for (owner, old) in [
        (
            "class View:\n    def cacheable(self):\n        return self.status_code in (200, 500)\n",
            "        return self.status_code in (200, 500, 404)",
        ),
        (
            "def cacheable(response):\n    return response.meta.status_code in (200, 500)\n",
            "    return response.meta.status_code in (200, 500, 404)",
        ),
    ] {
        let line = owner.lines().count();
        let finding = finding_at(owner, line, old, &attr_tests("200"))?;
        assert!(
            discriminators(&finding)
                .iter()
                .all(|value| !value.contains("status_code ==")),
            "{owner}: {:?}",
            discriminators(&finding)
        );
    }
    Ok(())
}

#[test]
fn an_object_the_rule_cannot_read_names_no_member() -> Result<(), String> {
    // The object's class, its default or its builder may already supply 404:
    // credit is withheld and no case is advised.
    let default = ATTR_OWNER.replace("self, status)", "self, status=404)");
    let test = |object: &str| {
        format!(
            "from src.conv import Response, cacheable\nfrom tests.support import Reply, reply\n\n\ndef test_cacheable():\n    assert cacheable({object}) is True\n"
        )
    };
    for (owner, object) in [
        (ATTR_OWNER, "Reply(200)"),
        (ATTR_OWNER, "reply"),
        (ATTR_OWNER, "Response(HTTPStatus.NOT_FOUND)"),
        (ATTR_OWNER, "Response(400 + 4)"),
        (default.as_str(), "Response()"),
    ] {
        let finding = finding_at(owner, 7, ATTR_OLD, &test(object))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{object}");
        assert!(
            discriminators(&finding)
                .iter()
                .all(|value| !value.contains("status_code ==")),
            "{object}: {:?}",
            discriminators(&finding)
        );
    }
    // A method call spells the request method its object carries.
    let view = "def allowed(request):\n    return request.method in (\"POST\", \"PUT\")\n";
    let old = "    return request.method in (\"POST\", \"PUT\", \"GET\")";
    let tests = "from django.test import RequestFactory\nfrom src.conv import allowed\n\n\ndef test_allowed():\n    assert allowed(RequestFactory().get(\"/\")) is True\n";
    assert_eq!(class_at(view, 2, old, tests)?, ExposureClass::Exposed);
    Ok(())
}

/// #18094: the humanize `ordinal` shape, a computed left operand.
const ORDINAL: &str = "def ordinal(value):\n    if value % 100 in (11, 12, 13):\n        return f\"{value}th\"\n    return str(value)\n";
const ORDINAL_OLD: &str = "    if value % 100 in (11, 12):";

fn ordinal_tests(inputs: &[&str]) -> String {
    let asserts: String = inputs
        .iter()
        .map(|input| format!("    assert ordinal({input}) == \"x\"\n"))
        .collect();
    format!("from src.conv import ordinal\n\n\ndef test_ordinal():\n{asserts}")
}

#[test]
fn a_computed_operand_no_input_reaches_does_not_credit() -> Result<(), String> {
    let finding = finding_at(ORDINAL, 2, ORDINAL_OLD, &ordinal_tests(&["1", "22", "11"]))?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed);
    assert_eq!(
        discriminators(&finding),
        vec!["value%100 == 13".to_string()]
    );
    // A test input that evaluates to the added member credits the edit,
    // directly or through the modulus.
    for input in ["13", "113", "-87"] {
        assert_eq!(
            class_at(ORDINAL, 2, ORDINAL_OLD, &ordinal_tests(&["1", input]))?,
            ExposureClass::Exposed,
            "{input}"
        );
    }
    // 12 is a kept member: passing it does not discriminate the edit.
    assert_eq!(
        class_at(ORDINAL, 2, ORDINAL_OLD, &ordinal_tests(&["12", "112"]))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_computed_operand_evaluates_with_python_floor_semantics() -> Result<(), String> {
    // Python: -13 % 100 == 87 (not -13), and -113 // 100 == -2.
    let negative = ordinal_tests(&["-13"]);
    assert_eq!(
        class_at(ORDINAL, 2, ORDINAL_OLD, &negative)?,
        ExposureClass::WeaklyExposed
    );
    let floor = "def band(value):\n    if value // 100 in (-2, 5):\n        return True\n    return False\n";
    let floor_old = "    if value // 100 in (5,):";
    let body = |input: &str| {
        format!(
            "from src.conv import band\n\n\ndef test_band():\n    assert band({input}) is True\n"
        )
    };
    assert_eq!(
        class_at(floor, 2, floor_old, &body("-113"))?,
        ExposureClass::Exposed
    );
    // Truncating division would also give -1 for -113; -200 is exactly -2.
    assert_eq!(
        class_at(floor, 2, floor_old, &body("-200"))?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_at(floor, 2, floor_old, &body("-99"))?,
        ExposureClass::WeaklyExposed
    );
    assert_eq!(
        class_at(floor, 2, floor_old, &body("-199"))?,
        ExposureClass::Exposed
    );
    Ok(())
}

#[test]
fn simple_integer_arithmetic_subjects_evaluate_through_the_expression() -> Result<(), String> {
    for (expr, hit, miss) in [
        ("value + 1", "12", "13"),
        ("value - 1", "14", "12"),
        ("value * 2 + 1", "6", "7"),
        ("abs(value)", "-13", "-12"),
        ("-value", "-13", "13"),
    ] {
        let owner = format!(
            "def f(value):\n    if {expr} in (11, 12, 13):\n        return True\n    return False\n"
        );
        let old = format!("    if {expr} in (11, 12):");
        let body = |input: &str| {
            format!("from src.conv import f\n\n\ndef test_f():\n    assert f({input}) is True\n")
        };
        assert_eq!(
            class_at(&owner, 2, &old, &body(hit))?,
            ExposureClass::Exposed,
            "{expr}"
        );
        assert_eq!(
            class_at(&owner, 2, &old, &body(miss))?,
            ExposureClass::WeaklyExposed,
            "{expr}"
        );
    }
    Ok(())
}

#[test]
fn an_unevaluable_computed_operand_withholds_credit() -> Result<(), String> {
    // Even a row passing the added member's own value is not credited when
    // the expression is not integer arithmetic, divides by zero, reads a
    // constant name, or the parameter is rebound by something other than
    // integer arithmetic of itself before the comparison.
    for (setup, expr) in [
        ("", "len(value)"),
        ("", "value ** 2"),
        ("", "value % 0"),
        ("", "value % MOD"),
        ("", "value / 100"),
        ("    value = round(value)\n", "value % 100"),
    ] {
        let owner = format!(
            "def f(value):\n{setup}    if {expr} in (11, 12, 13):\n        return True\n    return False\n"
        );
        let line = 2 + setup.lines().count();
        let old = format!("    if {expr} in (11, 12):");
        let body = "from src.conv import f\n\n\ndef test_f():\n    assert f(13) is True\n    assert f(11) is True\n";
        let finding = finding_at(&owner, line, &old, body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{expr}");
        assert_eq!(
            discriminators(&finding),
            vec![format!("{} == 13", expr.replace(' ', ""))]
        );
    }
    Ok(())
}

/// `ordinal` with `setup` before the comparison, and the changed line number.
fn rebound_ordinal(setup: &str) -> (String, usize) {
    (
        ORDINAL.replacen("(value):\n", &format!("(value):\n{setup}"), 1),
        2 + setup.lines().count(),
    )
}

#[test]
fn integer_arithmetic_of_the_parameter_before_the_comparison_is_evaluated() -> Result<(), String> {
    // #20617 (inflection `ordinal`): `number = abs(int(number))`.
    for (setup, hits, misses) in [
        ("    value = abs(int(value))\n", ["13", "-113"], ["11", "3"]),
        ("    value = int(value)\n", ["13", "113"], ["-13", "12"]),
        (
            "    value = int(value)\n    value = value + 1\n",
            ["12", "112"],
            ["13", "11"],
        ),
        (
            "    \"\"\"Suffix.\"\"\"\n    value = -value  # sign\n",
            ["-13", "87"],
            ["13", "-12"],
        ),
    ] {
        let (owner, line) = rebound_ordinal(setup);
        for hit in hits {
            assert_eq!(
                class_at(&owner, line, ORDINAL_OLD, &ordinal_tests(&["1", hit]))?,
                ExposureClass::Exposed,
                "{setup}{hit}"
            );
        }
        let finding = finding_at(&owner, line, ORDINAL_OLD, &ordinal_tests(&misses))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{setup}");
        let text = finding_text(&finding);
        assert!(
            !text.contains("does not model") && !text.contains("will keep reporting"),
            "a readable rebinding needs no caveat: {text}"
        );
    }
    // A bare parameter compared after the rebinding is read the same way.
    let owner = "def f(value):\n    value = abs(value)\n    if value in (11, 12, 13):\n        return True\n    return False\n";
    let old = "    if value in (11, 12):";
    let body = |input: &str| {
        format!("from src.conv import f\n\n\ndef test_f():\n    assert f({input}) is True\n")
    };
    assert_eq!(
        class_at(owner, 3, old, &body("-13"))?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_at(owner, 3, old, &body("-12"))?,
        ExposureClass::WeaklyExposed
    );
    Ok(())
}

#[test]
fn a_rebinding_no_input_can_be_followed_through_says_the_test_will_not_be_read()
-> Result<(), String> {
    // #20617: the advice for these cannot be met, so it names the test run as
    // the check. 13 is the added member itself and must not credit.
    for setup in [
        // Runs on some calls only.
        "    if value > 50:\n        value = abs(value)\n",
        "    try:\n        value = int(value)\n    except ValueError:\n        pass\n",
        // Reads another name, or is not integer arithmetic.
        "    value = value + OFFSET\n",
        "    value = round(value)\n",
        "    value += 0\n",
        "    value = other = int(value)\n",
        "    value, rest = divmod(value, 1)\n",
        // Two statements on the line.
        "    value = int(value); value = 7\n",
        // Runs again for each pass of a loop.
        "    for _ in range(2):\n        value = abs(value)\n",
    ] {
        let (owner, line) = rebound_ordinal(setup);
        let finding = finding_at(&owner, line, ORDINAL_OLD, &ordinal_tests(&["13"]))?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{setup}");
        assert_eq!(
            discriminators(&finding),
            vec!["value%100 == 13".to_string()],
            "{setup}"
        );
        let text = finding_text(&finding);
        assert!(
            text.contains(
                "ripr will keep reporting this change after that test is added, so confirm it by running the test against the old and the new code"
            ),
            "{setup}: {text}"
        );
    }
    Ok(())
}

/// The whole finding as text, to read the reason wording.
fn finding_text(finding: &Finding) -> String {
    format!("{finding:?}")
}

#[test]
fn a_computed_operand_over_two_parameters_withholds_credit() -> Result<(), String> {
    // #18094 review: several parameters feed the operand, so no input is
    // placed on it; a row passing the added member's own value must not
    // credit the edit, and the altered member is named.
    for (expr, args) in [
        ("value % step", "13, 100"),
        ("(value + step) % 100", "13, 0"),
        ("(value + step) % 100", "6, 7"),
    ] {
        let owner = format!(
            "def f(value, step):\n    if {expr} in (11, 12, 13):\n        return True\n    return False\n"
        );
        let old = format!("    if {expr} in (11, 12):");
        let body =
            format!("from src.conv import f\n\n\ndef test_f():\n    assert f({args}) is True\n");
        let finding = finding_at(&owner, 2, &old, &body)?;
        assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{expr}");
        assert_eq!(
            discriminators(&finding),
            vec![format!("{} == 13", expr.replace(' ', ""))],
            "{expr}"
        );
    }
    Ok(())
}

#[test]
fn an_unevaluable_operand_reason_says_it_could_not_be_evaluated() -> Result<(), String> {
    for (expr, params) in [
        ("len(value)", "value"),
        ("value & 3", "value"),
        ("value ** 2", "value"),
        ("value / 2", "value"),
        ("round(value) % 10", "value"),
        ("value % MOD", "value"),
        ("(value + step) % 100", "value, step"),
    ] {
        let owner = format!(
            "def f({params}):\n    if {expr} in (11, 12, 13):\n        return True\n    return False\n"
        );
        let old = format!("    if {expr} in (11, 12):");
        let call = if params == "value" { "13" } else { "13, 0" };
        let body =
            format!("from src.conv import f\n\n\ndef test_f():\n    assert f({call}) is True\n");
        let finding = finding_at(&owner, 2, &old, &body)?;
        let text = finding_text(&finding);
        let compact = expr.replace(' ', "");
        assert!(
            text.contains(&format!(
                "ripr cannot evaluate `{compact}` for the tested inputs"
            )),
            "{expr}: {text}"
        );
        assert!(!text.contains("a value that evaluates to it"), "{expr}");
        assert!(text.contains(&format!("{compact} == 13")), "{expr}");
    }
    // An evaluable operand keeps the evaluated-input wording.
    let finding = finding_at(ORDINAL, 2, ORDINAL_OLD, &ordinal_tests(&["1", "22"]))?;
    assert!(
        finding_text(&finding).contains("a value that evaluates to it"),
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn a_float_input_places_only_an_exactly_representable_integer() -> Result<(), String> {
    let owner = "def f(value):\n    if value % 100 in (91, 92, 93):\n        return True\n    return False\n";
    let old = "    if value % 100 in (91, 92):";
    let body = |input: &str| {
        format!("from src.conv import f\n\n\ndef test_f():\n    assert f({input}) is True\n")
    };
    // 9007199254740993.0 is the double ...992 (92), not ...993 (93).
    assert_eq!(
        class_at(owner, 2, old, &body("9007199254740993.0"))?,
        ExposureClass::WeaklyExposed
    );
    // An exactly representable float at or below 2^53 still places.
    assert_eq!(
        class_at(owner, 2, old, &body("9007199254740893.0"))?,
        ExposureClass::Exposed
    );
    assert_eq!(
        class_at(owner, 2, old, &body("93.0"))?,
        ExposureClass::Exposed
    );
    // An integer spelling above 2^53 stays exact.
    assert_eq!(
        class_at(owner, 2, old, &body("9007199254740993"))?,
        ExposureClass::Exposed
    );
    Ok(())
}
