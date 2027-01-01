#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
#[test]
fn statement_list_guard_ignores_quoted_with_and_refuses_real_routes() {
    let ok = "const rows = [[999, \"silver\"], [1000, \"gold\"]];\n\
              for (const [points, tier] of rows) {\n\
                test('works with spaces', () => { expect(f(points)).toBe(tier); });\n\
              }";
    assert!(!super::statement_list_has_dynamic_code(ok), "{ok}");
    for bad in [
        "eval(\"rows[0][0]=1\"); const rows = [[1, 2]];",
        "with ({}) { const rows = [[1, 2]]; }",
        "const \\u0078 = 1; const rows = [[1, 2]];",
        // A quoted or computed destructuring key binds the same function as
        // `globalThis["eval"]` (#12669 review).
        "const {\"eval\": run} = globalThis; run(\"rows[0][0]=1\"); const rows = [[1, 2]];",
        "const {[\"eval\"]: run} = globalThis; run(\"rows[0][0]=1\"); const rows = [[1, 2]];",
        "let run; ({\"eval\": run} = globalThis); run(\"rows[0][0]=1\"); const rows = [[1, 2]];",
    ] {
        assert!(super::statement_list_has_dynamic_code(bad), "{bad}");
    }
    // An ordinary quoted key is not a route.
    let quoted_label = "const {\"label\": title} = meta; const rows = [[1, 2]];";
    assert!(
        !super::statement_list_has_dynamic_code(quoted_label),
        "{quoted_label}"
    );
}

#[test]
fn row_text_guard_refuses_hidden_mutation_routes_outside_quotes() {
    for ok in [
        "test.each([{ a: 1 }])(\"plain title\", (t) => { expect(f(t.a)).toBe(1); })",
        "test(`${t.a} -> x`, () => { expect(f(t.a)).toBe(1); // note\n })",
        "test(\"x\", () => { /* a note */ expect(f(t.a)).toBe(1); })",
        // Words in a title, a string or a comment are not code (#12253).
        "(t) => { expect(f(t.a, \"this\")).toBe(t.out); }",
        "test(\"handles input with spaces\", (t) => { expect(f(t.a)).toBe(t.out); })",
        "test.each([[1, \"a\"]])(\"works with empty input\", (t) => { expect(f(t)).toBe(1); })",
        "test(\"x\", (t) => { // eval(this) in a note\n expect(f(t.a)).toBe(t.out); })",
        "test(`arguments ${t.a} this`, (t) => { expect(f(t.a)).toBe(t.out); })",
    ] {
        assert!(super::row_text_is_inert(ok), "{ok}");
    }
    for bad in [
        "(t) => { expect(f(t.a, arguments[0].out = 1)).toBe(t.out); }",
        "(t) => { expect(f(t.a, eval(\"t.out = 1\"))).toBe(t.out); }",
        "(t) => { expect(f(t.a, (0, eval)(\"1\"))).toBe(t.out); }",
        "(t) => { expect(f(t.a, globalThis.eval(\"1\"))).toBe(t.out); }",
        "(t) => { globalThis[\"eval\"](\"p=1\"); expect(f(t.a)).toBe(t.out); }",
        "(t) => { const F = window[\"Function\"]; F(\"return 1\")(); expect(f(t.a)).toBe(t.out); }",
        "(t) => { x[`this`]; expect(f(t.a)).toBe(t.out); }",
        "(t) => { globalThis[\"eval\" + \"\"](\"p=1\"); expect(f(t.a)).toBe(t.out); }",
        "(t) => { x[`${k}Function`]; expect(f(t.a)).toBe(t.out); }",
        "(t) => { globalThis[(\"ev\", \"eval\")](\"p=1\"); expect(f(t.a)).toBe(t.out); }",
        "(t) => { expect(f(t.a, new Function(\"1\")())).toBe(t.out); }",
        "(t) => { expect(f(t.a, this.x)).toBe(t.out); }",
        "(t) => { expect(f(t.a, new.target)).toBe(t.out); }",
        "(t) => { expect(f(t.a, t.\\u006fut = 1)).toBe(t.out); }",
        "(t) => { with (t) { expect(f(a)).toBe(out); } }",
        "(t) => { expect(f(t.a, x = /\"/)).toBe(t.out); }",
        "(t) => { expect(f(t.a / 2)).toBe(t.out); }",
        "(t) => { /* unterminated expect(f(t.a)).toBe(t.out); }",
        "typeof /'a/, (t) => { expect(f(t.a, eval(\"t.out=3\"), \"it's\")).toBe(t.out); }, typeof /\"a/",
        "typeof /'a/, (t) => { expect(f(t.a, arguments[0].out = 3, \"it's\")).toBe(t.out); }, typeof /\"a/",
        "typeof /'a/, (t) => { with (t) { expect(f(a, \"it's\")).toBe(out); } }, typeof /\"a/",
        "(t) => { expect(f(`${arguments[0]}`)).toBe(t.out); }",
        // A route in code stays refused wherever the words also appear in text.
        "test(\"this and eval\", (t) => { expect(f(t.a, eval(\"1\"))).toBe(t.out); })",
        "test(\"x\", (t) => { expect(f(t.a, globalThis.eval(\"1\"))).toBe(t.out); })",
        "test(\"x\", (t) => { expect(f(t.a, this.x)).toBe(t.out); }) // with",
        "test(\"x\", function (t) { return arguments.length; })",
        "(t) => { const {\"eval\": run} = globalThis; run(\"t.out=1\"); expect(f(t.a)).toBe(t.out); }",
        "(t) => { const {\"Function\": F} = globalThis; F(\"return 1\")(); expect(f(t.a)).toBe(t.out); }",
    ] {
        assert!(!super::row_text_is_inert(bad), "{bad}");
    }
    let quoted_label = "(t) => { const {\"label\": title} = t; expect(f(t.a)).toBe(t.out); }";
    assert!(super::row_text_is_inert(quoted_label), "{quoted_label}");
}

