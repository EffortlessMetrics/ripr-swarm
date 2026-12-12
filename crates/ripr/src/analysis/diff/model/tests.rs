use super::*;

#[test]
fn quiet_runs_are_whole_added_runs_of_quiet_lines() {
    let changed = ChangedFile {
        path: PathBuf::from("a.py"),
        added_lines: vec![
            line(5, 5, "code"),
            line(2, 2, "# note"),
            line(4, 4, "# note"),
        ],
        removed_lines: vec![line(2, 2, "old one"), line(4, 4, "old two")],
    };
    let quiet = changed.added_lines_in_quiet_runs(|line| line.text.starts_with('#'));
    // Line 2 is a run of one comment; lines 4 and 5 are a run that holds
    // code, so its comment is not in a quiet run.
    assert_eq!(quiet.into_iter().collect::<Vec<_>>(), vec![2]);
    assert!(changed.added_lines_in_quiet_runs(|_| false).is_empty());
}

#[test]
fn model_types_are_constructible() {
    let changed_file = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![],
        removed_lines: vec![],
    };
    assert_eq!(changed_file.path, PathBuf::from("src/lib.rs"));
    assert!(changed_file.added_lines.is_empty());
    assert!(changed_file.removed_lines.is_empty());

    let changed_line = ChangedLine {
        line: 42,
        text: "example".to_string(),
        new_side_line: 42,
    };
    assert_eq!(changed_line.line, 42);
    assert_eq!(changed_line.new_side_line, 42);
    assert_eq!(changed_line.text, "example");
}

fn line(line: usize, new_side_line: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line,
        text: text.to_string(),
        new_side_line,
    }
}

#[test]
fn even_replacement_block_pairs_lines_by_position() {
    // `-a -b +x +y` at new line 4: both removed lines carry new-side 4.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(5, 5, "y")],
        removed_lines: vec![line(4, 4, "a"), line(5, 4, "b")],
    };
    let text = |added| {
        changed
            .replaced_line_counterpart(added)
            .map(|line| line.text.as_str())
    };
    assert_eq!(text(4), Some("a"));
    assert_eq!(text(5), Some("b"));
    assert_eq!(changed.added_run_start(5), 4);
}

#[test]
fn added_run_start_work_is_bounded() {
    for n in [128, 256] {
        let changed = ChangedFile {
            path: PathBuf::from("src/long.rs"),
            added_lines: (1..=n).map(|i| line(i, i, "x();")).collect(),
            removed_lines: Vec::new(),
        };
        RUN_WORK.set(Some(0));
        let starts = changed.added_run_starts();
        for i in 1..=n {
            assert_eq!(ChangedFile::added_run_start_from(&starts, i), 1);
        }
        let work = RUN_WORK.replace(None).unwrap_or_default();
        eprintln!("added run {n}: {work} visits");
        assert!((n..=n * 4).contains(&work), "added run {n}: {work} visits");
    }
}

