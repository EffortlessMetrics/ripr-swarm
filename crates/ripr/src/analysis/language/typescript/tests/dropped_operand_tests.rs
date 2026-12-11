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
