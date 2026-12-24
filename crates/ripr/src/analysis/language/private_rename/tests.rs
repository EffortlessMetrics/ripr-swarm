use super::*;

fn line(line: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line,
        new_side_line: line,
        text: text.to_owned(),
    }
}

/// The diff between two texts with the same number of lines, as Git records
/// it: each run of changed lines is removed whole, then added whole.
pub(in crate::analysis::language) fn line_by_line_diff(
    path: &str,
    before: &str,
    after: &str,
) -> crate::analysis::diff::ChangedFile {
    assert_eq!(before.lines().count(), after.lines().count(), "{path}");
    let mut changed = crate::analysis::diff::ChangedFile {
        path: path.into(),
        ..Default::default()
    };
    let mut run_start = None;
    for (at, (old, new)) in before.lines().zip(after.lines()).enumerate() {
        if old == new {
            run_start = None;
            continue;
        }
        changed.added_lines.push(line(at + 1, new));
        changed.removed_lines.push(ChangedLine {
            new_side_line: *run_start.get_or_insert(at + 1),
            ..line(at + 1, old)
        });
    }
    changed
}

#[test]
fn only_identifiers_may_differ_and_each_maps_to_one_name() {
    let one = |from: &str, to: &str| Some(BTreeMap::from([(from.to_owned(), to.to_owned())]));
    assert_eq!(
        identifier_renames("  f(_a, 1)", "  f(_b, 1)"),
        one("_a", "_b")
    );
    assert_eq!(identifier_renames("_a(_a)", "_b(_b)"), one("_a", "_b"));
    for (old, new) in [
        ("f(_a, 1)", "f(_a, 1)"),
        ("f(_a, 1)", "f(_b, 2)"),
        ("f(_a, 1)", "f(_b,  1)"),
        ("_a(_a)", "_b(_c)"),
        ("_a(_a)", "_b(_a)"),
        ("_a(_a)", "_a(_b)"),
        ("_a + 1", "_a - 1"),
        ("", "_b"),
    ] {
        assert_eq!(identifier_renames(old, new), None, "{old} -> {new}");
    }
}

#[test]
fn a_line_counts_only_when_every_difference_is_a_proven_rename() {
    let old = [
        line(1, "def _a():"),
        line(4, "x = _a()"),
        line(5, "y = _a() + k"),
    ];
    let new = [
        line(1, "def _b():"),
        line(4, "x = _b()"),
        line(5, "y = _b() + j"),
    ];
    let pairs = new.iter().zip(&old).map(|(n, o)| (n.line, o)).collect();
    let at_declaration = |_: &str, _: &str, old: usize, new: usize| (old, new) == (1, 1);
    assert_eq!(
        rename_only_lines(&new, &pairs, |_, _| true, at_declaration),
        BTreeSet::from([1, 4])
    );
    assert!(rename_only_lines(&new, &pairs, |_, _| true, |_, _, _, _| false).is_empty());
    assert!(rename_only_lines(&new, &pairs, |_, _| false, at_declaration).is_empty());
    // Two declarations: which one the use site means is unknown.
    assert!(rename_only_lines(&new, &pairs, |_, _| true, |_, _, _, _| true).is_empty());
}

#[test]
fn a_word_is_not_found_inside_a_longer_one() {
    assert!(spells("x = _a()", "_a") && spells("_a", "_a") && spells("'_a'", "_a"));
    assert!(!spells("x = _ab + b_a + $_a", "_a"));
}

#[test]
fn a_diff_that_renames_too_many_names_keeps_its_lines() {
    let renamed = |count: usize| {
        let text = |stem: &str| {
            (0..count)
                .map(|at| format!("_{stem}{at} = {at}\n"))
                .collect::<String>()
        };
        let changed = line_by_line_diff("a.py", &text("a"), &text("b"));
        rename_only_lines(
            &changed.added_lines,
            &changed.aligned_counterparts(),
            |_, _| true,
            |_, _, _, _| true,
        )
        .len()
    };
    assert_eq!(renamed(MAX_RENAMED_DECLARATIONS), MAX_RENAMED_DECLARATIONS);
    assert_eq!(renamed(MAX_RENAMED_DECLARATIONS + 1), 0);
}
