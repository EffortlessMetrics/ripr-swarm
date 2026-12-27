#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! A test's inline `require("<literal>").member` reads as a file-level
//! namespace import (#17557).

use super::*;

const FILE: &str = "src/__tests__/utils.test.js";

fn hoisted(source: &str) -> Option<String> {
    let allocator = oxc_allocator::Allocator::default();
    let file = Path::new(FILE);
    let ret = oxc_parser::Parser::new(&allocator, source, source_type_for(file)).parse();
    if !ret.errors.is_empty() {
        return None;
    }
    inline_require::hoist_inline_requires(&ret.program, source)
}

fn jest_file(body: &str) -> String {
    format!(
        "beforeEach(() => {{\n  jest.resetModules()\n}})\n\ntest('reads config', () => {{\n  {body}\n}})\n"
    )
}

#[test]
fn inline_require_member_becomes_an_appended_namespace_binding() -> Result<(), String> {
    let source = jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)");
    let rewritten = hoisted(&source).ok_or("inline require was not hoisted")?;
    assert_eq!(
        rewritten,
        "beforeEach(() => {\n  jest.resetModules()\n})\n\ntest('reads config', () => {\n  \
         expect(required_utils.hasLocalConfig(null)).toBe(false)\n})\n\
         const required_utils = require('../utils');\n"
    );
    // No line of the original file moves.
    assert_eq!(
        source.lines().count() + 1,
        rewritten.lines().count(),
        "only one appended line"
    );
    Ok(())
}

#[test]
fn extracted_test_links_through_the_appended_namespace_import() -> Result<(), String> {
    let source = jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)");
    let tests = extract_tests(Path::new(FILE), &source);
    let test = tests
        .iter()
        .find(|test| test.local_name == "reads config")
        .ok_or("test not extracted")?;
    assert_eq!(test.line, 5, "test line is unchanged");
    assert!(
        test.imports_in_file.iter().any(|import| import.namespace
            && import.local == "required_utils"
            && import.source == "../utils"),
        "imports: {:?}",
        test.imports_in_file
    );
    assert_eq!(test.assertions.len(), 1);
    Ok(())
}

#[test]
fn one_binding_per_specifier_and_names_stay_clear_of_the_file() -> Result<(), String> {
    let source = jest_file(
        "const required_utils = 1;\n  \
         expect(require('../utils').a(1)).toBe(required_utils);\n  \
         expect(require('../utils').b(2)).toBe(2);\n  \
         expect(require('./lib/format.js').c(3)).toBe(3)",
    );
    let rewritten = hoisted(&source).ok_or("inline require was not hoisted")?;
    assert!(
        rewritten.contains("expect(required_utils_2.a(1))"),
        "{rewritten}"
    );
    assert!(
        rewritten.contains("expect(required_utils_2.b(2))"),
        "{rewritten}"
    );
    assert!(
        rewritten.contains("expect(required_format.c(3))"),
        "{rewritten}"
    );
    assert!(
        rewritten.ends_with(
            "const required_utils_2 = require('../utils');\n\
             const required_format = require('./lib/format.js');\n"
        ),
        "{rewritten}"
    );
    Ok(())
}

#[test]
fn shapes_that_are_not_a_plain_inline_member_read_are_left_alone() {
    for body in [
        // Module level: the existing `require(..).f` reading owns it.
        "",
        // Optional member, computed member, `.default`, dynamic specifier,
        // extra argument, bare require with no member.
        "expect(require('../utils')?.hasLocalConfig(null)).toBe(false)",
        "expect(require('../utils')['hasLocalConfig'](null)).toBe(false)",
        "expect(require('../utils').default(null)).toBe(false)",
        "expect(require(path).hasLocalConfig(null)).toBe(false)",
        "expect(require('../utils', 1).hasLocalConfig(null)).toBe(false)",
        "const utils = require('../utils')",
    ] {
        let source = if body.is_empty() {
            "const f = require('../utils').hasLocalConfig;\ntest('t', () => {\n  expect(f(null)).toBe(false)\n})\n".to_string()
        } else {
            jest_file(body)
        };
        assert_eq!(hoisted(&source), None, "{body:?}");
    }
}

