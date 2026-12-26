//! #16969: the readers behind the dropped `&&` / `||` operand rule. The
//! production `ripr check` path is pinned by
//! `crates/ripr/tests/typescript_dropped_boolean_operand.rs` and the
//! `typescript_vitest_dropped_conjunct_*` fixtures.

use super::*;

#[test]
fn dropped_boolean_operand_reads_both_directions_and_positions() {
    for (old, new, found) in [
        (
            "ArrayBuffer.isView(p) && !(p instanceof DataView);",
            "ArrayBuffer.isView(p);",
            Some(("&&", "!(p instanceof DataView)")),
        ),
        ("return a;", "return a && b;", Some(("&&", "b"))),
        ("return a || b;", "return a;", Some(("||", "b"))),
        ("return b && a;", "return a;", Some(("&&", "b"))),
        ("return a && b && c;", "return a && c;", Some(("&&", "b"))),
        ("return a && b || c;", "return a || c;", Some(("&&", "b"))),
        (
            "return x > 0 && y >= 0;",
            "return x > 0;",
            Some(("&&", "y >= 0")),
        ),
        (
            "const ok = (a: number) => a > 0 && isFinite(a);",
            "const ok = (a: number) => a > 0;",
            Some(("&&", "isFinite(a)")),
        ),
        ("if (a && b) {", "if (a) {", Some(("&&", "b"))),
        ("return f(a && b);", "return f(a);", Some(("&&", "b"))),
        ("return !(a && b);", "return !(b);", Some(("&&", "a"))),
        // A dropped operand that shares text with its neighbour.
        (
            "return x > 0 && x < 10;",
            "return x < 10;",
            Some(("&&", "x > 0")),
        ),
        (
            "return user && user.admin;",
            "return user.admin;",
            Some(("&&", "user")),
        ),
        (
            "return v != null && v.length > 0;",
            "return v.length > 0;",
            Some(("&&", "v != null")),
        ),
        ("return x.ok && x;", "return x;", Some(("&&", "x.ok"))),
        // Optional chaining is a member read, not a conditional.
        ("return a && b?.c;", "return a;", Some(("&&", "b?.c"))),
        ("return a?.b && c;", "return c;", Some(("&&", "a?.b"))),
        ("return a && b?.5:1;", "return a;", None),
        ("return x && b?.c;", "return x?.c;", None),
        // `&&` binds tighter than `||`, so these regroup.
        ("return a || b && c;", "return a && c;", None),
        ("return x && a || b;", "return x && b;", None),
        // A kept operand may start with a unary operator.
        (
            "return enabled && -value > 0;",
            "return -value > 0;",
            Some(("&&", "enabled")),
        ),
        // Literal operands are the same for every input.
        ("return a && true;", "return a;", None),
        ("return a || 'x';", "return a;", None),
        ("return a && 0x10;", "return a;", None),
        // Not a dropped operand: a looser operator inside it, a tighter
        // operator next to it, or a replaced operand.
        ("return a && b ? c : d;", "return a;", None),
        ("return a && b || c;", "return a;", None),
        ("return x === a && b;", "return x === b;", None),
        ("return !a && b;", "return !b;", None),
        ("return a && b.c;", "return a.c;", None),
        ("return a && b;", "return a && c;", None),
        ("a &&= b;", "a;", None),
        ("return a && (b;", "return a;", None),
        ("return a && b => c;", "return a;", None),
        ("return 'a && b';", "return 'a';", None),
        ("return a + b;", "return a;", None),
    ] {
        assert_eq!(
            ts_dropped_boolean_operand(old, new)
                .map(|dropped| (dropped.operator, dropped.operand))
                .as_ref()
                .map(|(operator, operand)| (*operator, operand.as_str())),
            found,
            "{old} -> {new}"
        );
    }
}

#[test]
fn expression_bodied_arrow_owner_is_read_from_the_first_top_level_arrow() {
    for source in [
        "export const isTyped = (p: any): boolean =>\n  ArrayBuffer.isView(p) && !(p instanceof DataView);",
        "const ok = (a: number) => a > 0;",
        "const ok = (a: number): { b: number } => ({ b: a });",
        "export const f = async (a: number) => a && g(() => 1);",
    ] {
        assert!(ts_owner_is_expression_bodied_arrow(source), "{source}");
    }
    for source in [
        "const ok = (a: number) => {\n  return a > 0;\n};",
        "function ok(a: number) {\n  return [a].some((x) => x > 0);\n}",
        "ok(a: number) {\n  return a > 0 && b;\n}",
        "const s = '=>'; ",
    ] {
        assert!(!ts_owner_is_expression_bodied_arrow(source), "{source}");
    }
}

