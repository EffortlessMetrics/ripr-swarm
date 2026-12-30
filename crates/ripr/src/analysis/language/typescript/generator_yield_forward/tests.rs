use super::*;
use oxc_allocator::Allocator;
use oxc_parser::Parser;

fn expand(source: &str) -> Option<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, oxc_span::SourceType::ts()).parse();
    assert!(parsed.errors.is_empty(), "{:?}", parsed.errors);
    expand_generator_yield_for_of(&parsed.program.body, source)
}

#[test]
fn rewrites_a_forwarding_generator_for_of_loop() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    let expanded = expand(source);
    assert!(
        expanded
            .as_ref()
            .is_some_and(|text| text.contains("expect(pick(10, 10)).toBe(10)")),
        "expected a rewrite"
    );
    assert!(
        expanded
            .as_ref()
            .is_some_and(|text| !text.contains("for (const v of many")),
    );
}

#[test]
fn refuses_a_generator_that_discards_the_owner_call() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { pick(a, b); yield 10; }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn refuses_when_the_assertion_does_not_use_the_loop_variable() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { let x = 0; for (const v of many(10, 10)) { expect(x).toBe(10); } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn still_rewrites_when_an_unrelated_for_of_appears_in_the_same_test() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\nfunction* other() { yield 1; }\ntest(\"same value\", () => { for (const x of other()) { void x; } for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(
        expand(source)
            .as_ref()
            .is_some_and(|text| text.contains("expect(pick(10, 10)).toBe(10)"))
    );
}

#[test]
fn accepts_a_less_or_equal_counting_loop_bound() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i <= 2; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(
        expand(source)
            .as_ref()
            .is_some_and(|text| text.contains("expect(pick(10, 10)).toBe(10)"))
    );
}

#[test]
fn refuses_yield_star_delegation() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield* pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn refuses_member_access_in_expect() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v.prop).toBe(10); } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn refuses_a_conditional_assertion_in_the_loop_body() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { if (v) { expect(v).toBe(10); } } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn refuses_when_a_test_callback_shadows_the_file_level_generator() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(a: number, b: number) { for (let i = 0; i < 3; i++) yield pick(a, b); }\ntest(\"shadow\", () => { function* many(a: number, b: number) { yield 10; } for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(expand(source).is_none());
}

#[test]
fn refuses_when_the_loop_counter_shadows_a_parameter_in_the_yielded_call() {
    let source = "import { expect, test } from \"vitest\";\nimport { pick } from \"../src/m\";\nfunction* many(i: number, b: number) { for (let i = 0; i < 1; i++) yield pick(i, b); }\ntest(\"same value\", () => { for (const v of many(10, 10)) { expect(v).toBe(10); } });\n";
    assert!(expand(source).is_none());
}