#[test]
fn added_run_start_on_a_long_run_is_bounded() -> Result<(), String> {
    // Build the index once and query every line. Count explicit visits and
    // lookups so a repeated scan fails independently of runner scheduling.
    for n in [1_000, 2_000] {
        let changed = ChangedFile {
            path: PathBuf::from("src/long.rs"),
            added_lines: (1..=n).map(|i| line(i, i, "x();")).collect(),
            removed_lines: Vec::new(),
        };
        RUN_WORK.set(Some(0));
        let starts = changed.added_run_starts();
        let wrong_line = (1..=n).find(|&i| {
            starts.get(&i).copied() != Some(1) || ChangedFile::added_run_start_from(&starts, i) != 1
        });
        let after_run = ChangedFile::added_run_start_from(&starts, n + 1);
        let work = RUN_WORK
            .replace(None)
            .ok_or("missing added-run work count")?;
        if starts.len() != n || wrong_line.is_some() {
            return Err(format!(
                "{n}-line run has {} entries, first wrong line {wrong_line:?}",
                starts.len()
            ));
        }
        if !(n..=4 * n + 1).contains(&work) {
            return Err(format!(
                "{n}-line run exceeded its work bound: {work} visits"
            ));
        }
        // Walking back from the first line after the run still lands at
        // the run start; a further gap does not.
        for (line, actual, expected) in [
            (n, changed.added_run_start(n), 1),
            (1, changed.added_run_start(1), 1),
            (n + 1, after_run, 1),
            (n + 2, changed.added_run_start(n + 2), n + 2),
            (0, changed.added_run_start(0), 0),
        ] {
            if actual != expected {
                return Err(format!(
                    "{n}-line run, line {line}: expected {expected}, got {actual}"
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn uneven_block_or_pure_insertion_pairs_nothing() {
    let uneven = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x")],
        removed_lines: vec![line(4, 4, "a"), line(5, 4, "b")],
    };
    assert!(uneven.replaced_line_counterpart(4).is_none());
    let inserted = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x")],
        removed_lines: Vec::new(),
    };
    assert!(inserted.replaced_line_counterpart(4).is_none());
}

#[test]
fn separate_blocks_pair_within_their_own_run() {
    // `-a +x  context  -b +y`: two one-line blocks.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(6, 6, "y")],
        removed_lines: vec![line(4, 4, "a"), line(6, 6, "b")],
    };
    assert_eq!(
        changed
            .replaced_line_counterpart(6)
            .map(|line| line.text.as_str()),
        Some("b")
    );
}

#[test]
fn interleaved_lines_are_one_line_blocks() {
    // `-a +x -b +y`: each removed line carries its own new-side line, so
    // the two-line added run is uneven against either removed line and
    // pairs nothing; callers fall back to the same-coordinate match.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(5, 5, "y")],
        removed_lines: vec![line(4, 4, "a"), line(5, 5, "b")],
    };
    assert!(changed.replaced_line_counterpart(4).is_none());
    assert!(changed.replaced_line_counterpart(5).is_none());
}

#[test]
fn a_removed_line_inside_an_added_run_breaks_the_block() {
    // `-a -b +x -c +y`: a and b carry new-side 4, x is 4, c and y are 5.
    // The added run 4..=5 has two lines and two removed lines at its
    // start, but c sits inside it, so y is not b's replacement.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(6, 5, "y")],
        removed_lines: vec![line(4, 4, "a"), line(5, 4, "b"), line(6, 5, "c")],
    };
    assert!(changed.replaced_line_counterpart(4).is_none());
    assert!(changed.replaced_line_counterpart(5).is_none());
    assert!(changed.replacement_counterparts().is_empty());
}

#[test]
fn counterpart_map_matches_the_per_line_lookup() {
    // Two blocks separated by context, then an uneven block.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "x"),
            line(5, 5, "y"),
            line(8, 8, "z"),
            line(12, 12, "p"),
            line(13, 13, "q"),
        ],
        removed_lines: vec![
            line(4, 4, "a"),
            line(5, 4, "b"),
            line(8, 8, "c"),
            line(12, 12, "d"),
        ],
    };
    let map = changed.replacement_counterparts();
    let texts: Vec<(usize, &str)> = map
        .iter()
        .map(|(added, removed)| (*added, removed.text.as_str()))
        .collect();
    assert_eq!(texts, vec![(4, "a"), (5, "b"), (8, "c")]);
    for added in &changed.added_lines {
        assert_eq!(
            changed
                .replaced_line_counterpart(added.new_side_line)
                .map(|line| line.text.as_str()),
            map.get(&added.new_side_line).map(|line| line.text.as_str()),
            "line {}",
            added.new_side_line
        );
    }
}

#[test]
fn a_large_block_pairs_in_one_pass() {
    // A new 50,000-line file and a 50,000-line even replacement: a scan
    // per added line would be quadratic or worse here.
    let lines = 50_000;
    let added: Vec<ChangedLine> = (1..=lines).map(|n| line(n, n, "x")).collect();
    let inserted = ChangedFile {
        path: PathBuf::from("src/new.ts"),
        added_lines: added.clone(),
        removed_lines: Vec::new(),
    };
    assert!(inserted.replacement_counterparts().is_empty());
    assert!(inserted.replaced_line_counterpart(lines).is_none());
    let replaced = ChangedFile {
        path: PathBuf::from("src/big.ts"),
        added_lines: added,
        removed_lines: (1..=lines).map(|n| line(n, 1, "old")).collect(),
    };
    let map = replaced.replacement_counterparts();
    assert_eq!(map.len(), lines);
    assert_eq!(map.get(&lines).map(|line| line.line), Some(lines));
}

fn aligned_text(changed: &ChangedFile, added: usize) -> Option<&str> {
    changed
        .aligned_counterparts()
        .get(&added)
        .map(|line| line.text.trim())
}

