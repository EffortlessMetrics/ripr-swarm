#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! #21452: credit good tests whose bypassing input is not spelled inline at
//! the owner call.

use super::super::classify::classify_change_with_source;
use super::super::owners_tests::{extract_owners, extract_tests};
use crate::domain::{ExposureClass, Finding};
use std::path::Path;

const OWNER: &str =
    "def first(items):\n    for item in items:\n        return item\n    return 0\n";

fn require_finding(finding: Option<Finding>, context: &str) -> Result<Finding, String> {
    finding.ok_or_else(|| format!("expected a finding for {context}"))
}

fn classify(tests: &str, above: &str) -> Option<Finding> {
    classify_with_implicit_reach(tests, above, false)
}

fn classify_with_implicit_reach(tests: &str, above: &str, implicit_reach: bool) -> Option<Finding> {
    let source = format!("{above}{OWNER}");
    let file = Path::new("src/subject.py");
    let mut extracted = extract_tests(Path::new("tests/test_subject.py"), tests);
    if implicit_reach {
        for test in &mut extracted {
            test.constant_rebinding.implicit_reach = true;
        }
    }
    classify_change_with_source(
        file,
        source.lines().count(),
        "    return 0",
        Some("    return 7"),
        &extract_owners(file, &source),
        &extracted,
        Some(&source),
    )
}

#[test]
fn empty_collection_length_recognizes_list_comprehension() {
    assert_eq!(
        super::super::boundary::empty_collection_length("[x for x in []]"),
        Some(0)
    );
}

