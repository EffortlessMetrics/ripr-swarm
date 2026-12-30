#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]

use super::super::deleted_lines_tests::analyze;
use super::{Side, TypeOnlyLines};
use crate::analysis::diff::{ChangedFile, ChangedLine};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// The lines of `source` that hold only a type, trimmed.
fn type_only(source: &str) -> Vec<&str> {
    let lines = Side::read(Path::new("src/options.ts"), source)
        .map(|side| side.type_only)
        .unwrap_or_default();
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
    let changed = ChangedFile {
        path: PathBuf::from("src/options.ts"),
        added_lines: changed(text),
        removed_lines: changed(before),
    };
    let counterparts = changed.aligned_counterparts();
    TypeOnlyLines::read(&changed, &new, &counterparts, |_| true, BTreeSet::new)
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

/// The new-side lines `ripr check` reports for `lines`, a diff of a tested file.
fn reported(label: &str, lines: &[&str]) -> Result<Vec<usize>, String> {
    let findings = analyze(label, lines)?;
    Ok(findings
        .iter()
        .map(|finding| finding.probe.location.line)
        .collect())
}

/// The closing line of the type held a default or a merge. It went away with
/// the type edit, and a lone `},` gets no finding, so the type's line keeps
/// the only one.
#[test]
fn a_type_edit_keeps_the_only_finding_of_code_removed_beside_it() -> Result<(), String> {
    for (label, close_before, close_after, expected) in [
        ("default", "-  } = { cap: 100 },", "+  },", 5),
        ("comment", "-  } = { cap: 100 },", "+  }, // no default", 5),
        // This closing line has a finding of its own.
        ("own", "-  } | undefined = LIMITS,", "+  } | undefined,", 6),
    ] {
        let lines = [
            " export function cappedTotal(",
            "   items: number[],",
            "   options: {",
            "     cap?: number",
            "-    note?: number",
            close_before,
            "+    note?: string",
            close_after,
            " ) {",
            "   return items.length + (options?.cap ?? 0);",
            " }",
        ];
        assert_eq!(reported(label, &lines)?, vec![expected], "{label}");
    }
    // The same when the closing line pairs with nothing.
    let uneven = [
        " export function cappedTotal(items: number[]) {",
        "   const options = LIMITS as {",
        "     cap?: number",
        "-    note?: number",
        "-  } && { cap: 100 };",
        "+    note?: string",
        "+    more?: string",
        "+    most?: string",
        "+  };",
        "   return items.length + (options?.cap ?? 0);",
        " }",
    ];
    assert!(reported("uneven", &uneven)?.contains(&4));
    Ok(())
}

#[test]
fn a_type_edit_gets_no_finding_when_no_code_went_away() -> Result<(), String> {
    for (label, lines, expected) in [
        (
            "close",
            vec![
                " export function cappedTotal(",
                "   items: number[],",
                "   options: {",
                "-    cap?: number",
                "-  }",
                "+    cap?: number | null",
                "+  }, // the limits",
                " ) {",
                "   return items.length + (options?.cap ?? 0);",
                " }",
            ],
            vec![],
        ),
        // The value beside the type has a finding of its own.
        (
            "probed",
            vec![
                " export function cappedTotal(items: number[]) {",
                "   const options = LIMITS as {",
                "-    cap?: number",
                "-  };",
                "-  return items.length + (options?.cap ?? 0);",
                "+    cap?: number | null",
                "+  };",
                "+  return items.length + (options?.cap ?? 1);",
                " }",
            ],
            vec![5],
        ),
        // The default that went away belongs to another function.
        (
            "elsewhere",
            vec![
                " export function cappedTotal(",
                "   items: number[],",
                "   options: {",
                "-    cap?: number",
                "+    cap?: number | null",
                "   },",
                " ) {",
                "   return items.length + (options?.cap ?? 0);",
                " }",
                " export function other(",
                "   options: {",
                "     cap?: number",
                "-  } = {},",
                "+  },",
                " ) {",
                "   return options;",
                " }",
            ],
            vec![],
        ),
    ] {
        assert_eq!(reported(label, &lines)?, expected, "{label}");
    }
    Ok(())
}
