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
    erased_syntax_edit(&changed, new)
}

/// Runs the guard on a diff written as hunk rows: ` ` kept, `-` removed,
/// `+` added.
fn hunk(rows: &[&str]) -> ErasedEdit {
    let (mut old, mut new) = (0, 0);
    let (mut added, mut removed, mut source) = (Vec::new(), Vec::new(), String::new());
    for row in rows {
        let (mark, text) = row.split_at(1);
        let changed = |line: usize| ChangedLine {
            line,
            new_side_line: new + 1,
            text: text.to_string(),
        };
        match mark {
            "-" => {
                old += 1;
                removed.push(changed(old));
                continue;
            }
            "+" => added.push(changed(new + 1)),
            _ => old += 1,
        }
        new += 1;
        source.push_str(text);
        source.push('\n');
    }
    let changed = ChangedFile {
        path: PathBuf::from("src/t.ts"),
        added_lines: added,
        removed_lines: removed,
    };
    erased_syntax_edit(&changed, &source)
}

fn kept_everything(result: &ErasedEdit) -> bool {
    !result.whole_file && result.added_lines.is_empty() && result.removed_lines.is_empty()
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
        (
            "namespace N {\n  @d\n  export class C {}\n}\nexport const y = x!;\n",
            "namespace N {\n  @d\n  export class C {}\n}\nexport const y = x;\n",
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
        "import x = require('a');\n\nexport const y = x!;\n",
        "import x = require('b');\n\nexport const y = x;\n",
    );
    assert!(!result.whole_file);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [3]);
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
fn only_a_run_without_another_change_is_dropped() {
    let old = "export function f(n?: number) {\n  const a = n! + 1\n  const b = a + 1\n  return b as any\n}\n";
    let new =
        "export function f(n?: number) {\n  const a = n + 1\n  const b = a + 2\n  return b\n}\n";
    let result = edit("src/t.ts", old, new);
    assert!(!result.whole_file);
    // Lines 2 and 3 are one run, so the `!` beside the changed sum stays too.
    assert!(result.added_lines.is_empty());

    let result = hunk(&[
        " export function f(n?: number) {",
        "-  const a = n! + 1",
        "+  const a = n + 1",
        "   const b = a + 1",
        "-  return b + 1",
        "+  return b + 2",
        " }",
    ]);
    assert!(!result.whole_file);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [2]);
    assert_eq!(result.removed_lines.into_iter().collect::<Vec<_>>(), [2]);
}

/// A line of the run that is never probed carries the change.
#[test]
fn a_run_that_brings_code_to_life_keeps_its_probe() {
    assert!(kept_everything(&hunk(&[
        " export function f(v?: number) {",
        "-  /*",
        "-  g(v!);",
        "-  */",
        "+  g(v);",
        " }",
    ])));
    assert!(kept_everything(&hunk(&[
        " export function f(v?: number) {",
        "   if (v) {",
        "     h();",
        "-  } else {",
        "-    g(v!);",
        "+  }",
        "+    g(v);",
        "   }",
        " }",
    ])));
    assert!(kept_everything(&hunk(&[
        " export function f(v?: number) {",
        "   if (v) {",
        "     h();",
        "-  } else {",
        "-    g(v!);",
        "+    g(v);",
        "   }",
        " }",
    ])));
    // The comment opener goes in one run and the `!` in another.
    assert!(kept_everything(&hunk(&[
        " export function f(v?: number) {",
        "-  /*",
        "   h();",
        "-  g(v!);",
        "+  g(v);",
        "   // */",
        " }",
    ])));
}

#[test]
fn uneven_runs_are_read_whole() {
    // Three lines into one, beside a real change.
    let result = hunk(&[
        " export function f(n: any) {",
        "-  const a = g(",
        "-    n as number,",
        "-  )",
        "+  const a = g(n)",
        "   h()",
        "-  return 1",
        "+  return 2",
        " }",
    ]);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [2]);
    assert_eq!(
        result.removed_lines.into_iter().collect::<Vec<_>>(),
        [2, 3, 4]
    );
    // A pure insertion and a pure deletion of type arguments.
    let inserted = hunk(&[
        " export const m = () => new Map<",
        "   string,",
        "+  number,",
        "+  // the value",
        " >()",
        "-export const one = 1",
        "+export const one = 2",
    ]);
    assert!(
        kept_everything(&inserted),
        "two arguments on one side only is a type edit"
    );
    let inserted = hunk(&[
        " export const m = () => f",
        "+  <",
        "+    number>",
        "   (1)",
        " export const k = 0",
        "-export const one = 1",
        "+export const one = 2",
    ]);
    assert_eq!(
        inserted.added_lines.iter().copied().collect::<Vec<_>>(),
        [2, 3]
    );
    let deleted = hunk(&[
        " export const m = () => f",
        "-  <",
        "-    number>",
        "   (1)",
        " export const k = 0",
        "-export const one = 1",
        "+export const one = 2",
    ]);
    assert!(deleted.added_lines.is_empty());
    assert_eq!(
        deleted.removed_lines.into_iter().collect::<Vec<_>>(),
        [2, 3]
    );
    // Inserted code is no erased syntax, with or without a cast in it.
    assert!(kept_everything(&hunk(&[
        " export function f(n: any) {",
        "+  g(n as number)",
        "+  g(n!)",
        "   return 1",
        " }",
    ])));
}

#[test]
fn a_blank_line_in_the_run_goes_with_the_cast() {
    let result = hunk(&[
        " export function f(n: any) {",
        "-  g(n as number)",
        "-",
        "+  g(n as any)",
        "   h()",
        "-  return 1",
        "+  return 2",
        " }",
    ]);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [2]);
    assert_eq!(result.removed_lines.into_iter().collect::<Vec<_>>(), [2, 3]);
}

#[test]
fn a_cast_line_of_a_longer_expression_and_crlf_are_read() {
    let old = "export function f(n: any) {\r\n  return (\r\n    n as number\r\n  ) + [\r\n    0,\r\n    1,\r\n  ][1];\r\n}\r\n";
    let new = old.replace("as number", "as any");
    assert!(edit("src/t.ts", old, &new).whole_file);
    let other = new.replace("    1,", "    2,");
    let result = edit("src/t.ts", old, &other);
    assert_eq!(result.added_lines.into_iter().collect::<Vec<_>>(), [3]);
}
