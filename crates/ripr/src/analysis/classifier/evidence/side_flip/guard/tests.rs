#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classifier"))]
use super::*;

const OWNER: &str = "pub fn check(len: usize) -> Result<usize, E> {\n    if len >= 256 { return Err(E::TooLong); }\n    Ok(len)\n}\n";

fn guard(source: &str) -> Option<Guard> {
    let root = parsed(source)?;
    Guard::read(&unique_free_function(root.syntax(), "check")?, source)
}

/// Whether the test observes both sides; `None` when the test gates
/// refuse it. A source or guard that does not read is an error, so a
/// control cannot pass on a broken premise.
fn both_sides(body: &str) -> Result<Option<bool>, String> {
    let source = format!("{OWNER}#[test]\nfn t() {{\n{body}\n}}\n");
    let root = parsed(&source).ok_or("premise: the source parses")?;
    let guard = guard(&source).ok_or("premise: the owner guard reads")?;
    let test = unique_function(root.syntax(), "t").ok_or("premise: one test `t`")?;
    Ok(plain_test_statements(&test, "check")
        .is_some()
        .then(|| guard.observed_on_both_sides(&test, "check")))
}

#[test]
fn a_first_statement_integer_guard_over_an_ok_tail_is_read() {
    let read = guard(OWNER);
    assert!(read.as_ref().is_some_and(|guard| {
        guard.parameter == 0
            && guard.literal == 256
            && guard.condition_line == 2
            && guard.return_line == 2
            && guard.takes(256)
            && !guard.takes(255)
    }));
    // `256 <= len` reads as `len >= 256`.
    let flipped = guard(&OWNER.replace("len >= 256", "256 <= len"));
    assert!(flipped.is_some_and(|guard| guard.takes(256) && !guard.takes(255)));
}

#[test]
fn a_guard_the_rule_cannot_establish_is_not_read() {
    for (label, source) in [
        (
            "earlier statement",
            OWNER.replace("    if len", "    let n = len;\n    if len"),
        ),
        ("else branch", OWNER.replace("); }", "); } else { }")),
        (
            "later Err",
            OWNER.replace(
                "    Ok(len)",
                "    if len == 7 { return Err(E::Bad); }\n    Ok(len)",
            ),
        ),
        (
            "later ?",
            OWNER.replace("    Ok(len)", "    Ok(other(len)?)"),
        ),
        (
            "non-Ok tail",
            OWNER.replace("    Ok(len)", "    other(len)"),
        ),
        (
            "macro after",
            OWNER.replace("    Ok(len)", "    log!(len);\n    Ok(len)"),
        ),
        (
            "Ok in guard",
            OWNER.replace("return Err(E::TooLong)", "return Ok(0)"),
        ),
        ("equality", OWNER.replace(">=", "==")),
        (
            "call in condition",
            OWNER.replace("len >= 256", "len.max(1) >= 256"),
        ),
        (
            "non-integer parameter",
            OWNER.replace("len: usize", "len: Len"),
        ),
        ("float literal", OWNER.replace("256", "256.0")),
        ("hex literal", OWNER.replace("256", "0x100")),
    ] {
        assert!(guard(&source).is_none(), "{label}");
    }
}

#[test]
fn err_on_the_edge_and_ok_beside_it_observe_both_sides() -> Result<(), String> {
    for body in [
        "assert!(check(256).is_err());\nassert!(check(255).is_ok());",
        "assert!(check(255).is_ok());\nassert!(!check(256).is_ok());",
        "assert!(matches!(check(256), Err(_)));\ncheck(255).unwrap();",
        "check(256).unwrap_err();\nassert!(!check(255).is_err());",
        // A far assertion that agrees with the guard adds nothing and
        // takes nothing away.
        "assert!(check(300).is_err());\nassert!(check(256).is_err());\nassert!(check(255).is_ok());",
        // A message that cannot leave is fine.
        "assert!(check(256).is_err(), \"edge {}\", 256);\nassert!(check(255).is_ok());",
        // A tail assertion is read too.
        "assert!(check(256).is_err());\nassert!(check(255).is_ok())",
    ] {
        assert_eq!(both_sides(body)?, Some(true), "{body}");
    }
    Ok(())
}

#[test]
fn one_side_far_inputs_and_disagreeing_assertions_do_not() -> Result<(), String> {
    // Each body is read by the test gates, so the refusal is the
    // observation's own.
    for body in [
        // RIPR-SPEC-0227 example 2: `len >= 255` survives.
        "assert!(check(256).is_err());",
        "assert!(check(255).is_ok());",
        // Example 3: far from the edge.
        "assert!(check(300).is_err());\nassert!(check(3).is_ok());",
        // Adjacent, but both on the untaken side.
        "assert!(check(254).is_ok());\nassert!(check(255).is_ok());",
        // An assertion the current code fails: ripr misreads the test,
        // as a statement or as the tail.
        "assert!(check(256).is_err());\nassert!(check(255).is_ok());\nassert!(check(9).is_err());",
        "assert!(check(256).is_err());\nassert!(check(255).is_ok());\nassert!(check(9).is_err())",
        // Non-literal argument.
        "let n = 256;\nassert!(check(n).is_err());\nassert!(check(255).is_ok());",
        // Inside a branch: may not run.
        "if true { assert!(check(256).is_err()); }\nassert!(check(255).is_ok());",
    ] {
        assert_eq!(both_sides(body)?, Some(false), "{body}");
    }
    // The test gates refuse these outright.
    for body in [
        // A skip macro may return first.
        "skip!();\nassert!(check(256).is_err());\nassert!(check(255).is_ok());",
        // A nested item can rebind the owner's name.
        "use other::check;\nassert!(check(256).is_err());\nassert!(check(255).is_ok());",
        "return;\nassert!(check(256).is_err());\nassert!(check(255).is_ok());",
        // An attribute may compile a side out, on a statement or the tail.
        "assert!(check(256).is_err());\n#[cfg(any())]\nassert!(check(255).is_ok());",
        "assert!(check(256).is_err());\n#[cfg(any())]\nassert!(check(255).is_ok())",
        // A message runs only when the condition fails, and may leave.
        "assert!(check(256).is_err(), \"{}\", { if true { return; } 0 });\nassert!(check(255).is_ok());",
        "assert!(check(256).is_err(), \"{}\", f()?);\nassert!(check(255).is_ok());",
    ] {
        assert_eq!(both_sides(body)?, None, "{body}");
    }
    Ok(())
}

#[test]
fn the_old_guard_must_return_the_same_error() -> Result<(), String> {
    let read = guard(OWNER).ok_or("premise: the owner guard reads")?;
    assert!(read.keeps_error("    if len > 256 { return Err(E::TooLong); }"));
    assert!(read.keeps_error("len > 256"));
    assert!(read.keeps_error("return Err(E::TooLong)"));
    assert!(!read.keeps_error("    if len > 256 { return Err(E::Bad); }"));
    assert!(!read.keeps_error("return Err(E::Bad)"));
    assert!(!read.keeps_error("Ok(len)"));
    // An old equality guard differs from the new one away from the edge.
    assert!(!read.keeps_error("    if len == 256 { return Err(E::TooLong); }"));
    assert!(!read.keeps_error("len == 256"));
    assert!(!read.keeps_error("len != 256"));

    Ok(())
}
