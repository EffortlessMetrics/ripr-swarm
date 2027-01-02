use super::typescript_restyled_lines;
use std::path::Path;

/// The restyled lines of `new` and of `old`.
fn lines(new: &str, old: &str) -> (Vec<usize>, Vec<usize>) {
    let lines = typescript_restyled_lines(Path::new("a.tsx"), new, old);
    (
        lines.new.into_iter().collect(),
        lines.old.into_iter().collect(),
    )
}

/// A file whose first line is the body of a function, on one line where the
/// case allows it.
fn function(body: &str) -> String {
    format!("function f(n: number, x: any) {{ {body} }}\n")
}

const SAME: &[(&str, &str)] = &[
    // What a formatter changes.
    ("return 'a' + n", "return \"a\" + n;"),
    ("return (n * 2);", "return n * 2;"),
    ("return Math.max(n, 2)", "return Math.max(\nn,\n2,\n);"),
    ("return x.map(a => a)", "return x.map((a) => a);"),
    ("return n + 100000", "return n + 100_000"),
    ("return <b> a </b>", "return (\n<b> a </b>\n);"),
    ("return <b>a c</b>", "return <b>\n  a\n  c\n</b>;"),
    // What a style rule changes.
    ("if (n) return 1; return 2", "if (n) { return 1; } return 2"),
    ("while (n) n--;", "while (n) { n--; }"),
    (
        "if (n) { return 1; } else { return 2; }",
        "if (n) { return 1; } return 2;",
    ),
    (
        "if (n) { g(); } else { if (x) { h(); } }",
        "if (n) { g(); } else if (x) { h(); }",
    ),
    (
        "return x.map((a) => { return a; })",
        "return x.map((a) => a)",
    ),
    (
        "return x.map((a) => { return { a }; })",
        "return x.map((a) => ({ a }))",
    ),
    ("return { n: n }", "return { n }"),
    ("const { n: n } = x; return n", "const { n } = x; return n"),
    ("return { 'a': n }", "return { a: n }"),
    ("let v = n; return v", "const v = n; return v"),
];

const DIFFERENT: &[(&str, &str)] = &[
    ("return 1", "return '1'"),
    ("return n == 1", "return n === 1"),
    ("return (n + 1) * 2", "return n + 1 * 2"),
    ("return x.map((a) => { a; })", "return x.map((a) => a)"),
    ("return { ['a']: n }", "return { a: n }"),
    ("return { 'a-b': n }", "return { a: n }"),
    ("return { __proto__: __proto__ }", "return { __proto__ }"),
    ("let v = n; v++; return v", "const v = n; v++; return v"),
    (
        "let v = n; [v] = x; return v",
        "const v = n; [v] = x; return v",
    ),
    (
        "let v = n; ({ v } = x); return v",
        "const v = n; ({ v } = x); return v",
    ),
    ("let v; return v", "var v; return v"),
    ("if (n) { g(); } else { h(); }", "if (n) { g(); } h();"),
    (
        "if (n) { return 1; } else { const v = 2; g(v); } h();",
        "if (n) { return 1; } const v = 2; g(v); h();",
    ),
    ("return <b> a </b>", "return <b>a</b>"),
    ("return <b>a{' '}</b>", "return <b>a</b>"),
    ("return n as any", "return n"),
];

#[test]
fn two_ways_to_write_the_same_name_every_line() {
    for (one, other) in SAME {
        for (new, old) in [(one, other), (other, one)] {
            let (new, old) = (function(new), function(old));
            let (new_lines, old_lines) = lines(&new, &old);
            assert_eq!(new_lines.len(), new.lines().count(), "{new}{old}");
            assert_eq!(old_lines.len(), old.lines().count(), "{new}{old}");
        }
    }
}

#[test]
fn a_change_of_meaning_is_not_named() {
    for (one, other) in DIFFERENT {
        for (new, old) in [(one, other), (other, one)] {
            let (new, old) = (function(new), function(old));
            assert_eq!(lines(&new, &old), (vec![], vec![]), "{new}{old}");
        }
    }
}

#[test]
fn an_edit_beside_a_rewrite_keeps_its_own_line() {
    let old = "import a from 'a'\n\nclass C {\n  f(n) {\n    const v = 'x'\n    if (n > 5) {\n      return 'y'\n    }\n    return v\n  }\n}\n";
    // The limit, a new import and a new method are real, the quotes are not.
    let new = "import a from \"a\";\nimport b from \"b\";\n\nclass C {\n  f(n) {\n    const v = \"x\";\n    if (n > 6) {\n      return \"y\";\n    }\n    return v;\n  }\n  g() {}\n}\n";
    let (added, removed) = lines(new, old);
    assert_eq!(added, [1, 6, 8, 10]);
    assert_eq!(removed, [1, 5, 7, 9]);

    // Two statements on one line, one of them edited.
    let (added, _) = lines("g(\"a\"); h(2);\n", "g('a'); h(1);\n");
    assert_eq!(added, Vec::<usize>::new());

    // A file that does not parse, or whose directives changed.
    assert_eq!(lines("g(\"a\");\n", "g('a'); )\n"), (vec![], vec![]));
    let strict = "\"use strict\";\ng(\"a\");\n";
    assert_eq!(lines(strict, "g('a');\n"), (vec![], vec![]));
}
