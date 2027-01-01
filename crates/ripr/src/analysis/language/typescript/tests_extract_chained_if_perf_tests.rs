#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! `#20756`: test files holding a deep chain of braceless `if`s or `else if`s
//! must keep credit, hook regions, name hoisting and runner searches near-linear.

use super::environment_gate::{OUTSIDE_NAME_READS, RETURN_READS};
use super::tests_extract::{
    HOIST_STATEMENTS, HOOK_REGION_IFS, RUNNER_SEARCH_BYTES, conditional_credit_walk_cost,
    detect_conditional_assertion_credit, extract_tests, extract_tests_and_conditional_credit_gap,
};
use std::path::Path;

const HEADER: &str =
    "import { f } from '../src/m';\nit('b', () => { expect(f(1)).toBe(true); });\n";

fn issue_20756_suffix(shape: &str, depth: usize) -> String {
    match shape {
        "noblk" => format!("{}\ny();\n", "if(x)\n".repeat(depth)),
        "mixed" => ["if(x)\n", "if(true)\n"]
            .into_iter()
            .cycle()
            .take(depth)
            .chain(["y();\n"])
            .collect(),
        "else_top" => format!("if(x==0){{}}\n{}", "else if(x==1){}\n".repeat(depth)),
        "elseif" => format!(
            "function g(x){{ if(x==0){{}}\n{}}}\n",
            "else if(x==1){}\n".repeat(depth)
        ),
        _ => String::new(),
    }
}

fn issue_20756_source(shape: &str, depth: usize) -> String {
    format!("{}{}", HEADER, issue_20756_suffix(shape, depth))
}

struct Work {
    credit: usize,
    hook_ifs: usize,
    hoist_statements: usize,
    runner_bytes: usize,
    return_reads: usize,
}

fn walk_cost(shape: &str, depth: usize) -> Result<Work, String> {
    let source = issue_20756_source(shape, depth);
    let path = Path::new("tests/m.test.ts");
    // The extraction runs inline on this worker. Reset before every sample:
    // the worker can be reused across files and depths.
    let ((tests, gap), hook_ifs, hoist_statements, runner_bytes, return_reads) =
        super::parse_on_worker(path, &source, |file, source, _| {
            HOOK_REGION_IFS.set(0);
            HOIST_STATEMENTS.set(0);
            RUNNER_SEARCH_BYTES.set(0);
            RETURN_READS.set(0);
            (
                extract_tests_and_conditional_credit_gap(file, source),
                HOOK_REGION_IFS.get(),
                HOIST_STATEMENTS.get(),
                RUNNER_SEARCH_BYTES.get(),
                RETURN_READS.get(),
            )
        })?;
    let [test] = tests.as_slice() else {
        return Err(format!(
            "{shape} at depth {depth} must keep one test, got {}",
            tests.len()
        ));
    };
    let [assertion] = test.assertions.as_slice() else {
        return Err(format!(
            "{shape} at depth {depth} must keep one assertion, got {}",
            test.assertions.len()
        ));
    };
    assert!(gap.is_none(), "{shape} at depth {depth} reported {gap:?}");
    assert_eq!(test.file, path);
    assert_eq!((test.name.as_str(), test.line), ("b", 2));
    assert!(test.conditional_registration.is_none());
    assert_eq!(
        test.assertion_admission,
        super::TypeScriptAssertionAdmission::Recognized
    );
    assert_eq!((assertion.matcher.as_str(), assertion.line), ("toBe", 2));
    assert_eq!(assertion.observed_expression.as_deref(), Some("f(1)"));
    assert_eq!(assertion.expected_value_or_variant.as_deref(), Some("true"));
    Ok(Work {
        credit: conditional_credit_walk_cost(path, &source)?,
        hook_ifs,
        hoist_statements,
        runner_bytes,
        return_reads,
    })
}

