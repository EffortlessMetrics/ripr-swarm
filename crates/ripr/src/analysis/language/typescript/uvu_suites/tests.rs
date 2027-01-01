#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::run_suites as admit_uvu_file;
use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

fn admits(source: &str) -> Option<Vec<String>> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, SourceType::mjs()).parse();
    assert!(
        parsed.errors.is_empty(),
        "parse errors {:?} in {:?}",
        parsed.errors,
        source
    );
    admit_uvu_file(&parsed.program.body)
}

#[test]
fn exec_import_does_not_refuse_the_file() {
    assert_eq!(
        admits(
            r#"import { test, exec } from "uvu";
import * as assert from "uvu/assert";
test("a", () => { assert.is(1, 1); });
test.run();
"#
        ),
        Some(vec![])
    );
}

#[test]
fn callback_bindings_do_not_shadow_the_collector() {
    for body in [
        r#"test("a", () => { assert.is(price(10), 1); });
test("b", () => { const test = 3; assert.is(test, 3); });
test.run();"#,
        r#"test("a", () => { assert.is(price(10), 1); });
test("b", () => { [3].map((test) => test); });
test.run();"#,
    ] {
        let source = format!(
            "import {{ test }} from \"uvu\";\nimport * as assert from \"uvu/assert\";\n{body}\n"
        );
        assert_eq!(
            admits(&source),
            Some(vec![]),
            "expected uvu admission for {body}"
        );
    }
}

#[test]
fn for_of_loop_binding_does_not_hide_collector_outside_loop() {
    let source = r#"import { test } from "uvu";
import * as assert from "uvu/assert";
test("a", () => {
  for (const test of [1]) { check(test); }
  if (test) return;
  assert.is(price(10), 1);
});
test.run();
"#;
    assert_eq!(admits(source), None);
}

#[test]
fn top_level_test_shadow_still_refuses() {
    let source = r#"import { test } from "uvu";
import * as assert from "uvu/assert";
const test = () => {};
test("a", () => { assert.is(1, 1); });
test.run();
"#;
    assert_eq!(admits(source), None);
}