#[test]
fn uneven_block_pairs_lines_by_content() {
    // `-// note -throw old +throw new`: the comment is recorded first,
    // at the added line's coordinate.
    let shorter = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "throw new Error(\"is blank\");")],
        removed_lines: vec![
            line(4, 4, "// refuse an empty label"),
            line(5, 4, "throw new Error(\"must not be blank\");"),
        ],
    };
    assert_eq!(
        aligned_text(&shorter, 4),
        Some("throw new Error(\"must not be blank\");")
    );
    assert!(shorter.replacement_counterparts().is_empty());
    // `-// a -throw old +// b +// c +throw new`: the third added line.
    let longer = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "// refuse a blank label"),
            line(5, 5, "// whitespace counts"),
            line(6, 6, "throw new Error(\"is blank\");"),
        ],
        removed_lines: vec![
            line(4, 4, "// refuse an empty label"),
            line(5, 4, "throw new Error(\"must not be blank\");"),
        ],
    };
    // Comments carry no code tokens, so content pairs neither comment;
    // the first added line keeps its coordinate match.
    assert_eq!(aligned_text(&longer, 4), Some("// refuse an empty label"));
    assert_eq!(aligned_text(&longer, 5), None);
    assert_eq!(
        aligned_text(&longer, 6),
        Some("throw new Error(\"must not be blank\");")
    );
}

#[test]
fn a_tie_keeps_the_coordinate_match() {
    // Both removed `throw`s match the added one equally: content pairs
    // nothing, and the first added line keeps the first removed line,
    // as the coordinate match always gave it.
    let tied = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "throw new Error(\"c\");")],
        removed_lines: vec![
            line(4, 4, "throw new Error(\"a\");"),
            line(5, 4, "throw new Error(\"b\");"),
        ],
    };
    assert_eq!(tied.aligned_counterparts().len(), 1);
    assert_eq!(aligned_text(&tied, 4), Some("throw new Error(\"a\");"));
}

#[test]
fn a_symmetric_tie_pairs_nothing_by_content() {
    // Two identical removed lines against two equally close added lines
    // (plus one unrelated): every candidate ties, so content pairs
    // nothing and only the first line's coordinate match remains.
    let tied = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "f(a, 1);"),
            line(5, 5, "f(a, 2);"),
            line(6, 6, "h();"),
        ],
        removed_lines: vec![line(4, 4, "f(a);"), line(5, 4, "f(a);")],
    };
    let map = tied.aligned_counterparts();
    assert_eq!(map.len(), 1, "{map:?}");
    assert_eq!(aligned_text(&tied, 4), Some("f(a);"));
}

#[test]
fn a_run_starting_with_an_insertion_keeps_the_coordinate_match() {
    // `+// note -throw old +throw new`: the removed `throw` is recorded
    // at the added `throw`'s coordinate, inside a run that starts with a
    // pure insertion.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "// note"),
            line(5, 5, "throw new Error(\"is blank\");"),
        ],
        removed_lines: vec![line(4, 5, "throw new Error(\"must be blank\");")],
    };
    assert_eq!(aligned_text(&changed, 4), None);
    assert_eq!(
        aligned_text(&changed, 5),
        Some("throw new Error(\"must be blank\");")
    );
    assert!(changed.replacement_counterparts().is_empty());
}

#[test]
fn unlike_lines_do_not_pair_by_content() {
    let unlike = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "log(b, c);"),
            line(5, 5, "return total;"),
            line(6, 6, "y();"),
        ],
        removed_lines: vec![line(4, 4, "const a = 1;"), line(5, 4, "log(b);")],
    };
    assert_eq!(aligned_text(&unlike, 4), Some("log(b);"));
    assert_eq!(aligned_text(&unlike, 5), None);
}

#[test]
fn a_better_match_elsewhere_wins_over_order_and_coordinate() {
    // The first added line matches the second removed line exactly
    // (literals aside) and the first only partly; it pairs with the
    // second, and the coordinate fallback does not override it.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "if (b) throw new Error(\"B!\");"),
            line(5, 5, "if (b && c) throw new Error(\"B\");"),
            line(6, 6, "x();"),
        ],
        removed_lines: vec![
            line(4, 4, "if (a) throw new Error(\"A\");"),
            line(5, 4, "if (b) throw new Error(\"B\");"),
        ],
    };
    assert_eq!(
        aligned_text(&changed, 4),
        Some("if (b) throw new Error(\"B\");")
    );
    assert_eq!(aligned_text(&changed, 5), None);
    assert_eq!(aligned_text(&changed, 6), None);
}

