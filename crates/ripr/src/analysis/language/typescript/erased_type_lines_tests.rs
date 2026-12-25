use super::erased_type_lines::{ErasedTypeLines, erased_type_lines};
use super::*;

/// The changed file for `old` to `new`, with the changed lines given as
/// 1-based numbers on each side, and the lines read as holding no runtime
/// change.
fn read(path: &str, old: &str, removed: &[usize], new: &str, added: &[usize]) -> ErasedTypeLines {
    let line =
        |source: &str, number: usize, new_side_line: usize| crate::analysis::diff::ChangedLine {
            line: number,
            new_side_line,
            text: source
                .lines()
                .nth(number - 1)
                .unwrap_or_default()
                .to_string(),
        };
    let changed = ChangedFile {
        path: PathBuf::from(path),
        added_lines: added.iter().map(|n| line(new, *n, *n)).collect(),
        removed_lines: removed.iter().map(|n| line(old, *n, *n)).collect(),
    };
    erased_type_lines(&changed, new)
}

fn erased(removed: &[usize], added: &[usize]) -> ErasedTypeLines {
    ErasedTypeLines {
        added: added.iter().copied().collect(),
        removed: removed.iter().copied().collect(),
    }
}

/// One changed line 2 in a wrapped signature: whether it holds no runtime
/// change.
fn parameter_line_is_erased(old_line: &str, new_line: &str) -> bool {
    let source = |line: &str| {
        format!(
            "export function pack(\n{line}\n  n: number,\n): number {{\n  return version + n;\n}}\n"
        )
    };
    read("src/m.ts", &source(old_line), &[2], &source(new_line), &[2]) == erased(&[2], &[2])
}

#[test]
fn a_type_edit_on_a_wrapped_parameter_line_is_erased() {
    for (old, new) in [
        ("  version: 0x30 | 0x50,", "  version: 0x30 | 0x50 | 0x70,"),
        ("  version: number,", "  version: number | 112,"),
        ("  version: number,", "  version?: number,"),
        ("  version,", "  version: number,"),
        ("  version: A = 1,", "  version: B = 1,"),
        ("  { a, b }: { a: A; b: B },", "  { a, b }: Pair<string>,"),
        ("  cb: (x: number) => void,", "  cb: (x: string) => number,"),
        ("  version = one as A,", "  version = one as unknown as B,"),
        ("  version = one!,", "  version = one satisfies B,"),
    ] {
        assert!(parameter_line_is_erased(old, new), "{old} -> {new}");
    }
}

#[test]
fn a_runtime_edit_on_a_wrapped_parameter_line_keeps_its_probe() {
    for (old, new) in [
        ("  version: number = 1,", "  version: number | string = 2,"),
        ("  version: number,", "  version: number = 1,"),
        ("  version: number,", "  release: number,"),
        ("  version: number,", "  ...version: number[],"),
        ("  version = make<A>(),", "  version = make<B>(),"),
        ("  version = one as A,", "  version = two as A,"),
        ("  { a, b }: Pair,", "  { a, b = 1 }: Pair,"),
        ("  version: number, // one", "  version: string, // two"),
    ] {
        assert!(!parameter_line_is_erased(old, new), "{old} -> {new}");
    }
}

#[test]
fn a_union_member_on_its_own_line_is_erased() {
    let two = "export function pack(\n  version:\n    | 0x30\n    | 0x50,\n  n: number,\n) {\n  return version + n;\n}\n";
    let three = "export function pack(\n  version:\n    | 0x30\n    | 0x50\n    | 0x70,\n  n: number,\n) {\n  return version + n;\n}\n";
    assert_eq!(
        read("src/m.ts", two, &[4], three, &[4, 5]),
        erased(&[4], &[4, 5])
    );
    assert_eq!(
        read("src/m.ts", three, &[4, 5], two, &[4]),
        erased(&[4, 5], &[4])
    );
    // A pure insertion and a pure deletion inside the union.
    let first = three.replacen("    | 0x30\n", "", 1);
    assert_eq!(
        read("src/m.ts", &first, &[], three, &[3]),
        erased(&[], &[3])
    );
    assert_eq!(
        read("src/m.ts", three, &[3], &first, &[]),
        erased(&[3], &[])
    );
}

#[test]
fn a_signature_a_longer_type_wrapped_is_erased() {
    let one = "export function pack(version: 0x30, n = 1): number {\n  return version + n;\n}\n";
    let wrapped = "export function pack(\n  version: 0x30 | 0x50,\n  n = 1,\n): number {\n  return version + n;\n}\n";
    assert_eq!(
        read("src/m.ts", one, &[1], wrapped, &[1, 2, 3, 4]),
        erased(&[1], &[1, 2, 3, 4])
    );
    let other_default = wrapped.replace("n = 1", "n = 2");
    assert_eq!(
        read("src/m.ts", one, &[1], &other_default, &[1, 2, 3, 4]),
        ErasedTypeLines::default()
    );
}

#[test]
fn each_block_is_judged_on_its_own() {
    let old = "export function f(\n  a: A,\n  b: B,\n) {\n  return a + b;\n}\n";
    let new = "export function f(\n  a: C,\n  b: B,\n) {\n  return a - b;\n}\n";
    assert_eq!(
        read("src/m.ts", old, &[2, 5], new, &[2, 5]),
        erased(&[2], &[2])
    );
}

/// Two statements that lose their line break are not the same program, and a
/// space at the end of a template line is content.
#[test]
fn text_outside_a_signature_is_compared_line_by_line() {
    let old = "export function f(a) {\n  return\n    (a as A);\n}\n";
    let new = "export function f(a) {\n  return (a as B);\n}\n";
    assert_eq!(
        read("src/m.ts", old, &[2, 3], new, &[2]),
        ErasedTypeLines::default()
    );
    let old = "export function f(a) {\n  return `\n${a as A}\n`;\n}\n";
    let new = "export function f(a) {\n  return `\n${a as B} \n`;\n}\n";
    assert_eq!(
        read("src/m.ts", old, &[3], new, &[3]),
        ErasedTypeLines::default()
    );
}

#[test]
fn decorators_javascript_and_unread_files_keep_their_probe() {
    let old = "export class A {\n  f(\n    a: B,\n  ) {}\n}\n";
    let new = old.replace("a: B", "a: C");
    assert_eq!(read("src/m.ts", old, &[3], &new, &[3]), erased(&[3], &[3]));
    let decorated = |source: &str| source.replace("export class", "@Injectable() export class");
    assert_eq!(
        read("src/m.ts", &decorated(old), &[3], &decorated(&new), &[3]),
        ErasedTypeLines::default()
    );
    assert_eq!(
        read("src/m.js", old, &[3], &new, &[3]),
        ErasedTypeLines::default()
    );
    let broken = new.replace(") {}", ") {");
    assert_eq!(
        read("src/m.ts", old, &[3], &broken, &[3]),
        ErasedTypeLines::default()
    );
}