#[test]
fn wrapper_arguments_can_replace_the_inline_loader() -> Result<(), String> {
    let test = jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)");
    for setup in [
        "arguments[1] = fake;",
        "arguments['1'] = fake;",
        "Object.assign(arguments, { 1: fake });",
        "const params = arguments; params[1] = fake;",
        "(() => { arguments[1] = fake; })();",
        "beforeEach(() => { arguments[1] = fake; });",
    ] {
        let source = format!("const fake = () => ({{}});\n{setup}\n{test}");
        let tests = extract_tests(Path::new(FILE), &source);
        let extracted = tests
            .iter()
            .find(|test| test.local_name == "reads config")
            .ok_or_else(|| format!("test missing for {setup}"))?;
        assert_eq!(hoisted(&source), None, "{setup}");
        assert!(
            !extracted
                .imports_in_file
                .iter()
                .any(|import| import.source == "../utils"),
            "{setup}"
        );
    }
    Ok(())
}

#[test]
fn ordinary_functions_have_their_own_arguments() {
    let test = jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)");
    for setup in [
        "function f() { arguments[1] = fake; }",
        "function f() { return () => { arguments[1] = fake; }; }",
        "const obj = { f() { Object.assign(arguments, { 1: fake }); } };",
        "const obj = { arguments: [] }; obj.arguments[1] = fake;",
    ] {
        let source = format!("const fake = () => ({{}});\n{setup}\n{test}");
        assert!(hoisted(&source).is_some(), "{setup}");
    }
}

#[test]
fn a_file_that_binds_require_or_is_opaque_is_left_alone() {
    let own_require = format!(
        "const require = (p) => ({{}});\n{}",
        jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)")
    );
    assert_eq!(hoisted(&own_require), None);
    // #17704 review: a write to the existing `require` binding replaces the
    // loader the inline call uses, in any assignment form.
    for write in [
        "require = () => ({});",
        "({ require } = { require: () => ({}) });",
        "[require] = [() => ({})];",
        "require ||= () => ({});",
    ] {
        let assigned = format!(
            "{write}\n{}",
            jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)")
        );
        assert_eq!(hoisted(&assigned), None, "{write}");
    }
    let assigned_in_test = jest_file(
        "require = () => ({}); expect(require('../utils').hasLocalConfig(null)).toBe(false)",
    );
    assert_eq!(hoisted(&assigned_in_test), None);
    let with_eval =
        jest_file("eval('1'); expect(require('../utils').hasLocalConfig(null)).toBe(false)");
    assert_eq!(hoisted(&with_eval), None);
    let shebang = format!(
        "#!/usr/bin/env node\n{}",
        jest_file("expect(require('../utils').hasLocalConfig(null)).toBe(false)")
    );
    assert_eq!(hoisted(&shebang), None);
}

/// #17719: a `require(` call spread over several lines is left as written,
/// so no later line moves; a one-line call in the same file is still read.
#[test]
fn a_multi_line_require_call_is_left_as_written() -> Result<(), String> {
    let multi = jest_file("expect(require(\n    '../utils'\n  ).hasLocalConfig(null)).toBe(false)");
    assert_eq!(hoisted(&multi), None);
    let mixed = format!(
        "{}test('later', () => {{\n  expect(require('../utils').hasLocalConfig(1)).toBe(true)\n}})\n",
        multi
    );
    let rewritten = hoisted(&mixed).ok_or("the one-line call was not hoisted")?;
    assert!(rewritten.contains("require(\n    '../utils'\n  ).hasLocalConfig(null)"));
    assert!(rewritten.contains("expect(required_utils.hasLocalConfig(1))"));
    let tests = extract_tests(Path::new(FILE), &mixed);
    let later = tests
        .iter()
        .find(|test| test.local_name == "later")
        .ok_or("later test not extracted")?;
    assert_eq!(later.line, 10, "the later test keeps its line");
    Ok(())
}
