use super::bodiless_signature_lines;
use std::path::Path;

fn lines(file: &str, source: &str) -> Vec<(usize, usize)> {
    bodiless_signature_lines(Path::new(file), source)
}

#[test]
fn overloads_abstract_members_and_declare_fields_have_no_body() {
    let source = "\
export function pick(a: number): number;
export function pick(
  a: string,
): string; // text
export function pick(a: any) {
  return a;
}
export default function run(a: number): void;
export default function run(a: any) {}
export abstract class Base {
  read(a: number): void;
  read(a: any) {}
  abstract size(): number;
  protected abstract kind: string;
  declare label: string;
}
";
    assert_eq!(
        lines("src/a.ts", source),
        [
            (1, 1),
            (2, 4),
            (8, 8),
            (11, 11),
            (13, 13),
            (14, 14),
            (15, 15)
        ]
    );
}

#[test]
fn a_line_that_runs_keeps_its_finding() {
    // A plain field is defined on the instance, a decorator runs, a computed
    // key is evaluated, and the last line also holds a call.
    let source = "\
class Box {
  value: number;
  @tracked declare name: string;
  declare [key()]: string;
  size = 1;
  read(a = 1) {}
}
function f(a: number): void; start();
function f(a: any) {}
";
    assert_eq!(lines("src/a.ts", source), []);
}

#[test]
fn a_file_that_does_not_parse_or_holds_no_types_is_not_read() {
    assert_eq!(
        lines("src/a.ts", "function f(a: number): void;\nconst = 1;\n"),
        []
    );
    assert_eq!(lines("src/a.js", "function f(a);\nfunction f(a) {}\n"), []);
}