fn assert_near_linear(shape: &str) -> Result<(), String> {
    let small = walk_cost(shape, 500)?;
    let large = walk_cost(shape, 2_000)?;
    // Bound each walk separately: a linear pass must not mask a quadratic one.
    // 4x the depth is about 4x the source; one tail walk per level is ~16x.
    for (walk, small, large) in [
        ("conditional credit", small.credit, large.credit),
        ("hook region ifs", small.hook_ifs, large.hook_ifs),
        (
            "runner search bytes",
            small.runner_bytes,
            large.runner_bytes,
        ),
        (
            "hoisted-name statements",
            small.hoist_statements,
            large.hoist_statements,
        ),
    ] {
        if small == 0 || large <= small || large > small.saturating_mul(6) {
            return Err(format!(
                "{shape} {walk} must grow near-linearly: 500-deep={small}, 2000-deep={large}"
            ));
        }
    }
    // No assertion follows these chains. The return search can be skipped
    // entirely, but even one complete pass must not repeat at each link.
    // A separate chain with a following statement checks the positive case.
    // The largest shape has an if and a block per link, plus its root pair.
    if small.return_reads > 2 * (500 + 1) || large.return_reads > 2 * (2_000 + 1) {
        return Err(format!(
            "{shape} return search revisited the chain: 500-deep={}, 2000-deep={}",
            small.return_reads, large.return_reads
        ));
    }
    Ok(())
}

#[test]
fn chained_braceless_ifs_stay_near_linear_in_depth() -> Result<(), String> {
    assert_near_linear("noblk")
}

#[test]
fn chained_else_ifs_stay_near_linear_in_depth() -> Result<(), String> {
    assert_near_linear("elseif")
}

#[test]
fn chained_braceless_ifs_with_constant_links_stay_near_linear() -> Result<(), String> {
    assert_near_linear("mixed")
}

#[test]
fn top_level_else_ifs_stay_near_linear() -> Result<(), String> {
    assert_near_linear("else_top")
}

/// A real return guarded by test data keeps the following assertion. The
/// collector and the credit walker each check the chain. Each can search
/// once for a return and once per distinct name for an import.
#[test]
fn chained_local_return_preserves_credit_and_bounds_file_searches() -> Result<(), String> {
    let path = Path::new("tests/m.test.ts");
    for depth in [500, 2_000] {
        let links = ["if(x)\n", "if(y)\n"]
            .into_iter()
            .cycle()
            .take(depth - 1)
            .collect::<String>();
        let source = format!(
            "import {{ f }} from '../src/m';\nit('b', () => {{\n  const x = f(0), y = f(2);\n  if (true)\n{links}return;\n  expect(f(1)).toBe(true);\n}});\n"
        );
        let ((tests, gap), reads, lookups) =
            super::parse_on_worker(path, &source, |file, source, _| {
                RETURN_READS.set(0);
                OUTSIDE_NAME_READS.set(0);
                (
                    extract_tests_and_conditional_credit_gap(file, source),
                    RETURN_READS.get(),
                    OUTSIDE_NAME_READS.get(),
                )
            })?;
        let [test] = tests.as_slice() else {
            return Err(format!("expected one test at depth {depth}"));
        };
        let [assertion] = test.assertions.as_slice() else {
            return Err(format!(
                "expected the assertion after the {depth}-deep chain"
            ));
        };
        assert_eq!(assertion.observed_expression.as_deref(), Some("f(1)"));
        assert!(gap.is_none(), "{depth}-deep chain reported {gap:?}");
        assert!(
            (1..=2 * depth).contains(&reads),
            "{depth}-deep local return read {reads} statements"
        );
        assert!(
            (1..=4).contains(&lookups),
            "{depth}-deep local return searched the file {lookups} times"
        );
    }
    Ok(())
}

