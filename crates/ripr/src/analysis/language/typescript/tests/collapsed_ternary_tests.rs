//! #17759: the reader behind the collapsed-conditional rule. The production
//! `ripr check` path is pinned by
//! `crates/ripr/tests/typescript_collapsed_ternary.rs`.

use super::*;

#[test]
fn collapsed_ternary_reads_both_kept_arms_and_positions() {
    for (old, new, found) in [
        (
            "return proto ? proto + input : input;",
            "return input;",
            Some(("proto", false, "proto + input")),
        ),
        (
            "return proto ? proto + input : input;",
            "return proto + input;",
            Some(("proto", true, "input")),
        ),
        (
            "return defaultProto ? parseURL(defaultProto + input) : parsePath(input);",
            "return parsePath(input);",
            Some(("defaultProto", false, "parseURL(defaultProto + input)")),
        ),
        (
            "const v = a && b ? x : y;",
            "const v = y;",
            Some(("a && b", false, "x")),
        ),
        (
            "const f = (p) => p > 0 ? p : -p;",
            "const f = (p) => -p;",
            Some(("p > 0", false, "p")),
        ),
        (
            "return g(a ? b : c, d);",
            "return g(c, d);",
            Some(("a", false, "b")),
        ),
        // #20260: an optional parameter's `?` is not the conditional's.
        (
            "export const parse = (input: string, proto?: string): string => proto ? proto + input : input;",
            "export const parse = (input: string, proto?: string): string => input;",
            Some(("proto", false, "proto + input")),
        ),
        (
            "export function parse(input: string, proto?: string): string { return proto ? proto + input : input; }",
            "export function parse(input: string, proto?: string): string { return input; }",
            Some(("proto", false, "proto + input")),
        ),
        (
            "const f = (a?, b? = 1) => a ? a : b;",
            "const f = (a?, b? = 1) => b;",
            Some(("a", false, "a")),
        ),
        (
            "const f = (o: { a?: number }) => o.a ? 1 : 2;",
            "const f = (o: { a?: number }) => 2;",
            Some(("o.a", false, "1")),
        ),
        (
            "const f = (o: { a?; b? }, c: boolean) => c ? o : null;",
            "const f = (o: { a?; b? }, c: boolean) => null;",
            Some(("c", false, "o")),
        ),
        (
            "const f = (t: [string?, number?], c: boolean) => c ? t : null;",
            "const f = (t: [string?, number?], c: boolean) => null;",
            Some(("c", false, "t")),
        ),
        (
            "export function f(a?: number): number { return a; }",
            "export function f(a?: number): number { return 0; }",
            None,
        ),
        // A nested conditional in the consequent stays inside the arm.
        (
            "return a ? b ? 1 : 2 : 3;",
            "return 3;",
            Some(("a", false, "b ? 1 : 2")),
        ),
        // Whitespace inside a string literal is part of the value.
        (
            "return a ? \"a b\" : \"ab\";",
            "return \"ab\";",
            Some(("a", false, "\"a b\"")),
        ),
        (
            "return a ? `p ${`x y`}` : `p ${`xy`}`;",
            "return `p ${`xy`}`;",
            Some(("a", false, "`p ${`x y`}`")),
        ),
        (
            "return a ? /a b/.test(s) : /ab/.test(s);",
            "return /ab/.test(s);",
            Some(("a", false, "/a b/.test(s)")),
        ),
        (
            "return a ? \"it's x\" : \"it'sx\";",
            "return \"it'sx\";",
            Some(("a", false, "\"it's x\"")),
        ),
        (
            "return a  ?  b : c;",
            "return   c;",
            Some(("a", false, "b")),
        ),
        // Not a collapse: a replaced arm, equal arms, a literal condition,
        // an unrelated edit, or a conditional that is not a whole operand.
        ("return a ? b : c;", "return a ? b : d;", None),
        ("return a ? b : b;", "return b;", None),
        ("return a ? \"x y\" : \"x y\";", "return \"x y\";", None),
        ("return a ? b : \"x y\";", "return \"xy\";", None),
        ("return true ? a : b;", "return b;", None),
        ("return a ? b : c;", "return d;", None),
        ("return x || a ? b : c;", "return x || c;", None),
        ("return a?.b;", "return a;", None),
        ("return a ?? b;", "return a;", None),
        ("return a ? b : c;", "return a ? b : c;", None),
    ] {
        assert_eq!(
            ts_collapsed_ternary(old, new)
                .map(|found| (found.condition, found.kept_consequent, found.removed_arm))
                .as_ref()
                .map(|(c, k, r)| (c.as_str(), *k, r.as_str())),
            found,
            "{old} -> {new}"
        );
    }
}