use super::*;

/// The row re-parse fails closed: a synthesized callback that does not
/// parse, or a callback at the start of a line (no room for the `(`
/// prefix), yields `None`, which leaves the whole table unresolved. A
/// well-formed callback yields its assertion on the original line.
#[test]
fn reparse_row_assertions_fails_closed() -> Result<(), String> {
    let bindings = TypeScriptAssertionBindings::default();
    let original = "test.each([[1, 2]])(\"t\", (a, b) => {\n  expect(f(a)).toBe(b);\n});\n";
    let start = original
        .find("(a, b)")
        .ok_or_else(|| "fixture has no callback".to_string())?;
    let parsed = reparse_row_assertions(
        original,
        start,
        "(a, b) => {\n  expect(f(1)).toBe(2);\n}",
        "(a, b) => {\n  expect(f(a)).toBe(b);\n}",
        &bindings,
        true,
    );
    assert_eq!(parsed.as_ref().map(Vec::len), Some(1), "{parsed:?}");
    assert_eq!(
        parsed
            .as_ref()
            .and_then(|assertions| assertions.first())
            .map(|assertion| assertion.line),
        Some(2)
    );
    assert_eq!(
        reparse_row_assertions(
            original,
            start,
            "(a, b) => {\n  expect(f(1)).toBe(2;\n}",
            "(a, b) => {\n  expect(f(a)).toBe(b);\n}",
            &bindings,
            true
        ),
        None
    );
    assert_eq!(
        reparse_row_assertions("(a) => {}", 0, "(a) => {}", "(a) => {}", &bindings, true),
        None
    );
    Ok(())
}