#[test]
fn crossing_pairs_are_dropped() {
    // `-f(a) -g(b) +g(b, 1) +f(a, 1) +h()`: the best matches cross, so
    // neither pairs; the first added line's coordinate match is refused
    // because `g(b)` matches it better than `f(a)` does.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![
            line(4, 4, "g(b, 1);"),
            line(5, 5, "f(a, 1);"),
            line(6, 6, "h();"),
        ],
        removed_lines: vec![line(4, 4, "f(a);"), line(5, 4, "g(b);")],
    };
    assert!(changed.aligned_counterparts().is_empty());
}

#[test]
fn aligned_pairing_keeps_position_and_coordinate_rules() {
    let even = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(5, 5, "y")],
        removed_lines: vec![line(4, 4, "a"), line(5, 4, "b")],
    };
    assert_eq!(aligned_text(&even, 4), Some("a"));
    assert_eq!(aligned_text(&even, 5), Some("b"));
    // `-a -b +x -c +y`: each added line keeps the first removed line at
    // its own coordinate.
    let interleaved = ChangedFile {
        path: PathBuf::from("src/lib.ts"),
        added_lines: vec![line(4, 4, "x"), line(5, 5, "y")],
        removed_lines: vec![line(4, 4, "a"), line(5, 4, "b"), line(6, 5, "c")],
    };
    assert_eq!(aligned_text(&interleaved, 4), Some("a"));
    assert_eq!(aligned_text(&interleaved, 5), Some("c"));
}

#[test]
fn lines_look_alike_ignores_literals_and_comments() {
    assert!(lines_look_alike(
        "throw new Error(\"label must not be blank\");",
        "throw new Error('label is blank'); // reworded"
    ));
    assert!(lines_look_alike(
        "export function oldPrice(a: number): number {",
        "export function newPrice(a: number): number {"
    ));
    assert!(lines_look_alike("}", "}"));
    assert!(!lines_look_alike("}", "};"));
    assert!(!lines_look_alike(
        "// pricing rules",
        "export function helper(a) {"
    ));
    assert!(!lines_look_alike("const a = 1;", "return total;"));
}

#[test]
fn content_pairing_stops_at_the_block_size_cap() {
    // `let vN = old;` -> `let vN = fresh;` pairs each line with its own
    // old line (667 against 333 for every other line) below the cap.
    let block = |removed: usize, added: usize| ChangedFile {
        path: PathBuf::from("src/big.ts"),
        added_lines: (0..added)
            .map(|n| line(n + 1, n + 1, &format!("let v{n} = fresh;")))
            .collect(),
        removed_lines: (0..removed)
            .map(|n| line(n + 1, 1, &format!("let v{n} = old;")))
            .collect(),
    };
    let below = block(256, 255);
    let below = below.aligned_counterparts();
    assert_eq!(below.len(), 255, "256 x 255 cells are aligned by content");
    assert_eq!(
        below.get(&200).map(|line| line.text.as_str()),
        Some("let v199 = old;")
    );
    let at_cap = block(257, 255);
    assert_eq!(
        at_cap.aligned_counterparts().len(),
        255,
        "65,535 cells are still aligned"
    );
    let above = block(258, 255);
    assert_eq!(
        above.aligned_counterparts().len(),
        1,
        "65,790 cells exceed the cap; only the coordinate match remains"
    );
}

fn line_key_work(changed: &ChangedFile) -> usize {
    RUN_WORK.set(Some(0));
    let map = changed.aligned_counterparts();
    assert_eq!(map.len(), 1);
    RUN_WORK.replace(None).unwrap_or_default()
}

fn long_first_line_fixture(k: usize) -> ChangedFile {
    let literal = format!("const s = \"{}\";", "x".repeat(1_000 * k));
    let changed = ChangedFile {
        path: PathBuf::from("src/big.ts"),
        added_lines: (1..=140)
            .map(|n| line(n, n, if n == 1 { &literal } else { "y();" }))
            .collect(),
        removed_lines: (1..=k)
            .map(|n| line(n, 1, &format!("let v{n} = 0;")))
            .collect(),
    };
    assert!(changed.added_lines.len() * changed.removed_lines.len() > MAX_ALIGNED_CELLS);
    changed
}