/// READY and x have distinct origins. The second look at READY is made
/// under a different condition, and another file may give a different answer.
#[test]
fn chained_returns_check_each_name_in_its_own_source() -> Result<(), String> {
    for (import, withheld) in [("import { READY } from '../src/m';", true), ("", false)] {
        let source = format!(
            "{HEADER}{import}\nit('extra', () => {{ const x = f(1);\n  if (true) if (READY && x) if (READY) return;\n  expect(f(1)).toBe(true);\n}});\n"
        );
        let (tests, gap) =
            extract_tests_and_conditional_credit_gap(Path::new("tests/m.test.ts"), &source);
        let [_, extra] = tests.as_slice() else {
            return Err(format!("missing test with import {import:?}"));
        };
        if withheld {
            assert!(extra.assertions.is_empty());
            let gap = gap.ok_or_else(|| "missing imported return guard".to_string())?;
            let [site] = gap.sites.as_slice() else {
                return Err(format!("expected one guarded return: {gap:?}"));
            };
            assert_eq!(
                (site.condition.as_str(), site.line, site.withheld),
                ("READY", 5, true)
            );
        } else {
            assert_eq!(extra.assertions.len(), 1);
            assert!(gap.is_none(), "reported a guard without an import: {gap:?}");
        }
    }
    Ok(())
}

/// RIPR-SPEC-0243 acceptance example 11. A constant link can still contain
/// an exit that withholds a following assertion. Record the exit just once.
#[test]
fn chained_environment_exit_still_guards_the_following_assertion() -> Result<(), String> {
    let source = format!(
        "{HEADER}it('extra', () => {{\n  if (true) if (process.env.CI) return;\n  expect(f(1)).toBe(true);\n}});\n"
    );
    let (tests, gap) =
        extract_tests_and_conditional_credit_gap(Path::new("tests/m.test.ts"), &source);
    let [first, extra] = tests.as_slice() else {
        return Err("expected the unconditional and guarded tests".into());
    };
    assert_eq!(first.assertions.len(), 1);
    assert!(extra.assertions.is_empty());
    let gap = gap.ok_or_else(|| "missing guarded return".to_string())?;
    let [site] = gap.sites.as_slice() else {
        return Err(format!("expected one guarded return: {gap:?}"));
    };
    assert_eq!((site.condition.as_str(), site.line), ("process.env.CI", 4));
    assert!(site.withheld);
    Ok(())
}

/// A type-only `vi.` inside a transparent callee disappears from the
/// projected source. A real `vi.` still selects the runner collector.
#[test]
fn setup_hooks_use_the_projected_runner_signal_per_file() -> Result<(), String> {
    for (rhs, expected) in [("(f as vi.Mock)(1)", (1, 0)), ("vi.fn(() => f(1))", (0, 1))] {
        let source = format!(
            "import {{ expect }} from 'chai';\nimport {{ f }} from '../src/m';\nlet result; beforeEach(() => {{ result = {rhs}; }});\nit('b', () => {{ expect(result).to.equal(true); }});\n"
        );
        let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
        let [test] = tests.as_slice() else {
            return Err(format!("expected one test for {rhs}"));
        };
        assert_eq!(
            (
                test.setup_hook_bodies.len(),
                test.runner_setup_hook_bodies.len()
            ),
            expected,
            "{rhs}"
        );
    }
    Ok(())
}