#[test]
fn parametrize_empty_and_nonempty_rows_credit_the_tail_return() -> Result<(), String> {
    let tests = "import pytest\nfrom src.subject import first\n\n@pytest.mark.parametrize(\"xs, want\", [([], 7), ([2], 2)])\ndef test_first(xs, want):\n    assert first(xs) == want\n";
    let finding = require_finding(classify(tests, ""), "parametrize mixed rows")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn parametrize_rows_that_all_enter_the_loop_stay_weakly_exposed() -> Result<(), String> {
    let tests = "import pytest\nfrom src.subject import first\n\n@pytest.mark.parametrize(\"xs, want\", [([3], 3), ([2], 2)])\ndef test_first(xs, want):\n    assert first(xs) == want\n";
    let finding = require_finding(classify(tests, ""), "all rows enter loop")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn parametrize_empty_row_mutated_before_the_call_stays_weakly_exposed() -> Result<(), String> {
    let tests = "import pytest\nfrom src.subject import first\n\n@pytest.mark.parametrize(\"xs, want\", [([], 7), ([2], 2)])\ndef test_first(xs, want):\n    xs.extend([1])\n    assert first(xs) == want\n";
    let finding = require_finding(classify(tests, ""), "mutated parametrize row")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_module_constant_empty_list_credits_the_tail_return() -> Result<(), String> {
    let tests = "from src.subject import first\n\nEMPTY = []\n\ndef test_first():\n    assert first(EMPTY) == 7\n";
    let finding = require_finding(classify(tests, ""), "module constant empty list")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_module_constant_empty_list_mutated_in_the_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "from src.subject import first\n\nEMPTY = []\n\ndef test_first():\n    EMPTY.append(1)\n    assert first(EMPTY) == 7\n";
    let finding = require_finding(classify(tests, ""), "module constant mutated before call")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_module_constant_empty_list_under_implicit_reach_stays_weakly_exposed() -> Result<(), String> {
    let tests = "from src.subject import first\n\nITEMS = []\n\ndef test_first():\n    assert first(ITEMS) == 7\n";
    let finding = require_finding(
        classify_with_implicit_reach(tests, "", true),
        "implicit reach on mutable module empty list",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn a_local_empty_list_credits_the_tail_return() -> Result<(), String> {
    let tests = "from src.subject import first\n\ndef test_first():\n    xs = []\n    assert first(xs) == 7\n";
    let finding = require_finding(classify(tests, ""), "local empty list")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn empty_collection_call_forms_credit_the_tail_return() -> Result<(), String> {
    let forms = [
        "assert first(set()) == 7",
        "assert first(list()) == 7",
        "assert first(range(0)) == 7",
        "assert first(iter([])) == 7",
        "assert first([x for x in []]) == 7",
    ];
    for body in forms {
        let tests = format!("from src.subject import first\n\ndef test_first():\n    {body}\n");
        let finding = require_finding(classify(&tests, ""), body)?;
        assert_eq!(finding.class, ExposureClass::Exposed, "{body}\n{finding:?}");
    }
    Ok(())
}

#[test]
fn range_parameter_zero_credits_the_tail_return() -> Result<(), String> {
    let owner = "def first(n):\n    for item in range(n):\n        return item\n    return 0\n";
    let source = owner;
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first(0) == 7\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            source.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, source),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(source),
        ),
        "range(n) with n=0",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn range_parameter_rebound_before_the_loop_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def first(n):\n    n = n + 5\n    for item in range(n):\n        return item\n    return 0\n";
    let source = owner;
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first(0) == 7\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            source.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, source),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(source),
        ),
        "range(n) after n is rebound",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_guard_with_unevaluable_helper_stays_weakly_exposed() -> Result<(), String> {
    let above = "def helper(x):\n    return True\n\n";
    let owner = "def pick(value):\n    match value:\n        case int() if helper(value):\n            return 1\n    return 0\n";
    let tests =
        "from src.subject import pick, helper\n\ndef test_pick():\n    assert pick(5) == 7\n";
    let source = format!("{above}{owner}");
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            source.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, &source),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(&source),
        ),
        "match guard calling helper",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn dict_values_empty_credits_the_tail_return() -> Result<(), String> {
    let owner = "def first(d):\n    for item in d.values():\n        return item\n    return 0\n";
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first({}) == 7\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "dict.values on {}",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_sequence_pattern_with_empty_parametrize_row_credits() -> Result<(), String> {
    let owner = "def pick(xs):\n    match xs:\n        case [first, *_]:\n            return first\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import pick\n\n@pytest.mark.parametrize(\"xs, want\", [([], 7), ([2], 2)])\ndef test_pick(xs, want):\n    assert pick(xs) == want\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match sequence parametrize",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_guard_with_literal_parametrize_row_credits() -> Result<(), String> {
    let owner = "def grade(score):\n    match score:\n        case x if x > 3:\n            return score\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import grade\n\n@pytest.mark.parametrize(\"score, want\", [(2, 7), (9, 9)])\ndef test_grade(score, want):\n    assert grade(score) == want\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match guarded case parametrize",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_mapping_extra_keys_take_the_leaving_case() -> Result<(), String> {
    let owner = "def read(mapping):\n    match mapping:\n        case {\"a\": 1}:\n            return 1\n    return 0\n";
    let tests = "from src.subject import read\n\ndef test_read():\n    assert read({\"a\": 1, \"b\": 2}) == 7\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match mapping with extra keys",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_mapping_missing_required_key_credits_the_tail_return() -> Result<(), String> {
    let owner = "def read(mapping):\n    match mapping:\n        case {\"a\": 1}:\n            return 1\n    return 0\n";
    let tests =
        "from src.subject import read\n\ndef test_read():\n    assert read({\"b\": 2}) == 7\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match mapping missing key",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "match mapping patterns are fail-open in #21452 ({finding:?})"
    );
    Ok(())
}

#[test]
fn match_mapping_pattern_with_empty_dict_row_credits() -> Result<(), String> {
    let owner = "def read(mapping):\n    match mapping:\n        case {\"a\": 1}:\n            return 1\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import read\n\n@pytest.mark.parametrize(\"d, want\", [({}, 7), ({\"a\": 1}, 1)])\ndef test_read(d, want):\n    assert read(d) == want\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match mapping parametrize",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "match mapping patterns are fail-open in #21452 ({finding:?})"
    );
    Ok(())
}

#[test]
fn owner_reassignment_to_empty_with_parametrize_row_credits() -> Result<(), String> {
    let owner = "def wrap(value):\n    value = []\n    for item in value:\n        return item\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import wrap\n\n@pytest.mark.parametrize(\"xs, want\", [([], 7), ([9], 9)])\ndef test_wrap(xs, want):\n    assert wrap(xs) == want\n";
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            owner.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "owner reassignment to empty list",
    )?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "parameter rebound before loop is not a plain unmentioned binding ({finding:?})"
    );
    Ok(())
}

#[test]
fn match_guard_foreign_name_on_literal_case_stays_weakly_exposed() -> Result<(), String> {
    let above = "limit = 10\n\n";
    let owner = "def pick(value):\n    match value:\n        case 1 if limit > 0:\n            return 1\n    return 0\n";
    let tests = "from src.subject import pick\n\ndef test_pick():\n    assert pick(1) == 7\n";
    let source = format!("{above}{owner}");
    let file = Path::new("src/subject.py");
    let finding = require_finding(
        classify_change_with_source(
            file,
            source.lines().count(),
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, &source),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(&source),
        ),
        "match guard names limit but subject is value",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_guard_string_literal_equality_does_not_false_credit() -> Result<(), String> {
    let owner = "def pick(value):\n    match value:\n        case value if value == \"a\":\n            return 1\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import pick\n\n@pytest.mark.parametrize(\"a, want\", [('x', 7)])\ndef test_pick(a, want):\n    assert pick(a) == want\n";
    let file = Path::new("src/subject.py");
    let changed_line = owner
        .lines()
        .position(|line| line.contains("return 1"))
        .ok_or_else(|| "expected return 1 line".to_string())?
        .saturating_add(1);
    let finding = require_finding(
        classify_change_with_source(
            file,
            changed_line,
            "            return 1",
            Some("            return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "match guard equality against string literal",
    )?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_guard_true_parametrize_row_credits_case_body_change() -> Result<(), String> {
    let owner = "def pick(value):\n    match value:\n        case value if value == \"a\":\n            return 1\n    return 0\n";
    let tests = "import pytest\nfrom src.subject import pick\n\n@pytest.mark.parametrize(\"a, want\", [('a', 7)])\ndef test_pick(a, want):\n    assert pick(a) == want\n";
    let file = Path::new("src/subject.py");
    let changed_line = owner
        .lines()
        .position(|line| line.contains("return 1"))
        .ok_or_else(|| "expected return 1 line".to_string())?
        .saturating_add(1);
    let finding = require_finding(
        classify_change_with_source(
            file,
            changed_line,
            "            return 1",
            Some("            return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "established match guard with matching parametrize row",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn unguarded_match_case_body_change_stays_exposed() -> Result<(), String> {
    let owner =
        "def pick(value):\n    match value:\n        case 1:\n            return 1\n    return 0\n";
    let tests = "from src.subject import pick\n\ndef test_pick():\n    assert pick(1) == 7\n";
    let file = Path::new("src/subject.py");
    let changed_line = owner
        .lines()
        .position(|line| line.contains("return 1"))
        .ok_or_else(|| "expected return 1 line".to_string())?
        .saturating_add(1);
    let finding = require_finding(
        classify_change_with_source(
            file,
            changed_line,
            "            return 1",
            Some("            return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        "unguarded leaving match case body",
    )?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

fn classify_owner_tail_return(owner: &str, tests: &str, context: &str) -> Result<Finding, String> {
    let file = Path::new("src/subject.py");
    let changed_line = owner
        .lines()
        .position(|line| line.trim() == "return 0")
        .ok_or_else(|| format!("expected tail return 0 in owner for {context}"))?
        .saturating_add(1);
    require_finding(
        classify_change_with_source(
            file,
            changed_line,
            "    return 0",
            Some("    return 7"),
            &extract_owners(file, owner),
            &extract_tests(Path::new("tests/test_subject.py"), tests),
            Some(owner),
        ),
        context,
    )
}

#[test]
fn local_list_filled_before_the_loop_stays_weakly_exposed() -> Result<(), String> {
    for fill in ["    items.append(x)\n", "    items += [x]\n"] {
        let owner = format!(
            "def first(x):\n    items = []\n{fill}    for item in items:\n        return item\n    return 0\n"
        );
        let tests =
            "from src.subject import first\n\ndef test_first():\n    assert first(7) == 7\n";
        let finding = classify_owner_tail_return(&owner, tests, "local list filled before loop")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{fill}{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn dict_filled_before_values_loop_stays_weakly_exposed() -> Result<(), String> {
    for fill in [
        "    d.update(a=7)\n",
        "    d.setdefault(\"a\", 7)\n",
        "    d[x] = 7\n",
    ] {
        let owner = format!(
            "def total(d, x=1):\n{fill}    for v in d.values():\n        return v\n    return 0\n"
        );
        let tests =
            "from src.subject import total\n\ndef test_total():\n    assert total({}) == 7\n";
        let finding = classify_owner_tail_return(&owner, tests, "dict filled before values loop")?;
        assert_eq!(
            finding.class,
            ExposureClass::WeaklyExposed,
            "{fill}{finding:?}"
        );
    }
    Ok(())
}

#[test]
fn untouched_local_empty_list_still_credits_the_tail_return() -> Result<(), String> {
    let owner = "def first(x):\n    items = []\n    for item in items:\n        return item\n    return 0\n";
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first(7) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "local [] never reassigned")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn shadowed_range_builtin_stays_weakly_exposed() -> Result<(), String> {
    let above = "def range(n):\n    return [n]\n\n";
    let owner = "def first(n):\n    for item in range(n):\n        return item\n    return 0\n";
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first(0) == 7\n";
    let finding = classify_owner_tail_return(&format!("{above}{owner}"), tests, "shadowed range")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn match_after_subject_mutation_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def pick(x):\n    x[\"a\"] = 1\n    match x:\n        case {\"a\": 1}:\n            return 1\n    return 0\n";
    let tests = "from src.subject import pick\n\ndef test_pick():\n    assert pick({}) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "mutated match subject")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn conditional_loop_return_with_nonempty_input_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def f(items):\n    for v in items:\n        if v > 3:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([5]) == 5\n";
    let finding = classify_owner_tail_return(owner, tests, "conditional return in loop")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn conditional_loop_return_with_empty_input_keeps_tail_credit() -> Result<(), String> {
    let owner = "def f(items):\n    for v in items:\n        if v > 3:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([]) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "loop never enters")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn nested_loop_return_with_nonempty_input_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def f(items):\n    for row in items:\n        for v in row:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([[5]]) == 5\n";
    let finding = classify_owner_tail_return(owner, tests, "nested loop return")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn nested_loop_return_with_empty_input_keeps_tail_credit() -> Result<(), String> {
    let owner = "def f(items):\n    for row in items:\n        for v in row:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([]) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "outer loop empty")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn range_nested_loop_with_positive_n_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def f(n):\n    for i in range(n):\n        for j in range(i):\n            return j\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f(2) == 0\n";
    let finding = classify_owner_tail_return(owner, tests, "nested range loop")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn range_nested_loop_with_zero_n_keeps_tail_credit() -> Result<(), String> {
    let owner = "def f(n):\n    for i in range(n):\n        for j in range(i):\n            return j\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f(0) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "range(0) outer loop")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_under_truthy_if_with_nonempty_input_stays_weakly_exposed() -> Result<(), String> {
    let owner = "def f(items):\n    if items:\n        for v in items:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([5]) == 5\n";
    let finding = classify_owner_tail_return(owner, tests, "loop under if items")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}

#[test]
fn loop_under_truthy_if_with_empty_input_keeps_tail_credit() -> Result<(), String> {
    let owner = "def f(items):\n    if items:\n        for v in items:\n            return v\n    return 0\n";
    let tests = "from src.subject import f\n\ndef test_f():\n    assert f([]) == 7\n";
    let finding = classify_owner_tail_return(owner, tests, "if items fails on []")?;
    assert_eq!(finding.class, ExposureClass::Exposed, "{finding:?}");
    Ok(())
}

#[test]
fn module_empty_list_mutated_in_sibling_test_stays_weakly_exposed() -> Result<(), String> {
    let tests = "from src.subject import first\n\nNONE = []\n\ndef test_mutate():\n    NONE.append(5)\n\ndef test_first():\n    assert first(NONE) == 7\n";
    let finding = classify(
        tests,
        "",
    )
    .ok_or_else(|| "expected finding".to_string())?;
    assert_eq!(
        finding.class,
        ExposureClass::WeaklyExposed,
        "{finding:?}"
    );
    Ok(())
}

#[test]
fn docstring_fake_assign_does_not_hide_module_level_items() -> Result<(), String> {
    let above = "items = [5]\n\n";
    let owner = "def first():\n    \"\"\"items = []\n    fake\n    \"\"\"\n    for item in items:\n        return item\n    return 0\n";
    let tests = "from src.subject import first\n\ndef test_first():\n    assert first() == 7\n";
    let finding = classify_owner_tail_return(&format!("{above}{owner}"), tests, "docstring decoy")?;
    assert_eq!(finding.class, ExposureClass::WeaklyExposed, "{finding:?}");
    Ok(())
}
