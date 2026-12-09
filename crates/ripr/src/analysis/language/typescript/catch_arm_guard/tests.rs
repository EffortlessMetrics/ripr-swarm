#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::typescript"))]
use super::*;

const OWNER: &str = "export async function f(read) {\n  try {\n    return await read();\n  } catch {\n    return 1;\n  }\n}\n";

fn p() -> Vec<String> {
    vec!["read".to_string()]
}

fn at(src: &str, line: usize, text: &str) -> bool {
    changed_line_in_catch_arm(src, 1, line, text, &p())
}

#[test]
fn catch_clause_body_is_a_catch_arm() {
    assert!(at(OWNER, 5, "    return 1;"));
    assert!(at(
        "function f(read) {\n  try {\n    read();\n  } catch (e) {\n    b();\n  }\n}\n",
        5,
        "    b();"
    ));
}

#[test]
fn try_body_and_trailing_code_are_not_catch_arms() {
    assert!(!at(OWNER, 3, "    return await read();"));
    let after =
        "function f(read) {\n  try {\n    read();\n  } catch {\n    b();\n  }\n  return 2;\n}\n";
    assert!(!at(after, 7, "  return 2;"));
}

#[test]
fn dot_catch_handler_body_is_a_catch_arm() {
    let src = "function f(read) {\n  return read().catch((e) => {\n    return 1;\n  });\n}\n";
    assert!(at(src, 3, "    return 1;"));
    let then =
        "function f(read) {\n  return read().catch(h).then((v) => {\n    return 1;\n  });\n}\n";
    assert!(!at(then, 3, "    return 1;"));
}

#[test]
fn a_method_named_catch_is_not_a_catch_clause() {
    let src = "class A {\n  run(read) {\n    read();\n  }\n  catch(x) {\n    return 1;\n  }\n}\n";
    assert!(!at(src, 6, "    return 1;"));
}

#[test]
fn a_misplaced_or_closing_line_is_refused() {
    assert!(!at(OWNER, 4, "    return 1;"));
    assert!(!at(OWNER, 4, "  } catch {"));
    assert!(!at(OWNER, 6, "  }"));
}

#[test]
fn guarded_code_that_can_fail_by_itself_is_refused() {
    for body in [
        "return JSON.parse(s);",
        "return new URL(s);",
        "return s.length;",
        "return other(read());",
        "return 0 in read();",
        "return read() + 1;",
        "return await read() instanceof A;",
        "return -read();",
        "return list[0];",
        "return (() => 1)();",
        "throw 1;",
    ] {
        let src = format!(
            "function f(read, s) {{\n  try {{\n    {body}\n  }} catch {{\n    return 1;\n  }}\n}}\n"
        );
        assert!(
            !changed_line_in_catch_arm(&src, 1, 5, "    return 1;", &["read".into(), "s".into()]),
            "{body}"
        );
    }
}

#[test]
fn throw_signals_are_generous() {
    for text in [
        "mockRejectedValue(1)",
        "() => { throw 1 }",
        "Promise.reject(1)",
        "parse('not json')",
        "f(null)",
        "f(undefined)",
        "f(NaN)",
        "f('')empty",
    ] {
        assert!(may_throw_or_reject(text), "{text}");
    }
    assert!(!may_throw_or_reject("loadOrDefault(async () => 42, 0)"));
}