#[test]
fn type_only_syntax_on_the_kept_operand_does_not_hide_a_dropped_operand() {
    // #18980: `as T`, `satisfies T` and a non-null `!` have no runtime
    // effect, so the conjunct is still the only runtime difference.
    for (old, new, found) in [
        (
            "  return typeof id === 'string' && REGEX.test(id);",
            "  return REGEX.test(id as string);",
            Some(("&&", "typeof id === 'string'")),
        ),
        (
            "  return typeof id === 'string' && REGEX.test(id);",
            "  return REGEX.test(id!);",
            Some(("&&", "typeof id === 'string'")),
        ),
        (
            "  return ok && f(x);",
            "  return f(x satisfies Input);",
            Some(("&&", "ok")),
        ),
        (
            "  return ok && f(x as unknown as Map<string, number[]>);",
            "  return f(x);",
            Some(("&&", "ok")),
        ),
        ("  return a && b!.c;", "  return b!.c;", Some(("&&", "a"))),
        // A cast on both sides of a dropped operand changes nothing.
        (
            "  return a && (b as T);",
            "  return (b as T);",
            Some(("&&", "a")),
        ),
        // Only the cast changes: no operand is dropped.
        ("  return a && b;", "  return a && (b as boolean);", None),
        ("  return a && b;", "  return a && b!;", None),
        // `!==`, `!=` and a prefix `!` are not type syntax.
        (
            "  return a !== b && c;",
            "  return a !== b;",
            Some(("&&", "c")),
        ),
        ("  return a && !b;", "  return !b;", Some(("&&", "a"))),
        ("  return a && b;", "  return a !== b;", None),
    ] {
        assert_eq!(
            ts_dropped_boolean_operand(old, new)
                .map(|dropped| (dropped.operator, dropped.operand))
                .as_ref()
                .map(|(operator, operand)| (*operator, operand.as_str())),
            found,
            "{old} -> {new}"
        );
    }
}

#[test]
fn type_only_syntax_erase_keeps_runtime_operators_and_unknown_types() {
    for (line, erased) in [
        ("f(x as string)", "f(x)"),
        ("[1, 2] as const", "[1, 2]"),
        ("'a' as const", "'a'"),
        ("x as A | B", "x"),
        ("x as unknown as T[]", "x"),
        ("cfg satisfies Config;", "cfg;"),
        ("x!.y + f()!", "x.y + f()"),
        ("a[0]!;", "a[0];"),
        // Runtime syntax stays.
        ("a !== b", "a !== b"),
        ("a!=b", "a!=b"),
        ("!a && !!b", "!a && !!b"),
        ("return !x", "return !x"),
        ("return!x", "return!x"),
        ("if (a)!b", "if (a)!b"),
        ("'x as string'", "'x as string'"),
        ("'hi'!", "'hi'!"),
        ("import { a as b }", "import { a }"),
        // A type the eraser cannot read leaves the line as written.
        ("x as (A) && y as B", "x as (A) && y as B"),
        ("x as () => void", "x as () => void"),
    ] {
        assert_eq!(ts_erase_type_only_syntax(line), erased, "{line}");
    }
}

#[test]
fn collapsed_condition_reads_condition_positions_in_both_directions() {
    for (old, new, found) in [
        // #13726: the ufo `URL.searchParams` mutant.
        (
            "typeof value === \"string\" ? value : JSON.stringify(value),",
            "true ? value : JSON.stringify(value),",
            Some(("typeof value === \"string\"", true)),
        ),
        // The other direction: the edit writes the condition.
        (
            "return false ? a : b;",
            "return ready ? a : b;",
            Some(("ready", false)),
        ),
        ("if (x > 0) {", "if (true) {", Some(("x > 0", true))),
        (
            "} else if (door.open) {",
            "} else if (false) {",
            Some(("door.open", false)),
        ),
        (
            "while (queue.length) {",
            "while (false) {",
            Some(("queue.length", false)),
        ),
        (
            "return n + (flag && n > 2 ? 1 : 0);",
            "return n + (true && n > 2 ? 1 : 0);",
            Some(("flag", true)),
        ),
        ("if (a || b.ok) {", "if (a || true) {", Some(("b.ok", true))),
        (
            "return (a && b) ? 1 : 2;",
            "return (a && true) ? 1 : 2;",
            Some(("b", true)),
        ),
        (
            "return !(a && b);",
            "return !(a && false);",
            Some(("b", false)),
        ),
        // An `&&` / `||` chain in a value position returns the operand's
        // value, not its truth (#18632 review): not a condition.
        ("return a || b.ok;", "return a || true;", None),
        (
            "return name || fallback.label;",
            "return name || true;",
            None,
        ),
        ("return user && user.name;", "return user && true;", None),
        ("const v = a && b;", "const v = a && true;", None),
        ("return c ? x && y : z;", "return c ? x && true : z;", None),
        ("f(a || b);", "f(a || true);", None),
        (
            "return !user.admin;",
            "return !false;",
            Some(("user.admin", false)),
        ),
        (
            "const v = paid ? 1 : 2;",
            "const v = true ? 1 : 2;",
            Some(("paid", true)),
        ),
        // Not a condition position: an argument, an assignment, a return,
        // a comparison operand or an operand of a tighter operator.
        (
            "out.push(format(value, strict));",
            "out.push(format(value, true));",
            None,
        ),
        ("const strict = mode === 'x';", "const strict = true;", None),
        ("return isOpen(door);", "return true;", None),
        // A condition whose evaluation changes state is not one the edit
        // only skips (#18632 review): `++n ? n : 0` returns 2 for 1 before
        // and 1 after, though the condition is truthy on both versions.
        ("return ++n ? n : 0;", "return true ? n : 0;", None),
        ("return n-- ? n : 0;", "return true ? n : 0;", None),
        ("if (isOpen(door)) {", "if (true) {", None),
        ("if (it.next().done) {", "if (false) {", None),
        ("while (await ready) {", "while (true) {", None),
        ("return new Flag() ? 1 : 2;", "return true ? 1 : 2;", None),
        ("return tag`x` ? 1 : 2;", "return true ? 1 : 2;", None),
        // Grouping parentheses and `typeof (x)` are not calls.
        ("if ((a || b)) {", "if (true) {", Some(("(a || b)", true))),
        (
            "return typeof (x) === 'string' ? 1 : 2;",
            "return true ? 1 : 2;",
            Some(("typeof (x) === 'string'", true)),
        ),
        (
            "return x === y ? 1 : 2;",
            "return x === true ? 1 : 2;",
            None,
        ),
        ("return a + b ? 1 : 2;", "return a + true ? 1 : 2;", None),
        // `c?.x` and `c ?? d` are not conditionals.
        ("return c?.x;", "return true?.x;", None),
        ("return c ?? d;", "return true ?? d;", None),
        // A literal condition is the same for every input, and a span that
        // cuts a literal or holds a looser operator is not one operand.
        ("return false ? a : b;", "return true ? a : b;", None),
        ("return 'x' ? a : b;", "return true ? a : b;", None),
        ("log('if (x) {');", "log('if (true) {');", None),
        ("return a ? b : c ? d : e;", "return true ? d : e;", None),
        ("if (ok) {", "if (trueish) {", None),
    ] {
        assert_eq!(
            ts_collapsed_condition(old, new)
                .as_ref()
                .map(|collapsed| (collapsed.condition.as_str(), collapsed.literal)),
            found,
            "{old} -> {new}"
        );
    }
}