#[test]
fn substitute_row_replaces_plain_reads_only() {
    let params = ["points".to_string(), "tier".to_string()];
    let row = ["1000".to_string(), "\"gold\"".to_string()];
    assert_eq!(
        substitute_row(
            "{\n  expect(loyaltyTier(points)).toBe(tier);\n}",
            &params,
            &row
        )
        .as_deref(),
        Some("{\n  expect(loyaltyTier(1000)).toBe(\"gold\");\n}")
    );
    for body in [
        "{ points; }",
        "{ expect(o.points).toBe(tier); }",
        "{ expect(f({ points })).toBe(tier); }",
        "{ expect(f({ a: points })).toBe(tier); }",
        "{ const points = 2; expect(f(points)).toBe(tier); }",
        "{ expect(f((points) => 1)).toBe(tier); }",
        "{ expect(f(points = 2)).toBe(tier); }",
        "{ expect(f(points += 2)).toBe(tier); }",
        "{ expect(f(`${points}`)).toBe(tier); }",
        "{ expect(f(points / 2)).toBe(tier); }",
        "{ expect(f(function () { return points; })).toBe(tier); }",
    ] {
        assert_eq!(substitute_row(body, &params, &row), None, "{body}");
    }
    assert_eq!(
        substitute_row(
            "{ expect(f(\"points\", points == 1)).toBe(tier); // points\n}",
            &params,
            &row
        )
        .as_deref(),
        Some("{ expect(f(\"points\", 1000 == 1)).toBe(\"gold\"); // points\n}")
    );
}

#[test]
fn conditional_each_row_expects_are_not_substituted() {
    for source in [
        r#"test.each([10, 20])("p %s", (q) => { if (q > 10) { expect(price(q)).toBe(1); } });"#,
        r#"test.each([[10, 1], [20, 1]])("p %s", (q) => { if (q > 10) { expect(price(q)).toBe(1); } });"#,
    ] {
        assert_eq!(super::each_row_bodies(source), None, "{source}");
    }
}

#[test]
fn expression_each_row_with_string_question_mark_still_substitutes() {
    let source = r#"it.each([[10]])("%i", q => expect(status(q)).toBe("Ready?"))"#;
    assert_eq!(
        super::each_row_bodies(source).as_ref().map(Vec::len),
        Some(1)
    );
}

#[test]
fn unconditional_each_rows_still_substitute() {
    let source =
        r#"it.each([[10, 1], [20, 1]])("%i", (q, want) => { expect(price(q)).toBe(want); })"#;
    assert_eq!(
        super::each_row_bodies(source).as_ref().map(Vec::len),
        Some(2)
    );
    let scalar = r#"it.each([10, 20])("%i", (q) => { expect(price(q)).toBe(1); })"#;
    assert_eq!(
        super::each_row_bodies(scalar).as_ref().map(Vec::len),
        Some(2)
    );
}

#[test]
fn each_row_bodies_substitute_an_inline_literal_table_only() {
    let registration = "it.each([\n  [5, false, \"base5\"],\n  [6, true, \"vip\"],\n])(\"%i\", (p, vip, want) => {\n  expect(tier(p, vip)).toBe(want);\n})";
    assert_eq!(
        super::each_row_bodies(registration),
        Some(vec![
            "{\n  expect(tier(5, false)).toBe(\"base5\");\n}".to_string(),
            "{\n  expect(tier(6, true)).toBe(\"vip\");\n}".to_string(),
        ])
    );
    for (name, text) in [
        (
            "an ordinary registration",
            "it(\"t\", () => {\n  expect(tier(5, false)).toBe(\"base5\");\n})".to_string(),
        ),
        (
            "a table variable",
            registration.replace(
                "[\n  [5, false, \"base5\"],\n  [6, true, \"vip\"],\n]",
                "rows",
            ),
        ),
        (
            "a non-literal cell",
            registration.replace("[6, true, \"vip\"]", "[six, true, \"vip\"]"),
        ),
        (
            "a row of another width",
            registration.replace("[6, true, \"vip\"]", "[6, true]"),
        ),
        (
            "a third argument",
            registration.replace("\n})", "\n}, 500)"),
        ),
        ("a computed title", registration.replace("\"%i\"", "title")),
        (
            "a rewritten parameter",
            registration.replace("  expect(", "  vip = true;\n  expect("),
        ),
        (
            "a shadowed parameter",
            registration.replace("  expect(", "  const vip = true;\n  expect("),
        ),
        (
            "a destructured parameter",
            registration.replace("(p, vip, want)", "([p, vip, want])"),
        ),
        (
            "a nested receiver",
            registration.replace("it.each", "it.concurrent.each"),
        ),
        (
            "vitest test.for",
            registration.replace("it.each", "test.for"),
        ),
        ("two statements", format!("{registration};\ntier(1, true)")),
    ] {
        assert_eq!(super::each_row_bodies(&text), None, "{name}");
    }
}
