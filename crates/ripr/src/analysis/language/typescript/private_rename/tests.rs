#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! #20251: which renames of an unexported TypeScript name are established.

use super::super::super::private_rename::tests::line_by_line_diff;
use super::*;

/// Lines read as rename-only when `before` has `OLD` respelled to `NEW`
/// throughout.
fn renamed(path: &str, before: &str) -> BTreeSet<usize> {
    lines(path, before, &before.replace("OLD", "NEW"))
}

fn lines(path: &str, before: &str, after: &str) -> BTreeSet<usize> {
    let changed = line_by_line_diff(path, before, after);
    private_rename_lines(&changed, &changed.aligned_counterparts(), Some(after))
}

const VALUE: &str = "\
const OLD = /^x/;
export function use(a: string): string {
  return a.replace(OLD, \"\") + { [`${OLD}`]: OLD }.toString();
}
";

const FUNCTION: &str = "\
export const twice = (n: number) => OLD(n) + OLD(n);
function OLD(n: number): number {
  return n > 0 ? OLD(n - 1) : 0;
}
";

#[test]
fn an_unexported_value_or_function_and_its_uses_are_rename_only() {
    assert_eq!(renamed("a.ts", VALUE), BTreeSet::from([1, 3]));
    assert_eq!(renamed("a.ts", FUNCTION), BTreeSet::from([1, 2, 3]));
    let arrow = "const OLD = (n: number) => n + 1;\nexport const x = OLD(2);\n";
    assert_eq!(renamed("a.ts", arrow), BTreeSet::from([1, 2]));
    assert_eq!(
        renamed("a.js", "let OLD = 1;\nexport const x = () => OLD++;\n"),
        BTreeSet::from([1, 2])
    );
}

#[test]
fn a_line_that_changes_more_than_the_name_stays_probed() {
    let after = VALUE.replace("OLD", "NEW").replace("a.replace", "a.split");
    assert_eq!(lines("a.ts", VALUE, &after), BTreeSet::from([1]));
    let after = VALUE.replace("OLD", "NEW").replace("/^x/", "/^y/");
    assert!(lines("a.ts", VALUE, &after).is_empty());
}

#[test]
fn a_name_whose_spelling_may_be_read_stays_probed() {
    let cases = [
        (
            "an exported value",
            "export const OLD = 1;\nexport const x = OLD;\n",
        ),
        (
            "an export specifier",
            "const OLD = 1;\nexport { OLD };\nconst x = OLD;\n",
        ),
        (
            "a renaming export",
            "const OLD = 1;\nexport { OLD as y };\nconst x = OLD;\n",
        ),
        (
            "a script's global",
            "const OLD = 1;\nfunction use() { return OLD; }\n",
        ),
        (
            "a shorthand property",
            "const OLD = 1;\nexport const x = { OLD };\n",
        ),
        (
            "a property key",
            "const OLD = 1;\nexport const x = { OLD: OLD };\n",
        ),
        (
            "a member",
            "const OLD = 1;\nexport const x = (o: any) => o.OLD + OLD;\n",
        ),
        (
            "a destructured member",
            "const OLD = 1;\nexport const x = ({ OLD }: any) => OLD;\n",
        ),
        (
            "a string",
            "const OLD = 1;\nexport const x = \"OLD\" + OLD;\n",
        ),
        (
            "a template's text",
            "const OLD = 1;\nexport const x = `OLD ${OLD}`;\n",
        ),
        (
            "eval",
            "const OLD = 1;\nexport const x = (s: string) => OLD + eval(s);\n",
        ),
        (
            "a function passed as a value",
            "function OLD() {}\nexport const x = [1].map(OLD);\n",
        ),
        (
            "an arrow passed as a value",
            "const OLD = () => 1;\nexport const x = [1].map(OLD);\n",
        ),
        (
            "a parenthesized arrow",
            "const OLD = (() => 1);\nexport const x = [1].map(OLD);\n",
        ),
        (
            "a class value",
            "const OLD = class {};\nexport const x = new OLD();\n",
        ),
        ("a class", "class OLD {}\nexport const x = new OLD();\n"),
        (
            "a shadowing parameter",
            "const OLD = 1;\nexport const x = (OLD: number) => OLD;\n",
        ),
        (
            "a nested binding",
            "export function f() {\n  const OLD = 1;\n  return OLD;\n}\n",
        ),
        ("a var", "var OLD = 1;\nexport const x = OLD;\n"),
        (
            "a function assigned later",
            "let OLD: any = null;\nOLD = () => 1;\nexport const x = [1].map(OLD);\n",
        ),
        (
            "a function assigned if unset",
            "let OLD: any = null;\nOLD ||= function () {};\nexport const x = [1].map(OLD);\n",
        ),
        (
            "a function as a pattern default",
            "let OLD: any = null;\n[OLD = () => 1] = y;\nexport const x = OLD;\n",
        ),
        (
            "a destructuring assignment",
            "let OLD: any = 1;\n({ OLD } = y);\nexport const x = OLD;\n",
        ),
        (
            "a label",
            "const OLD = 1;\nOLD: for (;;) { break OLD; }\nexport const x = OLD;\n",
        ),
        (
            "a regular expression",
            "const OLD = 1;\nexport const x = [OLD, /OLD/];\n",
        ),
        (
            "an escaped export",
            "const OLD = 1;\nexport const x = OLD;\nexport { O\\u004CD };\n",
        ),
        (
            "an escaped use of the new name",
            "const OLD = parseInt;\nexport const x = OLD('3');\nexport const y = N\\u0045W('3.5');\n",
        ),
        ("a broken file", "const OLD = 1;\nexport const x = OLD +;\n"),
    ];
    let quiet = cases
        .into_iter()
        .map(|(case, before)| (case, renamed("a.ts", before)))
        .filter(|(_, lines)| !lines.is_empty())
        .collect::<Vec<_>>();
    assert_eq!(quiet, Vec::new());
    for markup in [
        "<p>OLD {OLD}</p>",
        "<OLD />",
        "<p>{OLD}</p>",
        "<p OLD={OLD} />",
    ] {
        let before = format!("function OLD() {{ return 1; }}\nexport const x = () => {markup};\n");
        assert!(renamed("a.tsx", &before).is_empty(), "{markup}");
        let value = before.replace("function OLD() { return 1; }", "const OLD = 1;");
        let quiet = ["<OLD />", "<p>{OLD}</p>"].contains(&markup);
        assert_eq!(!renamed("a.tsx", &value).is_empty(), quiet, "{markup}");
    }
    // `<old />` is an element of that name, no longer the value.
    let tag = "const OLD = f();\nexport const x = () => <OLD />;\n";
    assert!(lines("a.tsx", tag, &tag.replace("OLD", "old")).is_empty());
}

#[test]
fn a_jsx_factory_stays_probed() {
    let before = "const OLD = create();\nexport const y = () => <div />;\n";
    // `dom` may be the `jsxFactory` in tsconfig: nothing here uses it.
    for (from, to) in [("React", "R"), ("hh", "h"), ("jsx", "j"), ("dom", "d")] {
        let (old, new) = (before.replace("OLD", from), before.replace("OLD", to));
        assert!(lines("a.tsx", &old, &new).is_empty(), "{from} -> {to}");
    }
}

#[test]
fn a_name_that_existed_or_still_exists_stays_probed() {
    let existed = format!("{VALUE}export const NEW = 1;\n");
    assert!(renamed("a.ts", &existed).is_empty());
    let kept = format!("{}// OLD\n", VALUE.replace("OLD", "NEW"));
    assert!(lines("a.ts", &format!("{VALUE}// OLD\n"), &kept).is_empty());
}