#[test]
fn grouped_assignments_and_optional_calls_are_not_pure_conditions() {
    let collapsed = "return true ? a : b;";
    for op in [
        "=", "+=", "-=", "*=", "/=", "%=", "**=", "<<=", ">>=", ">>>=", "&=", "|=", "^=", "&&=",
        "||=", "??=",
    ] {
        for condition in [format!("(x {op} y)"), format!("(flag || (x{op}y))")] {
            let original = format!("return {condition} ? a : b;");
            assert_eq!(
                ts_collapsed_condition(&original, collapsed),
                None,
                "{condition}"
            );
            assert_eq!(
                ts_collapsed_condition(collapsed, &original),
                None,
                "{condition}"
            );
        }
    }
    for condition in ["next?.()", "obj.next?. /* trivia */ ()", "((next?.()))"] {
        let original = format!("return {condition} ? a : b;");
        assert_eq!(
            ts_collapsed_condition(&original, collapsed),
            None,
            "{condition}"
        );
    }
    for condition in [
        "x == y",
        "x === y",
        "x != y",
        "x !== y",
        "x <= y",
        "x >= y",
        "(a || b)",
        "(x => x)",
        "obj?.ready",
        "x === 'a=b'",
        "x /* next?.() */ === y",
    ] {
        let original = format!("return {condition} ? a : b;");
        assert!(
            ts_collapsed_condition(&original, collapsed).is_some(),
            "{condition}"
        );
    }
}

#[test]
fn collapsed_condition_limitation_names_the_input_side_it_needs() -> Result<(), String> {
    let collapsed = CollapsedCondition {
        condition: "typeof value === \"string\"".to_string(),
        literal: true,
        introduced: false,
    };
    let text = collapsed.limitation("searchParams");
    assert!(
        text.contains("replaces the condition `typeof value === \"string\"` with `true`"),
        "{text}"
    );
    assert!(
        text.contains(
            "Add a case whose input makes `typeof value === \"string\"` false and whose expected result differs between the two branches"
        ),
        "{text}"
    );
    // The reverse edit names the literal the old line held (#18632 review).
    let introduced = ts_collapsed_condition("return false ? a : b;", "return ready ? a : b;")
        .ok_or("the reverse edit is read".to_string())?;
    assert!(
        introduced.introduced && !introduced.literal,
        "{introduced:?}"
    );
    let text = introduced.limitation("pick");
    assert!(
        text.contains("replaces `false` with the condition `ready`"),
        "{text}"
    );
    assert!(
        text.contains("Add a case whose input makes `ready` true"),
        "{text}"
    );
    let forward = ts_collapsed_condition("return ready ? a : b;", "return false ? a : b;")
        .ok_or("the forward edit is read".to_string())?;
    assert!(!forward.introduced, "{forward:?}");
    Ok(())
}