#[test]
fn a_very_long_line_does_not_pair_by_content() {
    // A minified bundle line rebuilt with a source-map comment added: the
    // lines are over the token cap, so content pairs nothing and the
    // first added line keeps its coordinate match. Tokenization stops at
    // MAX_ALIGNED_TOKENS, so work stays bounded when the line grows.
    let build = |tokens: usize| {
        let bundle: String = (0..tokens).map(|n| format!("a{n}+")).collect();
        let rebuilt: String = (0..tokens).map(|n| format!("b{n}+")).collect();
        ChangedFile {
            path: PathBuf::from("dist/app.js"),
            added_lines: vec![
                line(1, 1, &rebuilt),
                line(2, 2, "//# sourceMappingURL=app.js.map"),
            ],
            removed_lines: vec![line(1, 1, &bundle)],
        }
    };
    let small_file = build(25_000);
    let large_file = build(50_000);
    let bundle = &small_file.removed_lines[0].text;
    let rebuilt = &small_file.added_lines[0].text;
    assert!(!lines_look_alike(bundle, rebuilt));
    let small_work = line_key_work(&small_file);
    let large_work = line_key_work(&large_file);
    eprintln!("long minified line: small={small_work}, large={large_work}");
    assert!(
        large_work <= small_work * 2 + 4,
        "line_key work must stay linear in the long-line fallback, got {small_work} -> {large_work}"
    );
}

#[test]
fn a_long_first_line_beside_many_removed_lines_stays_bounded() {
    // One string-literal line against many removed lines: the block exceeds
    // the cell cap, and the first-line fallback compares each removed line
    // to the first added line with one tokenization per line. Count
    // line_key calls instead of wall time so hosted runners cannot flake
    // on scheduling noise (#11689).
    let small = long_first_line_fixture(500);
    let large = long_first_line_fixture(1_000);
    let small_work = line_key_work(&small);
    let large_work = line_key_work(&large);
    eprintln!("long first line: small={small_work}, large={large_work}");
    assert!(
        large_work <= small_work * 2 + 8,
        "line_key work must stay linear in removed-line count, got {small_work} -> {large_work}"
    );
}

#[test]
fn code_tokens_handle_unicode_and_escapes() {
    assert!(lines_look_alike(
        "const café = naïve(\"é\\\"\");",
        "const café = naïve('ü');"
    ));
    assert!(!lines_look_alike("const café = 1;", "return naïve;"));
    assert!(lines_look_alike(
        "throw new Error(\"unterminated",
        "throw new Error(`x`);"
    ));
}

/// Exercise production seeding, including the check for a modeled replacement
/// of a removed bare literal (#14325). Rebuilding all pairs inside either
/// line loop makes even a small version of #17226 exceed this work bound.
#[test]
fn changed_constant_seeding_builds_a_bounded_number_of_pair_maps() -> Result<(), String> {
    use crate::analysis::rust_index::{RustIndex, summarize_file};
    use crate::domain::ProbeFamily;
    for count in [16usize, 64] {
        let mut source = String::new();
        let mut diff = String::from("--- a/src/lib.rs\n+++ b/src/lib.rs\n");
        for i in 0..count {
            let line = 3 * i + 2;
            source.push_str(&format!("pub fn f{i}() -> u8 {{\n    1\n}}\n"));
            diff.push_str(&format!("@@ -{line} +{line} @@\n-    0\n+    1\n"));
        }
        let files = crate::analysis::diff::parse_unified_diff(&diff);
        let [file] = files.as_slice() else {
            return Err("expected one patch".into());
        };
        let mut index = RustIndex::default();
        index.insert_file(
            file.path.clone(),
            summarize_file(file.path.clone(), source),
            true,
        );
        PAIRING_PASSES.set(0);
        let probes = crate::analysis::probes::probes_for_file_with_relations(
            std::path::Path::new("workspace"),
            file,
            &index,
            &[],
        );
        let passes = PAIRING_PASSES.get();
        assert_eq!(probes.len(), count);
        for (i, seeded) in probes.iter().enumerate() {
            assert_eq!(seeded.probe.family, ProbeFamily::ReturnValue);
            assert_eq!(seeded.probe.location.line, 3 * i + 2);
            assert_eq!(seeded.probe.before.as_deref(), Some("0"));
            assert_eq!(seeded.probe.expression, "1");
        }
        // One positional map here. Independent whole-file readers (identifier
        // renames and Self respellings) may each also read the pairing once.
        assert!(
            (1..=3).contains(&passes),
            "{passes} pair maps for {count} changes"
        );
    }
    Ok(())
}
