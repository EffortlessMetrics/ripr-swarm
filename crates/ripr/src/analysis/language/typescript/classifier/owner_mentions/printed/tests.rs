#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::printing_calls;

fn printed(code: &str) -> Vec<&str> {
    printing_calls(code)
        .into_iter()
        .filter_map(|span| code.get(span))
        .collect()
}

#[test]
fn a_call_that_prints_names_is_found() {
    for call in [
        "console.log(t)",
        "console.log('  ', t)",
        "console.info(JSON.stringify(t))",
        "console.debug(JSON.stringify(t, null, 2), u)",
        "console.table({ t, other: u })",
        "console.log('  ' + t)",
        "console.log()",
    ] {
        assert_eq!(printed(&format!("{call};\nexpect(t).toBe(1);")), [call]);
    }
}

#[test]
fn a_call_that_may_fail_or_change_something_is_not() {
    for call in [
        "console.log(f(1))",
        "console.log(t.x)",
        "console.log(t[0])",
        "console.log(t = 2)",
        "console.log(n++)",
        "console.log(await t)",
        "console.log(...t)",
        "console.log(JSON.stringify(f(1)))",
        "console.log(() => t)",
        "console.log(t",
    ] {
        assert!(printed(&format!("{call};")).is_empty(), "{call}");
    }
}

#[test]
fn a_file_that_does_more_with_console_prints_nothing() {
    for line in [
        "vi.spyOn(console, '   ');",
        "console.log = check;",
        "const { log } = console;",
        "const console = checks;",
    ] {
        let code = format!("{line}\nconsole.log(t);");
        assert!(printed(&code).is_empty(), "{line}");
    }
    assert_eq!(
        printed("console.log(f(1));\nconsole.log(t);"),
        ["console.log(t)"]
    );
}
