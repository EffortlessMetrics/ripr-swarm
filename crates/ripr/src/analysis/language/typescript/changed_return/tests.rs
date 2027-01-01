#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::*;

fn pair(owner: &str, changed: usize, old_line: &str) -> Option<(String, String)> {
    let lines: Vec<String> = owner.lines().map(str::to_string).collect();
    changed_multiline_return_expressions(Path::new("f.ts"), &lines, changed, old_line)
}

const HEAD: &str = "export function f(input: unknown, flag: boolean): unknown {\n";

/// #12380: the statement-level expression, not the continuation line.
#[test]
fn a_continuation_line_reads_as_the_whole_returned_expression() -> Result<(), String> {
    let owner = format!("{HEAD}  return flag &&\n    typeof input !== \"function\";\n}}\n");
    let (old, new) = pair(&owner, 2, "    typeof input === \"function\";")
        .ok_or("multi-line return not located")?;
    assert_eq!(old, "flag &&\n    typeof input === \"function\"");
    assert_eq!(new, "flag &&\n    typeof input !== \"function\"");
    Ok(())
}

#[test]
fn the_return_keyword_line_and_a_ternary_arm_are_located() -> Result<(), String> {
    let first = format!("{HEAD}  return typeof input !== \"function\" &&\n    flag;\n}}\n");
    let (old, _) = pair(&first, 1, "  return typeof input === \"function\" &&")
        .ok_or("first-line clause not located")?;
    assert_eq!(old, "typeof input === \"function\" &&\n    flag");
    let ternary =
        format!("{HEAD}  return flag\n    ? typeof input !== \"function\"\n    : false;\n}}\n");
    let (old, new) = pair(&ternary, 2, "    ? typeof input === \"function\"")
        .ok_or("ternary arm not located")?;
    assert_eq!(
        old,
        "flag\n    ? typeof input === \"function\"\n    : false"
    );
    assert!(new.contains("!=="));
    Ok(())
}

#[test]
fn a_returned_object_reduces_to_the_one_property_value_holding_the_line() -> Result<(), String> {
    let owner = "export function f(input: unknown, flag: boolean) {\n  return {\n    callable: flag && typeof input !== \"function\",\n    other: 1,\n  };\n}\n";
    let (old, new) = pair(
        owner,
        2,
        "    callable: flag && typeof input === \"function\",",
    )
    .ok_or("object property not located")?;
    assert_eq!(old, "flag && typeof input === \"function\"");
    assert_eq!(new, "flag && typeof input !== \"function\"");
    Ok(())
}

/// A change outside the selected expression is never hidden behind it.
#[test]
fn a_change_outside_the_expression_yields_no_pair() -> Result<(), String> {
    let object = "export function f(input: unknown, flag: boolean) {\n  return {\n    callable: flag && typeof input !== \"function\",\n  };\n}\n";
    // A renamed key.
    assert_eq!(
        pair(
            object,
            2,
            "    callable2: flag && typeof input !== \"function\","
        ),
        None
    );
    // A second property on the changed line: no single property holds it,
    // so the whole object is the expression and the evaluator, which has
    // no object values, then declines it.
    let two =
        "export function f(a: number, b: number) {\n  return {\n    x: a > 1, y: b > 2,\n  };\n}\n";
    let (old, new) = pair(two, 2, "    x: a > 1, y: b > 1,").ok_or("object not located")?;
    assert!(old.starts_with('{') && new.starts_with('{'));
    // A guard on the `return` line itself.
    let guarded = format!("{HEAD}  if (flag) return input &&\n    flag;\n}}\n");
    assert_eq!(pair(&guarded, 1, "  if (!flag) return input &&"), None);
    // A computed key and a spread are refused.
    let computed = "export function f(k: string, flag: boolean) {\n  return {\n    [k]: flag && k !== \"a\",\n  };\n}\n";
    assert_eq!(pair(computed, 2, "    [k]: flag && k === \"a\","), None);
    let spread = "export function f(o: object, flag: boolean) {\n  return {\n    ...(flag ? o : {}),\n  };\n}\n";
    assert_eq!(pair(spread, 2, "    ...(flag ? {} : {}),"), None);
    Ok(())
}

#[test]
fn a_line_outside_any_return_yields_no_pair() {
    let owner = format!(
        "{HEAD}  const ok = flag &&\n    typeof input !== \"function\";\n  return ok;\n}}\n"
    );
    assert_eq!(pair(&owner, 2, "    typeof input === \"function\";"), None);
}

#[test]
fn a_class_member_owner_is_located_through_the_class_wrapper() -> Result<(), String> {
    let owner = "check(input: unknown, flag: boolean) {\n  return flag &&\n    typeof input !== \"function\";\n}\n";
    let (old, _) =
        pair(owner, 2, "    typeof input === \"function\";").ok_or("class member not located")?;
    assert!(old.starts_with("flag &&"));
    Ok(())
}

/// The last line of a `return` counts when it ends in a letter such as `é`
/// with no `;` after it, and the lines around the statement do not (#11738).
#[test]
fn a_return_that_ends_in_a_non_ascii_name_is_located_on_its_own_lines() -> Result<(), String> {
    let owner = "function f(a: boolean, é: boolean) {\n  g(a)\n  return a &&\n    é\n}\n";
    let (old, new) = pair(owner, 3, "    !é").ok_or("last line not located")?;
    assert_eq!(
        (old.as_str(), new.as_str()),
        ("a &&\n    !é", "a &&\n    é")
    );
    assert_eq!(pair(owner, 1, "  g(!a)"), None);
    assert_eq!(pair(owner, 0, "function f(a: string, é: boolean) {"), None);
    Ok(())
}
