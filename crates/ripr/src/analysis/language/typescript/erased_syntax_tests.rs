#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
//! Tests for edits of erased syntax inside an expression (#20897).

use super::erased_syntax::{ErasedEdit, erased_syntax_edit};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use std::path::PathBuf;

/// Runs the guard on two versions of a file with the same number of lines.
fn edit(file: &str, old: &str, new: &str) -> ErasedEdit {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for (index, (before, after)) in old.lines().zip(new.lines()).enumerate() {
        if before != after {
            for (into, text) in [(&mut removed, before), (&mut added, after)] {
                into.push(ChangedLine {
                    line: index + 1,
                    new_side_line: index + 1,
                    text: text.to_string(),
                });
            }
        }
    }
    let changed = ChangedFile {
        path: PathBuf::from(file),
        added_lines: added,
        removed_lines: removed,
    };
    erased_syntax_edit(&changed, new, &changed.aligned_counterparts())
}

fn body(line: &str) -> String {
    format!("export function f(n: any, s: any, xs: number[], a?: any) {{\n  {line}\n}}\n")
}

#[test]
fn edits_of_erased_expression_syntax_emit_the_same_javascript() {
    for (old, new) in [
        ("return n! + 1", "return n + 1"),
        ("return (n + 1) as any", "return n + 1"),
        ("return s as string", "return s as any"),
        (
            "return undefined as any;",
            "return undefined as unknown as any;",
        ),
        ("return undefined as any;", "return undefined;"),
        ("return { kind: 'a' };", "return { kind: 'a' as const };"),
        ("return { n };", "return { n } satisfies { n: number };"),
        (
            "return Array.from<unknown>(xs);",
            "return Array.from<any>(xs);",
        ),
        ("return new Map();", "return new Map<number, number>();"),
        (
            "if ((n as number) > 1) return 1;",
            "if ((n as any) > 1) return 1;",
        ),
        ("return a?.b!;", "return a?.b;"),
        ("return a?.b!.c;", "return a?.b.c;"),
        ("return <string>s;", "return s;"),
        ("return tag<string>`x`;", "return tag`x`;"),
        (
            "class C extends B<string> {}",
            "class C extends B<number> {}",
        ),
    ] {
        let result = edit("src/t.ts", &body(old), &body(new));
        assert!(result.whole_file, "{old} -> {new}");
        assert!(result.added_lines.contains(&2), "{old} -> {new}");
    }
}

/// Each of these changes the emitted JavaScript.
#[test]
fn edits_that_reach_the_output_keep_their_probe() {
    for (old, new) in [
        ("return { kind: 'a' };", "return { kind: 'b' as const };"),
        ("return n! + 1", "return !n + 1"),
        ("return n != 1", "return n !== 1"),
        ("return (n + 1) as any * 2", "return n + 1 * 2"),
        ("return n as number + 1", "return n as number + 2"),
        ("return (a?.b as any).c", "return a?.b.c"),
        ("return (a?.b)!.c", "return a?.b.c"),
        ("return 'n!'", "return 'n'"),
        ("return `x as ${n}`", "return `x ${n}`"),
        ("return /a!/.source", "return /a/.source"),
        ("return n /* as any */ + 1", "return n + 2 /* as any */"),
        ("const as = n; return as + 1", "const as = n; return as + 2"),
        (
            "const x = n! as any; return 1",
            "const x = n! as any; return 2",
        ),
        ("let x: any = n!; return x", "let x: any = n; return n"),
        ("enum E { A = 1 as number }", "enum E { A = 2 as number }"),
        ("enum E { A = 'a' as any }", "enum E { A = 'a' }"),
        (
            "namespace N { export const x = n!; }",
            "namespace N { export const x = !n; }",
        ),
        ("return n as any", "return n as any; s!.go()"),
    ] {
        let result = edit("src/t.ts", &body(old), &body(new));
        assert!(!result.whole_file, "{old} -> {new}");
        assert!(result.added_lines.is_empty(), "{old} -> {new}");
    }
    // These emit code of their own.
    for (old, new) in [
        (
            "export class C {\n  constructor(x: any) {}\n}\n",
            "export class C {\n  constructor(private x: any) {}\n}\n",
        ),
        (
            "@d\nexport class C {\n  f(n: any) { return n!; }\n}\n",
            "@d\nexport class C {\n  f(n: any) { return n; }\n}\n",
        ),
    ] {
        let result = edit("src/t.ts", old, new);
        assert!(result.added_lines.is_empty(), "{old} -> {new}");
    }
}

/// The `import x = require()` line emits code, so only the `!` line goes.
#[test]
fn an_import_equals_edit_keeps_its_line() {
    let result = edit(
        "src/t.ts",
        "import x = require('a');\nexport const y = x!;\n",
        "import x = require('b');\nexport const y = x;\n",
    );
    assert!(!result.whole_file);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [2]);
}

/// Re-indented lines that hold `!==` or `<` are not an edit of erased syntax:
/// the rules for moved lines decide them.
#[test]
fn a_line_that_only_moved_is_not_read_as_erased_syntax() {
    let old =
        "export function f(a: any, b: any) {\n  if (a !== b) {\n    return 1\n  }\n  return 2\n}\n";
    let new = "export function f(a: any, b: any) {\n    if (a !== b) {\n    return 3\n  }\n  return 2\n}\n";
    let result = edit("src/t.ts", old, new);
    assert!(!result.whole_file);
    assert!(result.added_lines.is_empty());
    let layout = edit("src/t.ts", &body("return n! + 1"), &body("return  n! + 1"));
    assert!(!layout.whole_file);
    assert!(layout.added_lines.is_empty());
}

#[test]
fn plain_javascript_is_never_read_this_way() {
    for (old, new) in [
        ("return n + 1", "return !n + 1"),
        ("return a < b > (c)", "return a(c)"),
        ("return satisfies + 1", "return satisfies + 2"),
        ("return n! + 1", "return n + 1"),
    ] {
        for file in ["src/t.js", "src/t.jsx"] {
            let result = edit(file, &body(old), &body(new));
            assert!(result.added_lines.is_empty(), "{file}: {old} -> {new}");
        }
    }
}

#[test]
fn a_line_with_another_change_beside_it_keeps_only_that_other_line() {
    let old = "export function f(n?: number) {\n  const a = n! + 1\n  const b = a + 1\n  return b as any\n}\n";
    let new =
        "export function f(n?: number) {\n  const a = n + 1\n  const b = a + 2\n  return b\n}\n";
    let result = edit("src/t.ts", old, new);
    assert!(!result.whole_file);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [2, 4]);
}

#[test]
fn a_cast_line_of_a_longer_expression_and_crlf_are_read() {
    let old = "export function f(n: any) {\r\n  return (\r\n    n as number\r\n  ) + 1;\r\n}\r\n";
    let new = "export function f(n: any) {\r\n  return (\r\n    n as any\r\n  ) + 1;\r\n}\r\n";
    assert!(edit("src/t.ts", old, new).whole_file);
    let other = new.replace("+ 1", "+ 2");
    let result = edit("src/t.ts", old, &other);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [3]);
}