/// RIPR-SPEC-0243 rule 20: the scaling fixtures register their test before
/// the chain. Also check both guarded arms and the following scope.
#[test]
fn chained_braceless_if_keeps_guarded_registrations_and_their_sibling() {
    use super::TypeScriptAssertionAdmission::{Recognized, Unresolved};

    let tests = extract_tests(
        Path::new("tests/m.test.ts"),
        "if (a) if (b) it('yes', () => { expect(1).toBe(1); });
         else it('no', () => { expect(2).toBe(2); });
         it('after', () => { expect(3).toBe(3); });",
    );
    let registrations = tests
        .iter()
        .map(|test| {
            (
                test.name.as_str(),
                test.conditional_registration.as_deref(),
                test.assertion_admission,
                test.assertions.len(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        registrations,
        [
            ("yes", Some("a && b"), Unresolved, 0),
            ("no", Some("a && !(b)"), Unresolved, 0),
            ("after", None, Recognized, 1),
        ]
    );
}

fn credit_gap_for_issue_20756_tail(tail: &str) -> Option<super::TypeScriptConditionalCreditGap> {
    let source = format!("{}{}", HEADER, tail);
    let tests = extract_tests(Path::new("tests/m.test.ts"), &source);
    if tests.is_empty() {
        return None;
    }
    detect_conditional_assertion_credit(Path::new("tests/m.test.ts"), &source, &tests)
}

/// Assertion in the first `else if` arm must still disclose that arm's
/// condition, not be skipped by chain fast paths (#20756).
#[test]
fn chained_else_if_records_assertion_in_first_arm() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (a) {\n  expect(f(1)).toBe(true);\n} else if (b) {\n} else if (c) {\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the condition guarding the credited assertion: {gap:?}"
    );
    Ok(())
}

/// Braceless nested `if`s disclose the outer unevaluated guard first (#20756).
#[test]
fn chained_braceless_if_records_outer_assertion_condition() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail("if (a)\n  if (b)\n    expect(f(1)).toBe(true);\n")
        .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the outer condition: {gap:?}"
    );
    Ok(())
}

/// A constant-truthy inner `if` must not hide the outer guard caveat (#20756).
#[test]
fn chained_braceless_if_records_enabled_before_constant_truthy_inner() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (enabled)\n  if (true)\n    expect(f(1)).toBe(true);\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "enabled",
        "gap must name the outer live guard: {gap:?}"
    );
    assert!(
        !gap.sites.iter().any(|site| site.withheld),
        "enabled is not an environment withheld site: {gap:?}"
    );
    Ok(())
}

/// An environment outer guard must stay withheld when a braceless inner `if`
/// holds the assertion (#20756).
#[test]
fn chained_braceless_if_records_environment_withheld_on_outer_guard() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (process.env.RUN_SLOW)\n  if (enabled)\n    expect(f(1)).toBe(true);\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert!(
        gap.condition.contains("process.env.RUN_SLOW"),
        "gap sample must name the environment guard: {gap:?}"
    );
    let outer = gap
        .sites
        .iter()
        .find(|site| site.condition.contains("process.env.RUN_SLOW"))
        .ok_or_else(|| format!("expected an environment credit site: {gap:?}"))?;
    assert!(
        outer.withheld,
        "environment guard must be marked withheld: {outer:?}"
    );
    assert!(
        !gap.sites
            .iter()
            .any(|site| site.condition.trim() == "enabled" && !site.withheld),
        "inner enabled must not be credited as a non-withheld site: {gap:?}"
    );
    Ok(())
}

/// Assertions in the final `else` of a chain must still produce disclosure
/// (#20756).
#[test]
fn chained_else_if_records_assertion_in_final_else() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (a) {\n} else if (b) {\n} else {\n  expect(f(1)).toBe(true);\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "a",
        "gap must name the first guard controlling the terminal assertion: {gap:?}"
    );
    Ok(())
}

/// A constant-false empty `else if` before an asserting `else` must not hide the
/// first guard's caveat (#20756).
#[test]
fn chained_else_if_records_first_guard_before_constant_false_link() -> Result<(), String> {
    let gap = credit_gap_for_issue_20756_tail(
        "if (enabled) {\n} else if (false) {\n} else {\n  expect(f(1)).toBe(true);\n}\n",
    )
    .ok_or_else(|| "expected a conditional-credit gap".to_string())?;
    assert_eq!(
        gap.condition.trim(),
        "enabled",
        "gap must name the live first guard: {gap:?}"
    );
    Ok(())
}
