use super::{TypeOnlyLines, type_only_lines};
use crate::analysis::diff::ChangedLine;
use std::path::Path;

/// The lines of `source` that hold only a type, trimmed.
fn type_only(source: &str) -> Vec<&str> {
    let lines = type_only_lines(Path::new("src/options.ts"), source).unwrap_or_default();
    source
        .lines()
        .enumerate()
        .filter(|(index, _)| lines.contains(&(index + 1)))
        .map(|(_, line)| line.trim())
        .collect()
}

#[test]
fn a_line_inside_a_wrapped_type_holds_no_behavior() {
    for (source, expected) in [
        (
            "const defaults: Omit<\n  Required<Options>,\n  'key' | 'maxWait'\n> = {\n  wait: 0,\n}\n",
            vec!["Required<Options>,", "'key' | 'maxWait'"],
        ),
        (
            "export function pick(\n  value: number | {\n    from: number\n  },\n) {\n  return value > 1\n}\n",
            vec!["from: number"],
        ),
        (
            "const cache = new Map<\n  string,\n  number\n>(\n  load(1),\n)\n",
            vec!["string,", "number"],
        ),
        (
            "const limits = {\n  low: 1,\n} as {\n  low: number\n}\n",
            vec!["low: number", "}"],
        ),
        (
            "function f() {\n  type Mode =\n    | 'a'\n    | 'b'\n    | 'c'\n  return 1\n}\n",
            vec!["type Mode =", "| 'a'", "| 'b'", "| 'c'"],
        ),
    ] {
        assert_eq!(type_only(source), expected, "{source}");
    }
}

#[test]
fn a_line_that_may_hold_code_is_not_type_only() {
    for source in [
        // The last line of the type also opens the value.
        "const defaults: Omit<Options,\n  'key'> = { wait: 0 }\n",
        "const mode = (\n  value as Mode\n)\n",
        // Runtime values that look like the type above.
        "const keys = pick<Options>(\n  'key' || 'maxWait'\n)\n",
        "const a = [\n  'key',\n  'maxWait',\n]\n",
        "function f(\n  limit = 5,\n) {\n  return limit > 3\n}\n",
        "enum Mode {\n  A = 1,\n  B = 2,\n}\n",
        // Decorator metadata can make a type a runtime value.
        "class A {\n  @Input() value: Omit<\n    Options,\n    'key'\n  >\n}\n",
    ] {
        assert_eq!(type_only(source), Vec::<&str>::new(), "{source}");
    }
}

/// Whether replacing line `line` of `old` by `text` only rewrote a type.
fn only_type_changed(old: &str, line: usize, text: &str) -> bool {
    let changed = |text: &str| {
        vec![ChangedLine {
            line,
            text: text.to_string(),
            new_side_line: line,
        }]
    };
    let mut lines: Vec<&str> = old.lines().collect();
    let Some(slot) = line.checked_sub(1).and_then(|index| lines.get_mut(index)) else {
        return false;
    };
    let before = std::mem::replace(slot, text);
    let new = lines.join("\n") + "\n";
    TypeOnlyLines::read(
        Path::new("src/options.ts"),
        &new,
        &changed(text),
        &changed(before),
    )
    .is_some_and(|read| read.only_a_type_changed(line, line))
}

#[test]
fn an_edit_counts_as_a_type_change_only_when_both_versions_are_types() {
    let keys = "const defaults: Omit<\n  Options,\n  'key'\n> = {\n  wait: 0,\n}\n";
    assert!(only_type_changed(keys, 3, "  'key' | 'maxWait'"));
    assert!(!only_type_changed(keys, 5, "  wait: 1,"));
    // The edit turns a value into a type, so a value went away.
    let value = "const limits = {\n  low: load,\n  b: 1 as {\n  low: number\n}\n}\n";
    assert!(!only_type_changed(value, 2, "  low: 2 as number,"));
    // A file that does not parse keeps its findings.
    assert!(!only_type_changed(keys, 3, "  'key' | ("));
}
