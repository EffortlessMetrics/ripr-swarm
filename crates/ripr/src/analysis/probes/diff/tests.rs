#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::super::super::diff::ChangedLine;
use super::super::super::rust_index::{
    FileFacts, FunctionFact, ProbeShapeFact, ProbeShapeKind, RustIndex,
};
use super::*;
use crate::analysis::facts::{
    FunctionSourceRole, SourceRoleProvenance, SourceRoleProvenanceEdge,
    SourceRoleProvenanceEdgeKind,
};
use crate::domain::SymbolId;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[test]
fn removed_entire_function_body_does_not_borrow_neighbour_owner() -> Result<(), String> {
    let candidate = "pub struct Wrapper(pub u32);\n\npub trait Ext: Sized {\n    fn take(self, limit: u64) -> u64 {\n        limit + 1\n    }\n}\n";
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,14 +1,7 @@\n pub struct Wrapper(pub u32);\n \n pub trait Ext: Sized {\n     fn take(self, limit: u64) -> u64 {\n         limit + 1\n     }\n-\n-    fn compat(self) -> Wrapper\n-    where\n-        Self: Into<u32>,\n-    {\n-        Wrapper::new(self)\n-    }\n }\n";
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), candidate.to_string()),
    );
    let changed = crate::analysis::diff::parse_unified_diff(diff)
        .into_iter()
        .next()
        .ok_or_else(|| "diff fixture yields no changed file".to_string())?;
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let body = probes
        .iter()
        .find(|probe| probe.before.as_deref() == Some("Wrapper::new(self)"))
        .ok_or_else(|| format!("expected deleted compat body probe: {probes:?}"))?;
    assert_eq!(
        body.owner, None,
        "deleted compat body must not borrow take as owner: {body:?}"
    );
    Ok(())
}

#[test]
fn probes_for_file_uses_syntax_shape_owner_and_removed_context() {
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if amount >= threshold {".to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if amount > threshold {".to_string(),
        }],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("pricing::discounted_total".to_string()),
                    name: "discounted_total".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 5,
                    body: "fn discounted_total() { if amount >= threshold {} }".into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 3,
                    end_line: 3,
                    start_byte: 20,
                    end_byte: 44,
                    kind: ProbeShapeKind::Predicate,
                    text: "if amount >= threshold {".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.id.0, "probe:src_lib.rs:predicate:b6638ef3");
    assert_eq!(probe.family, ProbeFamily::Predicate);
    assert_eq!(
        probe.owner,
        Some(SymbolId("pricing::discounted_total".to_string()))
    );
    assert_eq!(probe.before, Some("if amount > threshold {".to_string()));
    assert_eq!(probe.after, Some("if amount >= threshold {".to_string()));
    assert!(
        probe
            .expected_sinks
            .iter()
            .any(|sink| sink == "branch result")
    );
}

#[test]
fn block_comment_prose_seeds_no_probe_but_the_same_text_as_code_does() {
    // dogfood (regex `e358341`): `For example:` inside a block doc comment
    // was read as a `name: value` field construction.
    let path = PathBuf::from("src/lib.rs");
    let probes_for = |source: &str| {
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "limit: threshold,".to_string(),
            }],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        probes_for_file(Path::new("workspace"), &changed, &index)
    };
    let as_code = probes_for("let c = Config {\n limit: threshold,\n};\n");
    assert!(
        !as_code.is_empty(),
        "control: the same text outside a comment must still seed a probe"
    );
    let in_comment = probes_for("/*\n limit: threshold,\n*/\n");
    assert!(in_comment.is_empty(), "{in_comment:?}");
}

#[test]
fn multiline_string_literal_continuation_lines_seed_one_probe_on_the_opening_line() {
    // #9174: string literal text is data, not behavior.
    let source = "pub fn value() -> u32 { 1 }\npub const TEMPLATE: &str = \"\\\npub mod generated {\n    pub use crate::value;\n}\n\";\n";
    let probes = block_probes(
        source,
        &[
            (2, "pub const TEMPLATE: &str = \"\\"),
            (3, "pub mod generated {"),
            (4, "    pub use crate::value;"),
            (5, "}"),
            (6, "\";"),
        ],
        &[],
    );
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0].location.line, 2);
}

#[test]
fn code_after_a_multiline_string_closing_quote_on_the_same_line_still_seeds_a_probe() {
    let source = "let s = \"a\nb\"; let live = 1;\n";
    let probes = block_probes(source, &[(3, "b\"; let live = 1;")], &[]);
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0].location.line, 3);
}

#[test]
fn multi_line_attribute_entries_seed_no_probe_but_the_same_text_as_code_does() {
    // #10089, dogfood (serde `56c29b3`): a renamed lint inside a
    // multi-line `#![allow(..)]` is attribute text, not behavior.
    let path = PathBuf::from("src/lib.rs");
    let probes_for = |source: &str| {
        // The changed line is wherever the entry sits in this source.
        let at = source
            .lines()
            .position(|line| line.trim() == "limit: threshold,")
            .map_or(0, |index| index + 1);
        assert!(at > 0, "premise: the source holds the entry: {source}");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: at,
                new_side_line: at,
                text: "limit: threshold,".to_string(),
            }],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });
        probes_for_file(Path::new("workspace"), &changed, &index)
    };
    let as_code = probes_for("let c = Config {\n limit: threshold,\n};\n");
    assert!(
        !as_code.is_empty(),
        "control: the same text outside an attribute must still seed a probe"
    );
    for attribute in [
        "#![allow(\n limit: threshold,\n)]\n",
        "#[cfg_attr(\n    feature = \"x\",\n    allow(\n limit: threshold,\n    ),\n)]\nfn f() {}\n",
    ] {
        let in_attribute = probes_for(attribute);
        assert!(in_attribute.is_empty(), "{attribute}: {in_attribute:?}");
    }
}

#[test]
fn multi_line_use_entries_seed_no_probe_but_the_same_text_as_code_does() {
    // #8389, dogfood (ripgrep `68b3c9e`): an entry added to or removed
    // from a wrapped `use a::{..};` is import text, like `use a::B;`.
    let entry = "limit::threshold,";
    let added = |source: &str| {
        let at = source
            .lines()
            .position(|line| line.trim() == entry)
            .map_or(0, |index| index + 1);
        assert!(at > 0, "premise: the source holds the entry: {source}");
        block_probes(source, &[(at, entry)], &[])
    };
    let as_code = added("let c = call(\n    limit::threshold,\n);\n");
    assert!(
        !as_code.is_empty(),
        "control: the same text outside a use declaration must still seed a probe"
    );
    for import in [
        "use config::{\n    limit::threshold,\n};\nfn f() {}\n",
        "pub use config::{\n    inner::{\n        limit::threshold,\n    },\n    other,\n};\n",
    ] {
        let in_import = added(import);
        assert!(in_import.is_empty(), "{import}: {in_import:?}");
    }
    // A visibility-qualified re-export can retarget existing call sites,
    // so its single-line form is probed and its entries stay probed too.
    let scoped = added("pub(crate) use config::{\n    limit::threshold,\n};\n");
    assert!(!scoped.is_empty(), "{scoped:?}");
    // The removed side reads the old file: dropping the entry from the
    // wrapped import seeds nothing; dropping the same text from a call does.
    let removed = |head: &str| block_probes(head, &[], &[(2, 2, entry)]);
    let dropped_import = removed("use config::{\n};\nfn f() {}\n");
    assert!(dropped_import.is_empty(), "{dropped_import:?}");
    let dropped_argument = removed("let c = call(\n);\n");
    assert!(
        !dropped_argument.is_empty(),
        "control: {dropped_argument:?}"
    );
}

#[test]
fn use_continuation_lines_cover_the_span_and_fail_closed() {
    let lines = |source: &str| {
        use_continuation_lines(source)
            .into_iter()
            .collect::<Vec<_>>()
    };
    // Lines after the opener through the closing `};`.
    assert_eq!(
        lines("use a::{\n    B,\n    c::D as E,\n};\nfn f() {}\n"),
        [2, 3, 4]
    );
    assert_eq!(lines("    pub use a::\n        b::*;\n"), [2]);
    // A one-line import has no continuation line.
    assert!(lines("use a::{B, C};\nfn f() {}\n").is_empty());
    // The closing line counts only when nothing follows the `;`.
    assert_eq!(lines("use a::{\n    B,\n}; fn f() {\n    g();\n}\n"), [2]);
    // Comment text does not move the span.
    assert_eq!(lines("use a::{\n    B, // ; }\n    C,\n};\n"), [2, 3, 4]);
    // Unclosed, closed outside its braces, or not a `use` tree: nothing.
    assert!(lines("use a::{\n    B,\nfn f() {}\n").is_empty());
    assert!(lines("use a::{\n    B,\n    C\n").is_empty());
    assert!(lines("use a::\n    B }\n;\n").is_empty());
    assert!(lines("use a::{\n    B = c(1),\n};\n").is_empty());
    // Import-shaped tokens inside a token-observing macro are its data.
    assert!(
        lines("fn f() -> &'static str {\n    stringify!({\n        use a::{\n            B,\n        };\n    })\n}\n")
            .is_empty()
    );
    // Only `use` and `pub use` as the first token of a line open a span.
    assert!(lines("pub(crate) use a::{\n    B,\n};\n").is_empty());
    assert!(lines("let v = x; use a::{\n    B,\n};\n").is_empty());
    assert!(lines("reuse a::{\n    B,\n};\n").is_empty());
}

#[test]
fn attribute_continuation_lines_cover_the_span_and_fail_closed() {
    let lines = |source: &str| {
        attribute_continuation_lines(source)
            .into_iter()
            .collect::<Vec<_>>()
    };
    // Lines after the opener through the closing `)]`.
    assert_eq!(
        lines("#![allow(\n    a,\n    b,\n)]\nfn f() {}\n"),
        [2, 3, 4]
    );
    // A one-line attribute has no continuation line.
    assert!(lines("#[allow(a)]\nfn f() {}\n").is_empty());
    // The closing line counts only when nothing follows the bracket.
    assert_eq!(lines("#[allow(\n    a,\n)] fn f() {\n    g();\n}\n"), [2]);
    // Bracket text in a string or comment does not move the span, and an
    // attribute that never closes marks nothing.
    assert_eq!(lines("#[doc = \"]\"]\nfn f() {}\n"), Vec::<usize>::new());
    assert_eq!(lines("#[a(\n    \"]\", // ]\n    b,\n)]\n"), [2, 3, 4]);
    assert!(lines("#[allow(\n    a,\nfn f() {}\n").is_empty());
    // A `#[` that is not the first token of its line starts nothing.
    assert!(lines("let v = x; #[allow(\n    a,\n)]\n").is_empty());
}

#[test]
fn an_item_level_closing_brace_seeds_no_probe_but_one_inside_a_function_does() {
    // #10090, dogfood (itertools `b2a978a`): appending `fn two` and a
    // struct after a trait method makes git report the trait's closing
    // `}` as added. It closes an item, not a branch.
    let path = PathBuf::from("src/lib.rs");
    let function = |name: &str, start_line: usize, end_line: usize| FunctionFact {
        id: SymbolId(name.to_string()),
        name: name.to_string(),
        file: path.clone(),
        start_line,
        end_line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = |functions: Vec<FunctionFact>| {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions,
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        })
    };
    let probe_lines = |index: &RustIndex, added: &[(usize, &str)]| {
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: added
                .iter()
                .map(|(line, text)| ChangedLine {
                    line: *line,
                    new_side_line: *line,
                    text: (*text).to_string(),
                })
                .collect(),
            removed_lines: vec![],
        };
        probes_for_file(Path::new("workspace"), &changed, index)
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>()
    };

    // `trait Ext` is lines 1-9, `fn one` 2-4, the new `fn two` 6-8.
    let trait_index = index(vec![function("one", 2, 4), function("two", 6, 8)]);
    let appended = [
        (7, "        self.one() + 1"),
        (9, "}"),
        (11, "pub struct Err {"),
        (12, "    pub x: i32,"),
    ];
    let lines = probe_lines(&trait_index, &appended);
    assert!(
        lines.contains(&7),
        "control: the body line stays: {lines:?}"
    );
    assert!(!lines.contains(&9), "{lines:?}");
    for closer in ["}", "};", "},", "} // end", "})", "],", "];"] {
        let lines = probe_lines(&trait_index, &[(9, closer)]);
        assert!(lines.is_empty(), "`{closer}`: {lines:?}");
    }
    // A closer that is part of a changed expression line is not delimiter-only.
    let lines = probe_lines(&trait_index, &[(9, "    foo(x) }")]);
    assert!(lines.contains(&9), "expression closer: {lines:?}");

    // The same closer inside a function body keeps its probe (#4216): it
    // can end a branch that moves existing code.
    let body_index = index(vec![function("f", 1, 6)]);
    let lines = probe_lines(&body_index, &[(3, "        a();"), (4, "    }")]);
    assert!(lines.contains(&4), "{lines:?}");
    // A closer exactly on a function's `end_line` is inside its span.
    let lines = probe_lines(&body_index, &[(6, "}")]);
    assert!(lines.contains(&6), "{lines:?}");
    // A file with no indexed function cannot show "outside every function".
    let lines = probe_lines(&index(vec![]), &[(9, "}")]);
    assert!(lines.contains(&9), "{lines:?}");
    // Nor can a file with no file facts at all.
    let lines = probe_lines(&RustIndex::default(), &[(9, "}")]);
    assert!(lines.contains(&9), "{lines:?}");
}

#[test]
fn a_function_closer_slid_ahead_of_an_appended_item_seeds_no_probe() {
    // #15270: `agent stub --write` appends `mod ripr_tests { .. }` after
    // `is_adult`. git reports the function's own `}` (line 3) as the first
    // added line and the module's `}` (line 11) as unchanged context.
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn is_adult(age: u32) -> bool {\n    age >= 18\n}\n\n#[cfg(test)]\nmod ripr_tests {\n    #[test]\n    fn t() {\n        assert!(super::is_adult(18));\n    }\n}\n";
    let function = |name: &str, start_line: usize, end_line: usize| FunctionFact {
        id: SymbolId(name.to_string()),
        name: name.to_string(),
        file: path.clone(),
        start_line,
        end_line,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = |functions: Vec<FunctionFact>| {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    functions,
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        })
    };
    // `closer` overrides the added text of line 3 (the function closer).
    let probe_lines_with = |index: &RustIndex, added: &[usize], closer: &str| {
        let lines = source.lines().collect::<Vec<_>>();
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: added
                .iter()
                .map(|&line| ChangedLine {
                    line,
                    new_side_line: line,
                    text: if line == 3 {
                        closer.to_string()
                    } else {
                        lines.get(line - 1).copied().unwrap_or_default().to_string()
                    },
                })
                .collect(),
            removed_lines: vec![],
        };
        probes_for_file(Path::new("workspace"), &changed, index)
            .iter()
            .map(|probe| probe.location.line)
            .collect::<Vec<_>>()
    };
    let probe_lines = |index: &RustIndex, added: std::ops::RangeInclusive<usize>| {
        probe_lines_with(index, &added.collect::<Vec<_>>(), "}")
    };

    let appended = index(vec![function("is_adult", 1, 3), function("t", 8, 10)]);
    let lines = probe_lines(&appended, 2..=10);
    assert!(
        lines.contains(&2),
        "control: the changed predicate stays: {lines:?}"
    );
    assert!(!lines.contains(&3), "the slid function closer: {lines:?}");

    // Without a following context closer the function's closer stays
    // probed (the run ends at the file's last added line).
    let lines = probe_lines(&appended, 2..=11);
    assert!(
        lines.contains(&3),
        "no context closer to slide onto: {lines:?}"
    );
    // A context closer inside a function span is not item-level: sliding
    // onto it would move a probe-worthy closer, so line 3 keeps its probe.
    let enclosing = index(vec![function("is_adult", 1, 3), function("t", 8, 11)]);
    let lines = probe_lines(&enclosing, 2..=10);
    assert!(
        lines.contains(&3),
        "context closer inside a function: {lines:?}"
    );
    // A closer that is not its function's `end_line` (a branch closer)
    // keeps its probe even when the same context follows.
    let longer = index(vec![function("is_adult", 1, 4), function("t", 8, 10)]);
    let lines = probe_lines(&longer, 2..=10);
    assert!(
        lines.contains(&3),
        "a closer before the function's end: {lines:?}"
    );
    // A slide needs identical lines: an indented closer never pairs with
    // the item-level `}` that follows, so it keeps its probe.
    let lines = probe_lines_with(&appended, &(2..=10).collect::<Vec<_>>(), "    }");
    assert!(lines.contains(&3), "indentation differs: {lines:?}");
    // A gap ends the added run early (at line 5), so the context closer
    // after the last added line is not the one the run slides onto.
    let gapped = [2, 3, 4, 5, 7, 8, 9, 10];
    let lines = probe_lines_with(&appended, &gapped, "}");
    assert!(lines.contains(&3), "gap in the added run: {lines:?}");
}

#[test]
fn an_accumulator_rewrite_of_a_call_leaves_no_removed_call_deletion() {
    // #8027: the removed `total = compute(x);` is paired away by its
    // accumulator rewrite instead of minting a base-side call_deletion.
    for (removed, added) in [
        (
            "        total = compute(*x);",
            "        total += compute(*x);",
        ),
        (
            "        count = count + line.split_whitespace().count();",
            "        count += line.split_whitespace().count();",
        ),
    ] {
        let probes = shapes_probes(added, removed, &[], "");
        assert!(
            probes
                .iter()
                .all(|probe| probe.family != ProbeFamily::CallDeletion),
            "{removed} -> {added}: {probes:?}"
        );
    }
    // A real call deletion on the removed side is still reported: the
    // update calls nothing, another callee, only the deleted call's
    // argument, the same method on another receiver, or appends to
    // another accumulator.
    for (removed, added) in [
        ("        notify(total);", "        total += 1;"),
        ("        notify(total);", "        total += compute(*x);"),
        (
            "        notify(total);",
            "        total = total + compute(*x);",
        ),
        (
            "        notify(compute(*x));",
            "        total += compute(*x);",
        ),
        (
            "        total = notify.compute(*x);",
            "        total += other.compute(*x);",
        ),
        (
            "        notify.push_str(&format!(\"{}\", x));",
            "        total += &format!(\"{}\", x);",
        ),
    ] {
        let probes = shapes_probes(added, removed, &[], "");
        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::CallDeletion
                    && (probe.expression.contains("notify")
                        || probe
                            .before
                            .as_deref()
                            .is_some_and(|before| before.contains("notify")))),
            "{removed} -> {added}: {probes:?}"
        );
    }
}

/// One changed line `removed` -> `added` with a single parser shape.
/// `file_source` is the file text the shape offsets resolve against; call
/// shapes need the real bytes (a line-leading shape followed by `;`) to
/// route as standalone, while other families only need the shape text.
fn single_shape_probes(
    added: &str,
    removed: &str,
    kind: ProbeShapeKind,
    shape_text: &str,
    file_source: &str,
) -> Vec<Probe> {
    shapes_probes(added, removed, &[(kind, shape_text)], file_source)
}

/// Probes for one changed line whose parser shapes are `shapes`, each
/// found by its first occurrence in `file_source`, else on the added line.
fn shapes_probes(
    added: &str,
    removed: &str,
    shapes: &[(ProbeShapeKind, &str)],
    file_source: &str,
) -> Vec<Probe> {
    shapes_probes_with_deletions(added, removed, &[], shapes, file_source)
}

/// `shapes_probes` plus pure deletions in a separate later hunk, each
/// `(old line, text)` with no added counterpart.
fn shapes_probes_with_deletions(
    added: &str,
    removed: &str,
    deletions: &[(usize, &str)],
    shapes: &[(ProbeShapeKind, &str)],
    file_source: &str,
) -> Vec<Probe> {
    let path = PathBuf::from("src/lib.rs");
    let line = |text: &str| ChangedLine {
        line: 3,
        new_side_line: 3,
        text: text.to_string(),
    };
    let mut removed_lines = vec![line(removed)];
    removed_lines.extend(deletions.iter().map(|(old_line, text)| ChangedLine {
        line: *old_line,
        new_side_line: *old_line,
        text: (*text).to_string(),
    }));
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![line(added)],
        removed_lines,
    };
    let probe_shapes = shapes
        .iter()
        .map(|(kind, shape_text)| {
            let start_byte = file_source
                .find(shape_text)
                .unwrap_or_else(|| 20 + added.find(shape_text).unwrap_or(0));
            ProbeShapeFact {
                start_line: 3,
                end_line: 3,
                start_byte: crate::analysis::facts::probe_shape_position(start_byte),
                end_byte: crate::analysis::facts::probe_shape_position(
                    start_byte + shape_text.len(),
                ),
                kind: *kind,
                text: (*shape_text).into(),
                value_consumed: false,
                source_lines: None,
            }
        })
        .collect();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("buf::format".to_string()),
                    name: "format".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 5,
                    body: format!("fn format() {{ {added} }}").into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                probe_shapes,
                source: file_source.into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    probes_for_file(Path::new("workspace"), &changed, &index)
}

/// Pair wiring: a neutral respelling beside a real change in one hunk
/// seeds no probe for the neutral pair and still probes the real change,
/// with old-file line numbers that differ from the new-side ones.
#[test]
fn a_neutral_pair_is_skipped_beside_a_changed_pair() {
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            ChangedLine {
                line: 13,
                new_side_line: 13,
                text: "fn next(&mut self) -> Option<Chunk<'_>> {".to_string(),
            },
            ChangedLine {
                line: 14,
                new_side_line: 14,
                text: "fn peek(&mut self) -> Option<Other> {".to_string(),
            },
        ],
        removed_lines: vec![
            ChangedLine {
                line: 3,
                new_side_line: 13,
                text: "fn next(&mut self) -> Option<Chunk> {".to_string(),
            },
            ChangedLine {
                line: 4,
                new_side_line: 13,
                text: "fn peek(&mut self) -> Option<Chunk> {".to_string(),
            },
        ],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: "".into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    assert!(
        probes.iter().all(|probe| probe.location.line == 14),
        "{probes:?}"
    );
    assert!(!probes.is_empty(), "the changed pair keeps its probe");
}

fn replacement(removed: &[(usize, &str)], added: &[(usize, &str)]) -> ChangedFile {
    let start = added.first().map_or(1, |(line, _)| *line);
    let line = |(line, text): &(usize, &str), new_side_line: usize| ChangedLine {
        line: *line,
        new_side_line,
        text: (*text).to_string(),
    };
    ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added.iter().map(|l| line(l, l.0)).collect(),
        removed_lines: removed.iter().map(|l| line(l, start)).collect(),
    }
}

/// #8389 (syn 96801f7): a line identical on both sides of an uneven
/// replacement block is unchanged, so it seeds no probe, while the real
/// edit beside it still does.
#[test]
fn an_identical_line_inside_a_replacement_block_seeds_no_probe() {
    let same = "end: span.end.prev_span(),";
    let changed = replacement(
        &[(10, "start: old_start.offset(1),"), (11, same)],
        &[
            (20, same),
            (21, "start: new_start.offset(1),"),
            (22, "extra: span.len(),"),
        ],
    );
    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
    assert!(
        probes.iter().all(|probe| probe.expression != same),
        "the unchanged line must not seed a probe: {probes:?}"
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.expression == "start: new_start.offset(1),"),
        "the real edit keeps its probe: {probes:?}"
    );
}

/// Fail-closed: a repeated identical line pairs by guess, so it keeps
/// its probes; a line edited by one character is still a change.
#[test]
fn identical_line_suppression_is_fail_closed() {
    let same = "end: span.end.prev_span(),";
    let twice = replacement(
        &[(10, same), (11, same)],
        &[(20, same), (21, same), (22, "extra: span.len(),")],
    );
    assert!(twice.identical_replacement_lines().is_empty());
    let probes = probes_for_file(Path::new("workspace"), &twice, &RustIndex::default());
    assert!(
        probes.iter().any(|probe| probe.expression == same),
        "{probes:?}"
    );
    let edited = replacement(
        &[(10, "end: span.start.prev_span(),"), (11, "let z = 1;")],
        &[(20, same), (21, "let y = 2;"), (22, "let w = 3;")],
    );
    assert!(edited.identical_replacement_lines().is_empty());
    let probes = probes_for_file(Path::new("workspace"), &edited, &RustIndex::default());
    assert!(
        probes.iter().any(|probe| probe.expression == same),
        "{probes:?}"
    );
}

/// #14428: a `match` rewritten as `let ... else` (clippy
/// `manual_let_else`) keeps its diverging statement, so the removed
/// `None => return R,` arm and the added `return R;` pair and seed no
/// probe. A changed scrutinee or a changed return value keeps both.
#[test]
fn a_manual_let_else_rewrite_pairs_its_diverging_statement() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let rewritten = changed(
        vec![
            line(20, 20, "let Some(rhs) = rhs.next() else {"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
            line(25, 24, "Some(rhs) => rhs,"),
        ],
    );
    assert_eq!(rewritten.let_else_diverging_pairs(), vec![(24, 24)]);
    let probes = probes_for_file(Path::new("workspace"), &rewritten, &RustIndex::default());
    assert!(
        probes
            .iter()
            .all(|probe| !probe.expression.contains("return Ordering::Greater")),
        "the paired diverging statement must not seed a probe: {probes:?}"
    );
    let changed_scrutinee = changed(
        vec![
            line(20, 20, "let Some(rhs) = other.next() else {"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
            line(25, 24, "Some(rhs) => rhs,"),
        ],
    );
    assert!(changed_scrutinee.let_else_diverging_pairs().is_empty());
    let changed_value = changed(
        vec![
            line(20, 20, "let Some(rhs) = rhs.next() else {"),
            line(24, 24, "return Ordering::Less;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
            line(25, 24, "Some(rhs) => rhs,"),
        ],
    );
    assert!(changed_value.let_else_diverging_pairs().is_empty());
    let probes = probes_for_file(
        Path::new("workspace"),
        &changed_value,
        &RustIndex::default(),
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.expression.contains("return Ordering::Less")),
        "a changed diverging statement keeps its probe: {probes:?}"
    );
}

#[test]
fn manual_let_else_pairing_requires_an_unqualified_adjacent_some_pattern() {
    for (pattern, expected) in [
        ("Some(x)", vec![(21, 22)]),
        ("None", vec![]),
        ("Option::Some(x)", vec![]),
        ("Some (x)", vec![]),
    ] {
        let opener = format!("let {pattern} = option else {{");
        let changed = replacement(
            &[(20, "let x = match option {"), (22, "None => return 0,")],
            &[(20, &opener), (21, "return 0;")],
        );
        assert_eq!(changed.let_else_diverging_pairs(), expected, "{pattern}");
    }
}

/// #14428 fail-closed: a repeated diverging statement, a multi-line arm,
/// or a second statement in the `else` block never pairs by guess.
#[test]
fn manual_let_else_pairing_is_fail_closed() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let repeated = changed(
        vec![
            line(20, 20, "let Some(rhs) = rhs.next() else {"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
            line(25, 24, "None => return Ordering::Greater,"),
        ],
    );
    assert!(repeated.let_else_diverging_pairs().is_empty());
    let block_arm = changed(
        vec![
            line(20, 20, "let Some(rhs) = rhs.next() else {"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => {"),
            line(25, 24, "return Ordering::Greater;"),
            line(26, 24, "}"),
        ],
    );
    assert!(block_arm.let_else_diverging_pairs().is_empty());
    let second_statement = changed(
        vec![
            line(20, 20, "let Some(rhs) = rhs.next() else {"),
            line(21, 21, "log();"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
        ],
    );
    assert!(second_statement.let_else_diverging_pairs().is_empty());
}

/// A reversed `let None = ... else` pattern diverges on the opposite
/// variant, so it must not pair with a removed `None => return R,` arm.
#[test]
fn a_reversed_let_else_pattern_never_pairs() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let reversed = changed(
        vec![
            line(20, 20, "let None = rhs.next() else {"),
            line(24, 24, "return Ordering::Greater;"),
        ],
        vec![
            line(20, 20, "let rhs = match rhs.next() {"),
            line(24, 24, "None => return Ordering::Greater,"),
            line(25, 24, "Some(rhs) => rhs,"),
        ],
    );
    assert!(
        reversed.let_else_diverging_pairs().is_empty(),
        "reversed pattern paired: {:?}",
        reversed.let_else_diverging_pairs()
    );
}

/// A removed arm in one function must not pair with an added
/// `let ... else` in a neighbouring function.
#[test]
fn a_neighbouring_functions_arm_never_pairs() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let cross = changed(
        vec![
            line(30, 23, "let Some(v) = option else {"),
            line(31, 24, "return 0;"),
        ],
        vec![
            line(10, 20, "let x = match option {"),
            line(12, 20, "None => return 0,"),
        ],
    );
    assert!(
        cross.let_else_diverging_pairs().is_empty(),
        "cross-function paired: {:?}",
        cross.let_else_diverging_pairs()
    );
}

/// ` = ` inside a string literal in the scrutinee must not defeat
/// pairing.
#[test]
fn a_scrutinee_with_an_equals_sign_still_pairs() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let s = changed(
        vec![
            line(20, 20, "let Some(x) = lookup(\"a = b\") else {"),
            line(24, 24, "return 0;"),
        ],
        vec![
            line(20, 20, "let x = match lookup(\"a = b\") {"),
            line(24, 24, "None => return 0,"),
        ],
    );
    assert_eq!(
        s.let_else_diverging_pairs(),
        vec![(24, 24)],
        "string scrutinee lost the pair"
    );
}

/// A pattern that itself holds ` = ` inside a string literal cannot be
/// split from the scrutinee by the first ` = `, so it fails closed
/// rather than pairing the wrong text.
#[test]
fn a_pattern_with_an_equals_sign_never_pairs() {
    let line = |line: usize, new_side_line: usize, text: &str| ChangedLine {
        line,
        new_side_line,
        text: text.to_string(),
    };
    let changed = |added: Vec<ChangedLine>, removed: Vec<ChangedLine>| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: added,
        removed_lines: removed,
    };
    let s = changed(
        vec![
            line(20, 20, "let Some(\"a = b\") = lookup() else {"),
            line(24, 24, "return 0;"),
        ],
        vec![
            line(20, 20, "let x = match lookup() {"),
            line(24, 24, "None => return 0,"),
        ],
    );
    assert!(
        s.let_else_diverging_pairs().is_empty(),
        "pattern with ` = ` paired: {:?}",
        s.let_else_diverging_pairs()
    );
}

/// Review of #8913: pairing must not hide a reorder, an argument swap, or a
/// line hoisted across a block boundary; each is an edit.
#[test]
fn identical_line_pairing_never_hides_reorders_or_block_moves() {
    let reordered = replacement(
        &[(10, "validate(x);"), (11, "commit(x);")],
        &[(20, "commit(x);"), (21, "validate(x);")],
    );
    assert!(reordered.identical_replacement_lines().is_empty());
    let swapped_args = replacement(
        &[(10, "f("), (11, "a,"), (12, "b,"), (13, ")")],
        &[(20, "f("), (21, "b,"), (22, "a,"), (23, ")")],
    );
    assert!(swapped_args.identical_replacement_lines().is_empty());
    let hoisted = replacement(
        &[(10, "if a {"), (11, "x"), (12, "}")],
        &[(20, "if a {"), (21, "}"), (22, "x")],
    );
    assert!(hoisted.identical_replacement_lines().is_empty());
    let closed_early = replacement(&[(10, "x")], &[(20, "}"), (21, "x")]);
    assert!(closed_early.identical_replacement_lines().is_empty());
    let in_order = replacement(
        &[(10, "let a = 1;"), (11, "end: span.end.prev_span(),")],
        &[(20, "let b = 2;"), (21, "end: span.end.prev_span(),")],
    );
    assert_eq!(in_order.identical_replacement_lines().len(), 1);
    let moved_continuation = replacement(
        &[
            (10, "let a = load();"),
            (11, "let b = load2()"),
            (12, ".unwrap_or_default();"),
        ],
        &[
            (20, "let a = load()"),
            (21, ".unwrap_or_default();"),
            (22, "let b = load2();"),
        ],
    );
    assert!(moved_continuation.identical_replacement_lines().is_empty());
    let crossed_edit = replacement(
        &[(10, "report_state();"), (11, "update_state(2);")],
        &[(20, "update_state(1);"), (21, "report_state();")],
    );
    assert!(crossed_edit.identical_replacement_lines().is_empty());
    let commented_out = replacement(
        &[(10, "deploy();")],
        &[(20, "/*"), (21, "deploy();"), (22, "*/")],
    );
    assert!(commented_out.identical_replacement_lines().is_empty());
    let revived = replacement(
        &[(10, "/*"), (11, "deploy();"), (12, "*/")],
        &[(20, "deploy();")],
    );
    assert!(revived.identical_replacement_lines().is_empty());
    let trailing_space = replacement(&[(10, "Usage: foo ")], &[(20, "Usage: foo")]);
    assert!(trailing_space.identical_replacement_lines().is_empty());
    let arm_order = replacement(
        &[(10, "first(),"), (11, "second(),")],
        &[(20, "second(),"), (21, "third(),")],
    );
    assert!(arm_order.identical_replacement_lines().is_empty());
    let non_ascii = replacement(
        &[(10, "é: x,"), (11, "a();")],
        &[(20, "b();"), (21, "é: x,")],
    );
    let _ = non_ascii.identical_replacement_lines();
    let reindented_string_line = replacement(&[(10, "payload")], &[(20, "    payload")]);
    assert!(
        reindented_string_line
            .identical_replacement_lines()
            .is_empty()
    );
}

/// Probes for `source` (the new file) with the given added
/// `(new_side_line, text)` and removed `(old_line, new_side_line, text)`.
fn block_probes(
    source: &str,
    added: &[(usize, &str)],
    removed: &[(usize, usize, &str)],
) -> Vec<Probe> {
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: added
            .iter()
            .map(|&(line, text)| ChangedLine {
                line,
                new_side_line: line,
                text: text.to_string(),
            })
            .collect(),
        removed_lines: removed
            .iter()
            .map(|&(line, new_side_line, text)| ChangedLine {
                line,
                new_side_line,
                text: text.to_string(),
            })
            .collect(),
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    probes_for_file(Path::new("workspace"), &changed, &index)
}

/// #8747: two removed lines joined onto one added line, with the same
/// respelling, pair nothing by position yet change no behavior.
#[test]
fn a_rewrapped_respelling_seeds_no_probe_but_a_rewrapped_change_does() {
    let source = "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 1);\n";
    let neutral = block_probes(
        source,
        &[(
            1,
            "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 1);",
        )],
        &[
            (7, 1, "pub const MAX: SmallIndex ="),
            (8, 1, "    SmallIndex::new_unchecked(core::isize::MAX - 1);"),
        ],
    );
    assert!(neutral.is_empty(), "{neutral:?}");
    let changed_source = "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 2);\n";
    let changed = block_probes(
        changed_source,
        &[(
            1,
            "pub const MAX: SmallIndex = SmallIndex::new_unchecked(isize::MAX - 2);",
        )],
        &[
            (7, 1, "pub const MAX: SmallIndex ="),
            (8, 1, "    SmallIndex::new_unchecked(core::isize::MAX - 1);"),
        ],
    );
    assert!(!changed.is_empty(), "a changed value keeps its probe");
}

/// #9450: a pure reformat — one line split across lines, the reverse
/// join, or a reindent — holds the same tokens, so it seeds no probe,
/// while the same split with one token changed still does.
#[test]
fn a_pure_reformat_rewrap_seeds_no_probe_but_a_changed_token_does() {
    let split_source =
        "fn add(a: i32, b: i32) -> i32 {\n    let total =\n        a +\n        b;\n    total\n}\n";
    let split = block_probes(
        split_source,
        &[
            (2, "    let total ="),
            (3, "        a +"),
            (4, "        b;"),
        ],
        &[(2, 2, "    let total = a + b;")],
    );
    assert!(split.is_empty(), "{split:?}");
    let joined_source = "fn add(a: i32, b: i32) -> i32 {\n    let total = a + b;\n    total\n}\n";
    let joined = block_probes(
        joined_source,
        &[(2, "    let total = a + b;")],
        &[
            (2, 2, "    let total ="),
            (3, 2, "        a +"),
            (4, 2, "        b;"),
        ],
    );
    assert!(joined.is_empty(), "{joined:?}");
    let changed_source =
        "fn add(a: i32, b: i32) -> i32 {\n    let total =\n        a +\n        c;\n    total\n}\n";
    let changed = block_probes(
        changed_source,
        &[
            (2, "    let total ="),
            (3, "        a +"),
            (4, "        c;"),
        ],
        &[(2, 2, "    let total = a + b;")],
    );
    assert!(!changed.is_empty(), "a changed token keeps its probe");
    let reindented_source =
        "fn add(a: i32, b: i32) -> i32 {\n        let total = a + b;\n    total\n}\n";
    let reindented = block_probes(
        reindented_source,
        &[(2, "        let total = a + b;")],
        &[(2, 2, "    let total = a + b;")],
    );
    assert!(reindented.is_empty(), "{reindented:?}");
}

/// #9450 witness shape: a one-line function body split at its braces.
#[test]
fn a_function_body_split_at_its_braces_seeds_no_probe() {
    let source = "pub fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\n";
    let split = block_probes(
        source,
        &[
            (1, "pub fn add(a: i64, b: i64) -> i64 {"),
            (2, "    a + b"),
            (3, "}"),
        ],
        &[(1, 1, "pub fn add(a: i64, b: i64) -> i64 { a + b }")],
    );
    assert!(split.is_empty(), "{split:?}");
}

/// #9450: a one-line body split at its braces (`{ a + b }` over three
/// lines) joins at wrap points only; the bracket-adjacent spaces inside
/// the one-line side need the squeezed comparison.
#[test]
fn rewrap_squeezes_bracket_spaces_but_fails_closed_on_quotes() {
    assert!(is_behavior_neutral_rewrap(
        &["pub fn add(a: i64, b: i64) -> i64 {", "    a + b", "}"],
        &["pub fn add(a: i64, b: i64) -> i64 { a + b }"]
    ));
    assert_eq!(squeeze_bracket_spaces("{ a + b }"), "{a + b}");
    assert_eq!(squeeze_bracket_spaces("a & &b"), "a & &b");
    assert_eq!(squeeze_bracket_spaces("a && b"), "a && b");
    // A single quote anywhere in the block disables the squeezed
    // comparison: a space can be literal content (`' '`), so a
    // bracket-spacing difference beside a quote stays probed.
    assert!(!is_behavior_neutral_rewrap(
        &["let c = 'x'; f(a, b);"],
        &["let c = 'x'; f(a,b);"]
    ));
}

/// Review controls for #9450: position-observing macros, whitespace
/// character literals, and joint punctuation each keep a
/// formatting-only-looking change probed, because each changes the
/// program when the lines move.
#[test]
fn position_literal_and_joint_punct_guards_keep_reformats_probed() {
    // `line!` expands to the line it sits on: splitting the statement
    // moves it.
    assert!(!is_behavior_neutral_rewrap(
        &["    let l =", "        line!();"],
        &["    let l = line!();"]
    ));
    // `column!` expands to its column: a pure reindent moves it.
    assert!(!is_behavior_neutral_respelling(
        "        let d = column!();",
        "    let d = column!();"
    ));
    assert!(is_behavior_neutral_respelling(
        "        let d = 1;",
        "    let d = 1;"
    ));
    // A whitespace character literal (real tab) joined against a space
    // literal would collapse to the same joined text.
    assert!(has_whitespace_char_literal("let c = '\t';"));
    assert!(!is_behavior_neutral_rewrap(
        &["let c = ' ';", "f(a, b);"],
        &["let c = '\t'; f(a, b);"]
    ));
    // Squeezing must not merge `-` and `>` into the joint punct `->`,
    // or `<` and `=` into `<=`: macro matching distinguishes them.
    assert_eq!(squeeze_bracket_spaces("m!(a -> b)"), "m!(a -> b)");
    assert!(!is_behavior_neutral_rewrap(
        &["let v = selector!(<=);"],
        &["let v = selector!(< =);"]
    ));
    // A no-break space is whitespace to joining too, so a literal
    // holding one vetoes neutrality like a space or tab literal.
    assert!(has_whitespace_char_literal("let c = '\u{a0}';"));
    // A wrap before a comma after another punct must not join them
    // (`-` `,` into `-,`), and squeezing never touches commas.
    assert_eq!(
        join_tokens(&["let v = m!(a -", "    , b);"]),
        "let v = m!(a - , b);"
    );
    assert!(!is_behavior_neutral_rewrap(
        &["let v = m!(a -, b);"],
        &["let v = m!(a -", "    , b);"]
    ));
    assert_eq!(squeeze_bracket_spaces("f(a, b)"), "f(a, b)");
    assert!(!is_behavior_neutral_rewrap(
        &["let v = m!(a -> b);"],
        &["let v = m!(a -", "    > b);"]
    ));
}

/// A position macro whose name and `!` sit on different lines names no
/// single line, so the per-line guard reads nothing; the whole-file
/// invocation-span scan must still keep the block probed, because the
/// rewrap moves the expansion's line.
#[test]
fn a_split_position_macro_keeps_its_rewrap_probed() {
    let lines = position_macro_lines("fn f() {\n    line\n    !()\n}\n");
    assert_eq!(lines, std::collections::BTreeSet::from([2, 3]), "{lines:?}");
    // The rewrap changes the value (1 -> 2) while the joined token
    // streams stay identical.
    let source = "pub fn value() -> u32 {\n    line\n    !()\n}\n";
    let split = block_probes(
        source,
        &[
            (1, "pub fn value() -> u32 {"),
            (2, "    line"),
            (3, "    !()"),
            (4, "}"),
        ],
        &[(1, 1, "pub fn value() -> u32 { line"), (2, 1, "!() }")],
    );
    assert!(
        !split.is_empty(),
        "a split line!() keeps its probe: {split:?}"
    );
}

/// Indenting only the name of a split `column!()` moves its expansion
/// column while the replaced pair stays trim-equal, so the reindent path
/// must be vetoed by the whole-file span scan too.
#[test]
fn a_reindented_split_position_macro_keeps_its_probe() {
    let new_source = "pub fn value() -> u32 {\n    column\n  !()\n}\n";
    let reindented = block_probes(new_source, &[(2, "    column")], &[(2, 2, "  column")]);
    assert!(
        !reindented.is_empty(),
        "a reindented split column!() keeps its probe: {reindented:?}"
    );
}

#[test]
fn rewrap_normalization_keeps_word_boundaries() {
    assert!(is_behavior_neutral_rewrap(
        &["let max = i32::MAX;"],
        &["let max =", "    core::i32::MAX;"],
    ));
    // Joining `let` and `max` into one word is a different program text.
    assert!(!is_behavior_neutral_rewrap(
        &["letmax = i32::MAX;"],
        &["let", "max = core::i32::MAX;"],
    ));
    // A pure reformat holds no respelling, but its joined token stream
    // is identical, so it is behavior-neutral too.
    assert!(is_behavior_neutral_rewrap(
        &["let a = b;"],
        &["let a =", "b;"]
    ));
}

/// A continuation line of a multi-line string literal carries no quote on
/// that line, yet it is output text, not code.
#[test]
fn a_respelling_inside_a_multiline_string_literal_is_not_neutral() {
    let source =
        "fn f() -> String {\n    format!(\"range\n        limit i32::MAX\n        end\")\n}\n";
    let prose = prose_lines(source);
    assert!(prose.contains(&3), "{prose:?}");
    assert!(!prose.contains(&1) && !prose.contains(&5), "{prose:?}");
    let inside = block_probes(
        source,
        &[(3, "        limit i32::MAX")],
        &[(3, 3, "        limit core::i32::MAX")],
    );
    let code = block_probes(
        "let a = i32::MAX;\n",
        &[(1, "let a = i32::MAX;")],
        &[(1, 1, "let a = core::i32::MAX;")],
    );
    assert!(code.is_empty(), "{code:?}");
    assert!(!inside.is_empty(), "string text keeps its probe");
}

/// A character literal is masked like a string, but it is code.
#[test]
fn a_char_literal_line_still_reads_as_a_respelling() {
    let code = block_probes(
        "let c = 'x'; let m = i32::MAX;\n",
        &[(1, "let c = 'x'; let m = i32::MAX;")],
        &[(1, 1, "let c = 'x'; let m = core::i32::MAX;")],
    );
    assert!(code.is_empty(), "{code:?}");
    let prose = prose_lines("let s = \"a\"; let c = 'x';\nlet c = 'x';\n");
    assert_eq!(prose, std::collections::BTreeSet::from([1]));
}

#[test]
fn rewrap_joins_wrap_points_without_merging_operators() {
    assert!(is_behavior_neutral_rewrap(
        &["fn f() -> Foo<T> {"],
        &["fn f() -> Foo<'_,", "    T> {"],
    ));
    assert!(!is_behavior_neutral_rewrap(
        &["let m = a && b + i32::MAX;"],
        &["let m = a & &b", " + core::i32::MAX;"],
    ));
}

/// Old-file lines shift against new-side ones, and a prose line on only
/// one side keeps the block probed.
#[test]
fn a_prose_line_on_one_side_keeps_a_shifted_rewrap_probed() {
    let source = "fn a() {}\nfn b() {}\nlet m = i32::MAX;\n";
    let neutral = block_probes(
        source,
        &[(3, "let m = i32::MAX;")],
        &[(9, 3, "let m ="), (10, 3, "    core::i32::MAX;")],
    );
    assert!(neutral.is_empty(), "{neutral:?}");
    let string_source = "fn a() {}\nfn b() {}\nlet m = i32::MAX;\n";
    let kept = block_probes(
        string_source,
        &[(3, "let m = i32::MAX;")],
        &[(9, 3, "let m = \"x\" +"), (10, 3, "    core::i32::MAX;")],
    );
    assert!(
        !kept.is_empty(),
        "a quote on the removed side keeps the probe"
    );
}

/// `stringify!` reads source tokens, so a respelled path inside it
/// changes the produced text.
#[test]
fn a_respelling_inside_stringify_is_not_neutral() {
    assert!(!is_behavior_neutral_respelling(
        "let label = stringify!(i32::MAX);",
        "let label = stringify!(core::i32::MAX);",
    ));
    assert!(!is_behavior_neutral_rewrap(
        &["let label = stringify!(i32::MAX);"],
        &["let label = stringify!(", "    core::i32::MAX);"],
    ));
}

/// Numeric-dot joins change the token stream even when joining the
/// raw text would make it identical. Exercise both production sides.
#[test]
fn numeric_dot_split_and_join_keep_their_probes() {
    for (joined, split) in [
        (
            "pub fn value()->u32 { pick!(1.0) }",
            ["pub fn value()->u32 { pick!(1", ".0) }"],
        ),
        (
            "pub fn value()->u32 { pick!(1_.0) }",
            ["pub fn value()->u32 { pick!(1_", ".0) }"],
        ),
        (
            "pub fn value()->u32 { pick!(1.0) }",
            ["pub fn value()->u32 { pick!(1.", "0) }"],
        ),
        (
            "pub fn value()->u32 { pick!(1.e0) }",
            ["pub fn value()->u32 { pick!(1.", "e0) }"],
        ),
    ] {
        assert!(!is_behavior_neutral_rewrap(&split, &[joined]));
        assert!(!is_behavior_neutral_rewrap(&[joined], &split));
        assert_eq!(join_tokens(&["pick!(1", ".0)"]), "pick!(1 .0)");
        assert_eq!(join_tokens(&["pick!(1.", "0)"]), "pick!(1. 0)");
        assert_eq!(join_tokens(&["pick!(1_.", "0)"]), "pick!(1_. 0)");
        assert_eq!(join_tokens(&["pick!(1.", "word)"]), "pick!(1. word)");
        // Named methods (including a digit-ending receiver) and ordinary
        // tuple fields still join when no numeric token can be formed.
        assert_eq!(join_tokens(&["value2", ".method()"]), "value2.method()");
        assert_eq!(join_tokens(&["value", ".0"]), "value.0");
        for (source, added, removed) in [
            (
                format!("{}\n{}\n", split[0], split[1]),
                vec![(1, split[0]), (2, split[1])],
                vec![(1, 1, joined)],
            ),
            (
                format!("{joined}\n"),
                vec![(1, joined)],
                vec![(1, 1, split[0]), (2, 1, split[1])],
            ),
        ] {
            let probes = block_probes(&source, &added, &removed);
            assert!(
                !probes.is_empty(),
                "changed float tokens keep probes: {probes:?}"
            );
        }
    }
}

#[test]
fn rewrap_keeps_separated_dots_apart() {
    assert_eq!(join_tokens(&["a .", ". b"]), "a . . b");
    assert_eq!(join_tokens(&["a", ".b()"]), "a.b()");
    assert!(!is_behavior_neutral_rewrap(
        &["let v = (x, i32::MAX); a .. b"],
        &["let v = (x, core::i32::MAX); a .", ". b"],
    ));
}

/// `assert!` and `dbg!` render their argument as source text too, and a
/// continuation line of a multi-line invocation holds neither the macro
/// name nor a quote.
#[test]
fn a_respelling_inside_a_token_macro_is_not_neutral() {
    for line in [
        "assert!(x == core::i32::MAX);",
        "dbg!(core::i32::MAX);",
        "debug_assert!(x == core::i32::MAX);",
    ] {
        assert!(observes_tokens(line), "{line}");
    }
    assert!(!observes_tokens("assert_eq!(x, core::i32::MAX);"));
    assert!(!observes_tokens("let my_assert = core::i32::MAX;"));
    assert!(!observes_tokens("let a = x.assert_ok(core::i32::MAX);"));
    let source = "fn f() {\n    let a = 1;\n    let s = stringify!(\n        i32::MAX\n    );\n    let b = 2;\n}\n";
    let lines = token_macro_lines(source);
    assert_eq!(
        lines,
        std::collections::BTreeSet::from([3, 4, 5]),
        "{lines:?}"
    );
    let multi = "fn f() {\n    assert!(\n        x == core::i32::MAX\n    );\n    dbg!(\n        core::i32::MAX,\n    );\n    assert_matches!(\n        y,\n        Some(core::i32::MAX)\n    );\n}\n";
    let lines = token_macro_lines(multi);
    assert_eq!(
        lines,
        std::collections::BTreeSet::from([2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
        "{lines:?}"
    );
    let inside = block_probes(
        source,
        &[(4, "        i32::MAX")],
        &[(4, 4, "        core::i32::MAX")],
    );
    let outside = block_probes(
        "let a = i32::MAX;\n",
        &[(1, "let a = i32::MAX;")],
        &[(1, 1, "let a = core::i32::MAX;")],
    );
    assert!(outside.is_empty(), "{outside:?}");
    assert!(!inside.is_empty(), "macro argument text keeps its probe");
    let in_assert = block_probes(
        multi,
        &[(3, "        x == i32::MAX")],
        &[(3, 3, "        x == core::i32::MAX")],
    );
    assert!(
        !in_assert.is_empty(),
        "assert! argument text keeps its probe"
    );
    assert!(token_macro_lines("fn f() {\n    éassert!(\n        x\n    );\n}\n").is_empty());
}

#[test]
fn trivia_before_the_bang_still_reads_as_a_token_macro() {
    for source in [
        "fn f() {\n    let s = stringify !(\n        i32::MAX\n    );\n}\n",
        "fn f() {\n    let s = stringify\n        !(\n        i32::MAX\n    );\n}\n",
        "fn f() {\n    let s = stringify /* c */ !(\n        i32::MAX\n    );\n}\n",
    ] {
        let lines = token_macro_lines(source);
        assert!(
            lines.contains(&3) || lines.contains(&4),
            "{source}: {lines:?}"
        );
    }
    assert!(observes_tokens("dbg !(core::i32::MAX);"));
    assert!(observes_tokens("assert /* c */ !(x);"));
    assert!(!observes_tokens("let ok = dbg != 1;"));
    let spaced = "fn f() {\n    let s = stringify !(\n        i32::MAX\n    );\n}\n";
    let probes = block_probes(
        spaced,
        &[(3, "        i32::MAX")],
        &[(3, 3, "        core::i32::MAX")],
    );
    assert!(
        !probes.is_empty(),
        "continuation-only change keeps its probe"
    );
    let unclosed = "assert!(x == 1;\n".repeat(2000);
    assert!(token_macro_lines(&unclosed).len() >= 2000);
    for (prefix, gap, after_bang) in [("\u{85}", "", ""), ("", "\u{85}", ""), ("", "", "\u{85}")] {
        let source = format!(
            "fn f() {{\n    let s = {prefix}stringify{gap}!{after_bang}(\n        i32::MAX\n    );\n}}\n"
        );
        let probes = block_probes(
            &source,
            &[(3, "        i32::MAX")],
            &[(3, 3, "        core::i32::MAX")],
        );
        assert!(!probes.is_empty(), "{source:?}");
    }
    let combining = "fn f() {\n    e\u{301}assert!(\n        x\n    );\n}\n";
    assert!(token_macro_lines(combining).is_empty());
}

#[test]
fn a_respelled_signature_line_seeds_no_probe_but_a_changed_one_does() {
    let neutral = shapes_probes(
        "fn next(&mut self) -> Option<Chunk<'_>> {",
        "fn next(&mut self) -> Option<Chunk> {",
        &[],
        "",
    );
    assert!(neutral.is_empty(), "{neutral:?}");
    let changed = shapes_probes(
        "fn next(&mut self) -> Option<Chunk<'_>> {",
        "fn next(&mut self) -> Option<Other> {",
        &[],
        "",
    );
    assert!(!changed.is_empty());
}

/// #9166: rustfmt spacing and trailing-comment spacing seed no probes; token
/// merges and literal whitespace stay probed.
#[test]
fn whitespace_only_line_edits_seed_no_probe() {
    for (added, removed) in [
        (
            "self.0 as usize  ==  filter_as_usize(other.0)",
            "self.0 as usize == filter_as_usize(other.0)",
        ),
        (
            "'\\x1b' => self.inner.write_str(\"\\\\x1b\")?, // ESC",
            "'\\x1b' => self.inner.write_str(\"\\\\x1b\")?,  // ESC",
        ),
    ] {
        assert!(
            is_whitespace_or_comment_spacing_only_change(added, removed),
            "{added} vs {removed}"
        );
    }
    assert!(!is_whitespace_or_comment_spacing_only_change(
        "let x = a && b;",
        "let x = a & & b;",
    ));
    assert!(!is_whitespace_or_comment_spacing_only_change(
        r#"let x = "a b";"#,
        r#"let x = "a  b";"#,
    ));
    let source = "match c {\n    'a' => f()?, // ESC\n    _ => {}\n}\n";
    let probes = block_probes(
        source,
        &[(2, "    'a' => f()?, // ESC")],
        &[(2, 2, "    'a' => f()?,  // ESC")],
    );
    assert!(probes.is_empty(), "{probes:?}");
    let column_shift = block_probes(
        "fn f() {\n    let c = column!();\n}\n",
        &[(2, "    let c = column!();")],
        &[(2, 2, "    let c  = column!();")],
    );
    assert!(
        !column_shift.is_empty(),
        "column!() column move keeps its probe: {column_shift:?}"
    );
    let multiline = "fn f() -> String {\n    format!(\"a\n        b c\n        end\")\n}\n";
    let string_interior = block_probes(multiline, &[(3, "        b c")], &[(3, 3, "        b  c")]);
    assert!(
        !string_interior.is_empty(),
        "multiline literal interior whitespace keeps its probe: {string_interior:?}"
    );
}

/// #16960: token-preserving Rust whitespace formatting (`&mut*self.value` ->
/// `&mut *self.value`, operator/delimiter spacing, rewrap) seeds no probes;
/// token joins, literal whitespace, token/position macros, and real edits keep theirs.
#[test]
fn token_preserving_whitespace_formatting_seeds_no_probe() {
    for (added, removed) in [
        ("    &mut *self.value", "    &mut*self.value"),
        ("    & *self.value", "    &*self.value"),
        ("    let y = a + b;", "    let y = a+b;"),
        ("    f(x, y);", "    f( x,y );"),
    ] {
        assert!(
            is_whitespace_or_comment_spacing_only_change(added, removed),
            "{added} vs {removed}"
        );
    }
    for (added, removed) in [
        ("    let x = a && b;", "    let x = a & & b;"),
        ("    let x = 1..=5;", "    let x = 1.. =5;"),
        (r#"    let x = "a b";"#, r#"    let x = "a  b";"#),
        (
            r##"    let x = r#"foo"#;"##,
            r##"    let x = r # "foo" #;"##,
        ),
        (
            "    let s = stringify!(&mut *self.value);",
            "    let s = stringify!(&mut*self.value);",
        ),
        ("    &*self.value", "    &mut*self.value"),
    ] {
        assert!(
            !is_whitespace_or_comment_spacing_only_change(added, removed),
            "must fail closed: {added} vs {removed}"
        );
    }

    let deref_source = "impl<T> Guard<T> {\n    fn deref_mut(&mut self) -> &mut T {\n        &mut *self.value\n    }\n}\n";
    let deref_probes = block_probes(
        deref_source,
        &[(3, "        &mut *self.value")],
        &[(3, 3, "        &mut*self.value")],
    );
    assert!(
        deref_probes.is_empty(),
        "formatting-only `&mut*self.value` -> `&mut *self.value` must seed no probe: {deref_probes:?}"
    );

    let reindented_deref = block_probes(
        deref_source,
        &[(3, "        &mut *self.value")],
        &[(3, 3, "    &mut*self.value")],
    );
    assert!(
        reindented_deref.is_empty(),
        "reindented token-preserving formatting must seed no probe: {reindented_deref:?}"
    );

    let rewrapped_source = "fn deref_mut(&mut self) -> &mut T {\n    &mut *self.value\n}\n";
    let rewrapped_probes = block_probes(
        rewrapped_source,
        &[
            (1, "fn deref_mut(&mut self) -> &mut T {"),
            (2, "    &mut *self.value"),
            (3, "}"),
        ],
        &[(
            1,
            1,
            "fn deref_mut(&mut self) -> &mut T { &mut*self.value }",
        )],
    );
    assert!(
        rewrapped_probes.is_empty(),
        "rewrapped token-preserving formatting must seed no probe: {rewrapped_probes:?}"
    );

    let stringify_probes = block_probes(
        "fn f() -> &'static str {\n    stringify!(&mut *self.value)\n}\n",
        &[(2, "    stringify!(&mut *self.value)")],
        &[(2, 2, "    stringify!(&mut*self.value)")],
    );
    assert!(
        !stringify_probes.is_empty(),
        "stringify! observes spacing and must keep its probe: {stringify_probes:?}"
    );

    let real_edit_probes = block_probes(
        "fn f(x: u32) -> u32 {\n    x + 2\n}\n",
        &[(2, "    x + 2")],
        &[(2, 2, "    x+1")],
    );
    assert!(
        !real_edit_probes.is_empty(),
        "token change beside spacing change must keep its probe: {real_edit_probes:?}"
    );
}

/// #16960 review: a continuation line inside a custom macro invocation
/// carries no `!` itself, but the macro receives its input as a token tree
/// whose punctuation jointness spacing can change, so a spacing-only edit
/// there must keep its probe. Known spacing-neutral macros keep the
/// formatting-only filter.
#[test]
fn custom_macro_continuation_spacing_change_keeps_its_probe() {
    let source = "macro_rules! custom_macro { () => {}; }\nfn f() {\n    custom_macro!(\n        a + +b\n    );\n}\n";
    let probes = block_probes(source, &[(4, "        a ++b")], &[(4, 4, "        a + +b")]);
    assert!(
        !probes.is_empty(),
        "custom macro continuation spacing change keeps its probe: {probes:?}"
    );

    let vec_source = "fn f() -> Vec<u32> {\n    vec![\n        1 + 2,\n    ]\n}\n";
    let vec_probes = block_probes(
        vec_source,
        &[(3, "        1+2,")],
        &[(3, 3, "        1 + 2,")],
    );
    assert!(
        vec_probes.is_empty(),
        "vec! formatting stays formatting-only: {vec_probes:?}"
    );
}

#[test]
fn uneven_rewrap_inside_custom_macro_keeps_its_probes() {
    let source = "macro_rules! custom_macro { () => {}; }\nfn f() {\n    custom_macro!(\n        a ++b, c);\n}\n";
    let probes = block_probes(
        source,
        &[(4, "        a ++b, c);")],
        &[(4, 4, "        a + +b,"), (5, 4, "        c);")],
    );
    assert!(
        !probes.is_empty(),
        "uneven rewrap inside a custom macro keeps its probes: {probes:?}"
    );
}

#[test]
fn locally_defined_macro_shadowing_a_neutral_name_keeps_its_probes() {
    let source =
        "macro_rules! vec { () => {}; }\nfn f() {\n    vec![\n        1 + +2,\n    ];\n}\n";
    let probes = block_probes(
        source,
        &[(4, "        1 ++2,")],
        &[(4, 4, "        1 + +2,")],
    );
    assert!(
        !probes.is_empty(),
        "a locally defined vec! is a custom macro and keeps its probes: {probes:?}"
    );
}

/// #16960 review: `if !(` is a unary negation, not a macro named `if`, so a
/// formatting-only respacing inside the condition stays formatting-only; a
/// real custom macro beside it keeps its probe.
#[test]
fn negated_condition_is_not_a_custom_macro_invocation() {
    let source =
        "fn f(x: i32) -> bool {\n    if !(x > 0) {\n        return true;\n    }\n    false\n}\n";
    let probes = block_probes(
        source,
        &[(2, "    if !(x > 0) {")],
        &[(2, 2, "    if !(x  > 0) {")],
    );
    assert!(
        probes.is_empty(),
        "formatting-only negated condition seeds no probe: {probes:?}"
    );
    assert!(custom_macro_lines(source).is_empty());
    let returned = "fn f(x: i32) -> bool {\n    return !(x > 0);\n}\n";
    assert!(custom_macro_lines(returned).is_empty());
    let control = "macro_rules! custom_macro { () => {}; }\nfn f() {\n    if !(true) {}\n    custom_macro!(\n        a + +b\n    );\n}\n";
    assert_eq!(
        custom_macro_lines(control).into_iter().collect::<Vec<_>>(),
        vec![4, 5, 6]
    );
}

/// #11613: whether a familiar macro is rebound is read from the whole file
/// once per macro name, not once per invocation. zed's test files hold
/// thousands of `vec!` calls.
#[test]
fn a_familiar_macro_is_read_for_rebinding_once_per_name() {
    let source = |calls: usize| {
        let body = "    let _ = (vec![1], format!(\"a\"));\n".repeat(calls);
        format!("fn f() {{\n{body}}}\n")
    };
    let scans = |source: &str| {
        let before = REBIND_SCANS.with(std::cell::Cell::get);
        assert!(custom_macro_lines(source).is_empty());
        REBIND_SCANS.with(std::cell::Cell::get) - before
    };
    assert_eq!(scans(&source(1)), 2);
    assert_eq!(scans(&source(50)), 2);
    // A rebound name still marks each of its invocations.
    let rebound = "use mine::vec;\nfn f() {\n    vec![1];\n    vec![2];\n}\n";
    assert_eq!(
        custom_macro_lines(rebound).into_iter().collect::<Vec<_>>(),
        vec![3, 4]
    );
}

/// #16960 review: Rust reports `column!()` from the start of its full path,
/// so respacing a `std::` qualifier on the line above moves the value and
/// keeps its probe.
#[test]
fn respaced_qualifier_line_of_a_split_column_invocation_keeps_its_probe() {
    let source = "fn f() -> u32 {\n    let c = std::\n    column!();\n    c\n}\n";
    assert_eq!(
        position_macro_lines(source).into_iter().collect::<Vec<_>>(),
        vec![2, 3]
    );
    let probes = block_probes(
        source,
        &[(2, "    let c = std::")],
        &[(2, 2, "    let c=std::")],
    );
    assert!(
        !probes.is_empty(),
        "respaced qualifier of a split column! keeps its probe: {probes:?}"
    );
}

/// #16960 review: a familiar spacing-neutral name bound to another macro
/// (`logging::format!`, or an import/alias of that name) may observe token
/// spelling, so its input fails closed; `std::format!` and bare `format!`
/// stay spacing-neutral.
#[test]
fn rebound_spacing_neutral_macro_name_fails_closed() {
    let qualified =
        "fn f(x: &mut u8) -> String {\n    logging::format!(\n        &mut *x\n    )\n}\n";
    let probes = block_probes(
        qualified,
        &[(3, "        &mut *x")],
        &[(3, 3, "        &mut*x")],
    );
    assert!(
        !probes.is_empty(),
        "qualified non-std format! keeps its probe: {probes:?}"
    );
    let imported = "use logging::stringify_alias as format;\nfn f(x: &mut u8) -> String {\n    format!(\n        \"{}\", &mut *x\n    )\n}\n";
    assert!(
        !custom_macro_lines(imported).is_empty(),
        "an alias bound to `format` makes format! custom"
    );
    let std_qualified = "fn f() -> Vec<u32> {\n    std::vec![\n        1 + 2,\n    ]\n}\n";
    assert!(custom_macro_lines(std_qualified).is_empty());
    let bare = "fn f() -> Vec<u32> {\n    vec![\n        1 + 2,\n    ]\n}\n";
    assert!(custom_macro_lines(bare).is_empty());
    let std_probes = block_probes(
        std_qualified,
        &[(3, "        1+2,")],
        &[(3, 3, "        1 + 2,")],
    );
    assert!(
        std_probes.is_empty(),
        "std::vec! formatting stays formatting-only: {std_probes:?}"
    );
}

/// #14175: a trailing line comment added, removed or reworded beside
/// unchanged code seeds no probe; a changed token beside it, and a `//`
/// that is string or block-comment content, keep theirs.
#[test]
fn trailing_line_comment_only_edits_seed_no_probe() {
    let source = |line: &str| format!("fn f(total: u32) -> u32 {{\n{line}\n    total\n}}\n");
    let probes = |added: &str, removed: &str| {
        block_probes(&source(added), &[(2, added)], &[(2, 2, removed)])
    };
    for (added, removed) in [
        // Added, removed, reworded.
        ("    if total > 100 { // big orders", "    if total > 100 {"),
        ("    if total > 100 {", "    if total > 100 { // big orders"),
        (
            "    if total > 100 { // large",
            "    if total > 100 { // big",
        ),
        // Spacing before the comment and a string beside it.
        ("    log(\"a // b\");   // note", "    log(\"a // b\");"),
        ("    let c = '/'; // slash", "    let c = '/'; // divide"),
    ] {
        let seeded = probes(added, removed);
        assert!(seeded.is_empty(), "{added} vs {removed}: {seeded:?}");
    }
    for (added, removed) in [
        // The code changed too.
        (
            "    if total >= 100 { // big orders",
            "    if total > 100 {",
        ),
        ("    if total > 100 { // big", "    if total > 10 { // big"),
        // The `//` is string content on one or both sides.
        ("    log(\"a // c\");", "    log(\"a // b\");"),
        ("    log(\"a\"); // b", "    log(\"a // b\");"),
        // The `//` sits in a block comment that then closes onto code.
        ("    /* x // y */ g(total);", "    /* x // y */ h(total);"),
        // Indentation is code layout the whitespace rule owns.
        ("        g(total); // note", "    g(total);"),
    ] {
        let seeded = probes(added, removed);
        assert!(!seeded.is_empty(), "{added} vs {removed} lost its probe");
    }
    // The closing line of a multi-line string: the first `//` is string
    // content, so rewording it changes the value.
    let multiline =
        "fn f() -> &'static str {\n    let s = \"open\n  see // here\"; // note\n    s\n}\n";
    let string_tail = block_probes(
        multiline,
        &[(3, "  see // here\"; // note")],
        &[(3, 3, "  see // there\"; // note")],
    );
    assert!(
        !string_tail.is_empty(),
        "a `//` inside a multi-line string keeps its probe"
    );
    let comment_tail = block_probes(
        multiline,
        &[(3, "  see // here\"; // note")],
        &[(3, 3, "  see // here\"; // remark")],
    );
    assert!(comment_tail.is_empty(), "{comment_tail:?}");

    assert!(
        !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
            "a(); // x",
            Some(5),
            "a(); // x",
            Some(5)
        )
    );
    assert!(
        !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
            "a();", None, "a(); ", None
        )
    );
    // A column that does not land on `//` in the changed text.
    assert!(
        !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
            "a(); // x",
            Some(4),
            "a();",
            None
        )
    );
    assert!(
        !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
            "a(); // x",
            Some(40),
            "a();",
            None
        )
    );
    // A line that is only a comment is not this rule's subject.
    assert!(
        !super::super::unchanged_code_line::is_trailing_line_comment_only_change(
            "    // x",
            Some(4),
            "    // y",
            Some(4)
        )
    );
    assert_eq!(
        super::super::unchanged_code_line::line_comment_columns(
            "a(); // x\nlet u = \"http://h\";\n  b(); // y\n"
        ),
        std::collections::BTreeMap::from([(1, 5), (3, 7)])
    );
}

/// #14175: a positional pair with the same text (a line-ending rewrite,
/// a final newline added or removed) seeds no probe, also beside a real
/// edit in the same block and for punctuation-only lines; the edited line
/// keeps its probe.
#[test]
fn line_ending_only_pairs_seed_no_probe() {
    let source = "pub fn discount(total: u32) -> u32 {\r\n    if total > 100 {\r\n        total - 10\r\n    } else {\r\n        total\r\n    }\r\n}\r\n";
    let lines = [
        "pub fn discount(total: u32) -> u32 {",
        "    if total > 100 {",
        "        total - 10",
        "    } else {",
        "        total",
        "    }",
        "}",
    ];
    let added = lines
        .iter()
        .enumerate()
        .map(|(at, text)| (at + 1, *text))
        .collect::<Vec<_>>();
    let removed = lines
        .iter()
        .enumerate()
        .map(|(at, text)| (at + 1, 1, *text))
        .collect::<Vec<_>>();
    let churn = block_probes(source, &added, &removed);
    assert!(churn.is_empty(), "{churn:?}");

    // The same rewrite with one real edit: only that line is probed.
    let mut edited = removed.clone();
    edited[1] = (2, 1, "    if total >= 100 {");
    let mixed = block_probes(source, &added, &edited);
    assert!(!mixed.is_empty(), "the edited line lost its probe");
    assert!(
        mixed.iter().all(|probe| probe.location.line == 2),
        "{mixed:?}"
    );

    // A diff file with CRLF line endings leaves the carriage return on
    // one side only.
    let one_sided = block_probes(
        "fn f(total: u32) -> u32 {\n    total - 10\n}\n",
        &[(2, "    total - 10")],
        &[(2, 2, "    total - 10\r")],
    );
    assert!(one_sided.is_empty(), "{one_sided:?}");
}

#[test]
fn behavior_neutral_respellings_seed_no_probe() {
    for (added, removed) in [
        (
            "fn next(&mut self) -> Option<Result<Chunk<'_>>> {",
            "fn next(&mut self) -> Option<Result<Chunk>> {",
        ),
        (
            "let max = SmallIndex::new_unchecked(i32::MAX as usize - 1);",
            "let max = SmallIndex::new_unchecked(core::i32::MAX as usize - 1);",
        ),
    ] {
        assert!(is_behavior_neutral_respelling(added, removed), "{added}");
    }
    for (added, removed) in [
        ("if digit >= b'9' {", "if digit > b'9' {"),
        ("let max = u32::MAX;", "let max = u32::MIN;"),
        ("let max = i32::MAX - 1;", "let max = core::i32::MAX;"),
        ("let max = u32::MAX;", "let max = u32::MAX;"),
        (
            r#"panic!("bad i32::MAX")"#,
            r#"panic!("bad core::i32::MAX")"#,
        ),
        ("x = myi32::MAX;", "x = mycore::i32::MAX;"),
        ("x = foo::u8::MAX;", "x = foo::std::u8::MAX;"),
    ] {
        assert!(!is_behavior_neutral_respelling(added, removed), "{added}");
    }
}

/// #6995: a predicate shape narrower than its line takes the same span
/// of the old line as `before`, so the two sides read alike
/// (`a > b` / `a >= b`, not `if a > b {` / `a >= b`).
#[test]
fn predicate_before_is_cut_to_the_parser_shape_span() {
    let probes = single_shape_probes(
        "if string.len() >= MAX_LEN {",
        "if string.len() > MAX_LEN {",
        ProbeShapeKind::Predicate,
        "string.len() >= MAX_LEN",
        "",
    );

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.family, ProbeFamily::Predicate);
    assert_eq!(probe.after.as_deref(), Some("string.len() >= MAX_LEN"));
    assert_eq!(probe.before.as_deref(), Some("string.len() > MAX_LEN"));
}

#[test]
fn predicate_before_keeps_the_whole_old_line_when_the_body_changes_too() {
    // #15420: classifiers rebuild the old owner from `before`
    // (`guard_side_flip` reads a changed `Err` payload from it), so a
    // condition-plus-body edit must not cut the old line.
    let probes = single_shape_probes(
        "if total > 200 { total - 25 } else { total }",
        "if total >= 100 { total - 10 } else { total }",
        ProbeShapeKind::Predicate,
        "total > 200",
        "",
    );

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.after.as_deref(), Some("total > 200"));
    assert_eq!(
        probe.before.as_deref(),
        Some("if total >= 100 { total - 10 } else { total }")
    );
}

/// `with_old_arm_body` over the old source rebuilt from `index`, as the
/// probe builder shares it per file.
fn joined_old_arm(line: &str, changed: &ChangedFile, index: &RustIndex) -> String {
    let old = super::super::classify::old_source(index, changed);
    with_old_arm_body(line, changed, old.as_deref())
}

/// #5992 review: an uncut old arm head is joined with the next old
/// line, removed or kept as context, so it never reads as a head cut of
/// the current line; other old lines come back unchanged.
#[test]
fn an_uncut_old_arm_head_carries_its_old_body() {
    let line = |line: usize, text: &str| ChangedLine {
        line,
        new_side_line: line,
        text: text.to_string(),
    };
    // Old: `match n {` / `0 =>` / `0,` / `1..=4 =>` / `2,` / `_ => 0,` / `}`
    // New: `match n {` / `1..=2 => 3,` / `1..=5 =>` / `2,` / `_ => 0,` / `}`
    let new_source = "match n {\n    1..=2 => 3,\n    1..=5 =>\n        2,\n    _ => 0,\n}\n";
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![line(2, "    1..=2 => 3,"), line(3, "    1..=5 =>")],
        removed_lines: vec![
            line(2, "    0 =>"),
            line(3, "        0,"),
            line(4, "    1..=4 =>"),
        ],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            PathBuf::from("src/lib.rs"),
            FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: new_source.into(),
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    // The next old line was removed.
    assert_eq!(joined_old_arm("0 =>", &changed, &index), "0 => 0,");
    // The next old line was kept as context (review residual).
    assert_eq!(joined_old_arm("1..=4 =>", &changed, &index), "1..=4 => 2,");
    assert_eq!(joined_old_arm("_ => 0,", &changed, &index), "_ => 0,");
    // Two heads with this text and different old bodies: which one was
    // paired is not known, so the head is marked unread.
    let mut duplicated = changed.clone();
    duplicated.removed_lines.push(line(6, "    1..=4 =>"));
    assert_eq!(
        joined_old_arm("1..=4 =>", &duplicated, &index),
        "1..=4 => /* old body unread */"
    );
    // One of the duplicated heads has no non-blank next old line.
    let mut blank_after = changed.clone();
    blank_after.removed_lines.push(line(8, "    1..=4 =>"));
    assert_eq!(
        joined_old_arm("1..=4 =>", &blank_after, &index),
        "1..=4 => /* old body unread */"
    );
    // Without the old file the head is marked unread.
    let unindexed = RustIndex::default();
    assert_eq!(
        joined_old_arm("1..=4 =>", &changed, &unindexed),
        "1..=4 => /* old body unread */"
    );
}

/// #5992 review: a head-only arm line whose "cut" is the whole old
/// line still reaches arm selection with its old body joined, never as
/// a bare head that reads like a cut of this line.
#[test]
fn a_whole_line_head_cut_carries_its_old_body() {
    let probes = single_shape_probes(
        "    1..=8 =>",
        "    1..=9 =>",
        ProbeShapeKind::MatchArm,
        "1..=8 =>",
        "match n {\n    0 => 0,\n    1..=8 =>\n        \"many\",\n    _ => \"x\",\n}\n",
    );

    let arm = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::MatchArm);
    assert_eq!(
        arm.and_then(|probe| probe.before.as_deref()),
        Some("1..=9 => \"many\",")
    );
    // A trailing comment after the old head still leaves its body on
    // the next line, and the joined text drops the comment.
    let probes = single_shape_probes(
        "    1..=8 => // many",
        "    1..=9 => // many",
        ProbeShapeKind::MatchArm,
        "1..=8 =>",
        "match n {\n    0 => 0,\n    1..=8 => // many\n        \"many\",\n    _ => \"x\",\n}\n",
    );
    let arm = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::MatchArm);
    assert_eq!(
        arm.and_then(|probe| probe.before.as_deref()),
        Some("1..=9 => \"many\",")
    );
}

/// #5992 review: when the diff changes another arm of the same
/// function, a changed pattern keeps its whole old line, so arm
/// selection never reads the rest of the current `match` as the
/// original one.
#[test]
fn a_changed_pattern_keeps_its_whole_old_line_when_another_arm_changed() {
    let path = PathBuf::from("src/lib.rs");
    let line = |line: usize, text: &str| ChangedLine {
        line,
        new_side_line: line,
        text: text.to_string(),
    };
    let function = FunctionFact {
        id: SymbolId("f".to_string()),
        name: "f".to_string(),
        file: path.clone(),
        start_line: 1,
        end_line: 7,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: vec![],
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![function],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    // Old `9 =>` / `1..=8 =>` become new `0 =>` / `1..=9 =>`.
    let both = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            line(3, "        0 => \"zero\","),
            line(4, "        1..=9 => \"digit\","),
        ],
        removed_lines: vec![
            line(3, "        9 => \"digit\","),
            line(4, "        1..=8 => \"digit\","),
        ],
    };
    let line8 = "        1..=8 => \"digit\",";
    assert!(keeps_whole_old_arm(line8, "1..=9 =>", 4, &both, &index));
    // A guarded arm keeps its cut: arm selection never judges it.
    assert!(!keeps_whole_old_arm(
        "        x if x < 8 => \"digit\",",
        "x if x < 9 =>",
        4,
        &both,
        &index
    ));
    // One changed arm keeps its cut.
    let one = ChangedFile {
        path,
        added_lines: vec![line(4, "        1..=9 => \"digit\",")],
        removed_lines: vec![line(4, line8)],
    };
    assert!(!keeps_whole_old_arm(line8, "1..=9 =>", 4, &one, &index));
}

/// #7020: an edit inside a match arm's head cuts `before` to the old
/// head (`x if x < 10 =>`), so the arm body does not read as deleted.
#[test]
fn match_arm_head_edit_cuts_before_to_the_old_head() {
    let probes = single_shape_probes(
        "x if x <= 10 => panic!(\"old\"),",
        "x if x < 10 => panic!(\"old\"),",
        ProbeShapeKind::MatchArm,
        "x if x <= 10 =>",
        "",
    );

    let arm = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::MatchArm);
    assert_eq!(
        arm.and_then(|probe| probe.before.as_deref()),
        Some("x if x < 10 =>"),
        "{probes:?}"
    );
}

/// #5312: the span cut is not predicate-only. A return shape narrower
/// than its line (the trailing `;` is framing) takes the same span of
/// the old line, so `before` reads against `after` like for like.
#[test]
fn return_value_before_is_cut_to_the_parser_shape_span() {
    let probes = single_shape_probes(
        "return Err(ParseError::InvalidData);",
        "return Err(ParseError::UnexpectedEof);",
        ProbeShapeKind::ReturnValue,
        "return Err(ParseError::InvalidData)",
        "",
    );

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.family, ProbeFamily::ReturnValue);
    assert_eq!(
        probe.after.as_deref(),
        Some("return Err(ParseError::InvalidData)")
    );
    assert_eq!(
        probe.before.as_deref(),
        Some("return Err(ParseError::UnexpectedEof)")
    );
}

/// #5312: a call shape narrower than its line takes the same span of
/// the old line, like every other non-arm canonical shape.
#[test]
fn call_deletion_before_is_cut_to_the_parser_shape_span() {
    let probes = single_shape_probes(
        "record_effect(rows);",
        "record_effect(&mut Vec::new());",
        ProbeShapeKind::CallDeletion,
        "record_effect(rows)",
        "fn format() {\nrecord_effect(rows);\n}\n",
    );

    assert_eq!(probes.len(), 1);
    let probe = &probes[0];
    assert_eq!(probe.family, ProbeFamily::CallDeletion);
    assert_eq!(probe.after.as_deref(), Some("record_effect(rows)"));
    assert_eq!(
        probe.before.as_deref(),
        Some("record_effect(&mut Vec::new())")
    );
}

/// #7037: a changed scrutinee is cut to the old scrutinee without the
/// brace. #14722: no arm changed, so the header is not a match-arm probe;
/// it reads as an unclassified change.
#[test]
fn match_scrutinee_edit_cuts_before_to_the_old_scrutinee() {
    let probes = single_shape_probes(
        "match kind.trim() {",
        "match kind {",
        ProbeShapeKind::MatchArm,
        "match kind.trim()",
        "",
    );

    assert!(
        probes
            .iter()
            .all(|probe| probe.family != ProbeFamily::MatchArm),
        "{probes:?}"
    );
    let header = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::StaticUnknown);
    assert_eq!(
        header.and_then(|probe| probe.before.as_deref()),
        Some("match kind"),
        "{probes:?}"
    );
}

/// #14722: a scrutinee edit whose changed comparison is its own shape is
/// that predicate's finding; the header adds no second probe.
#[test]
fn a_scrutinee_predicate_edit_is_the_predicate_probe_alone() {
    let probes = shapes_probes(
        "match a >= b {",
        "match a > b {",
        &[
            (ProbeShapeKind::MatchArm, "match a >= b"),
            (ProbeShapeKind::Predicate, "a >= b"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::Predicate], "{probes:?}");
}

/// #14722: a comparison that sits unchanged inside the scrutinee does
/// not carry an edit elsewhere in it, so the header keeps the only
/// probe; the unchanged comparison is no finding of its own.
#[test]
fn an_unchanged_comparison_in_the_scrutinee_does_not_carry_the_edit() {
    let probes = shapes_probes(
        "match bar(a >= b) {",
        "match foo(a >= b) {",
        &[
            (ProbeShapeKind::MatchArm, "match bar(a >= b)"),
            (ProbeShapeKind::Predicate, "a >= b"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
    assert_eq!(
        probes[0].before.as_deref(),
        Some("match foo(a >= b)"),
        "{probes:?}"
    );
}

/// #14722: a comparison outside the header whose text also appears
/// inside it (in a string literal) is not the header's carrier: its text
/// is not unique on the line, so it owns no cut of the edit.
#[test]
fn a_same_text_comparison_outside_the_header_does_not_carry_the_edit() {
    let probes = shapes_probes(
        "let marker = x > 0; match tag(\"x > 0\", after()) {",
        "let marker = x > 0; match tag(\"x > 0\", before()) {",
        &[
            (ProbeShapeKind::Predicate, "x > 0"),
            (ProbeShapeKind::MatchArm, "match tag(\"x > 0\", after())"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
    assert_eq!(
        probes[0].before.as_deref(),
        Some("match tag(\"x > 0\", before())"),
        "{probes:?}"
    );
}

/// #14722: a respelled integer inside the scrutinee (`Some(21)` to
/// `Some(0x15)`) holds the whole edit but is dropped as no change of
/// value, so it cannot license dropping the header too: the line keeps
/// the header's unclassified probe.
#[test]
fn a_respelled_return_in_the_scrutinee_does_not_drop_the_header() {
    let probes = shapes_probes(
        "match pick(Some(0x15)) {",
        "match pick(Some(21)) {",
        &[
            (ProbeShapeKind::MatchArm, "match pick(Some(0x15))"),
            (ProbeShapeKind::ReturnValue, "Some(0x15)"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
    assert_eq!(
        probes[0].before.as_deref(),
        Some("match pick(Some(21))"),
        "{probes:?}"
    );
}

/// #14722: a return value whose cut ends where the edit starts
/// (`f(Some(1), 2)` to `f(Some(1))`) owns a cut but is dropped as an
/// unchanged return, so it cannot license dropping the header too.
#[test]
fn an_unchanged_return_beside_the_scrutinee_edit_does_not_drop_the_header() {
    let probes = shapes_probes(
        "match f(Some(1)) {",
        "match f(Some(1), 2) {",
        &[
            (ProbeShapeKind::MatchArm, "match f(Some(1))"),
            (ProbeShapeKind::ReturnValue, "Some(1)"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
}

/// #14722: a comparison that did change, beside a second edit in the
/// same scrutinee (`(a >= b, c)` to `(a > b, d)`), owns no single cut
/// but is not the old line's text, so it keeps its own finding beside
/// the header's unclassified one.
#[test]
fn a_changed_comparison_beside_a_second_scrutinee_edit_is_kept() {
    let probes = shapes_probes(
        "match (a > b, d) {",
        "match (a >= b, c) {",
        &[
            (ProbeShapeKind::MatchArm, "match (a > b, d)"),
            (ProbeShapeKind::Predicate, "a > b"),
        ],
        "",
    );

    let mut families = probes
        .iter()
        .map(|probe| probe.family.as_str().to_string())
        .collect::<Vec<_>>();
    families.sort();
    assert_eq!(families, vec!["predicate", "static_unknown"], "{probes:?}");
}

/// #14722 review: a comparison whose text occurs in the old line only
/// inside a longer identifier (`total > limit` in `subtotal > limit`)
/// changed, so it keeps its own probe beside the unclassified header.
#[test]
fn a_comparison_found_only_inside_an_old_identifier_is_kept() {
    let probes = shapes_probes(
        "match (total > limit, true) {",
        "match (subtotal > limit, false) {",
        &[
            (ProbeShapeKind::MatchArm, "match (total > limit, true)"),
            (ProbeShapeKind::Predicate, "total > limit"),
        ],
        "",
    );

    let mut families = probes
        .iter()
        .map(|probe| probe.family.as_str().to_string())
        .collect::<Vec<_>>();
    families.sort();
    assert_eq!(families, vec!["predicate", "static_unknown"], "{probes:?}");
}

/// #14722 review: the old line holding the comparison's text only as
/// part of a longer operand (`total > limit.max`, `x.total > limit`) does
/// not make the comparison unchanged, so it keeps its own probe.
#[test]
fn a_comparison_found_only_inside_a_longer_old_operand_is_kept() {
    for removed in [
        "match (total > limit.max, false) {",
        "match (x.total > limit, false) {",
        "match (total > limit as u64, false) {",
        "match (total > limit | mask, false) {",
        "match (total > limit << 1, false) {",
        "match (total > limit!(x), false) {",
        "match (a | total > limit, false) {",
        "match (a >> total > limit, false) {",
    ] {
        let probes = shapes_probes(
            "match (total > limit, true) {",
            removed,
            &[
                (ProbeShapeKind::MatchArm, "match (total > limit, true)"),
                (ProbeShapeKind::Predicate, "total > limit"),
            ],
            "",
        );

        let mut families = probes
            .iter()
            .map(|probe| probe.family.as_str().to_string())
            .collect::<Vec<_>>();
        families.sort();
        assert_eq!(
            families,
            vec!["predicate", "static_unknown"],
            "{removed}: {probes:?}"
        );
    }
}

/// #14722 review: a `=>` inside a string literal in the scrutinee is not
/// an arm, so the scrutinee-only header still reads as unclassified.
#[test]
fn a_string_arrow_in_the_scrutinee_does_not_keep_a_match_arm() {
    let probes = shapes_probes(
        "match text.find(\"=>\") {",
        "match text.rfind(\"=>\") {",
        &[(ProbeShapeKind::MatchArm, "match text.find(\"=>\")")],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::StaticUnknown], "{probes:?}");
}

/// #14722: an arm edit on a line that also holds the header reaches past
/// the scrutinee, so the header stays a match-arm probe and is never
/// read as an unclassified scrutinee edit.
#[test]
fn an_arm_edit_beside_an_unchanged_header_stays_a_match_arm() {
    let probes = shapes_probes(
        "match kind { 0 => 2, _ => 9 }",
        "match kind { 0 => 1, _ => 9 }",
        &[
            (ProbeShapeKind::MatchArm, "match kind"),
            (ProbeShapeKind::MatchArm, "0 =>"),
        ],
        "",
    );

    assert!(
        probes
            .iter()
            .all(|probe| probe.family != ProbeFamily::StaticUnknown),
        "{probes:?}"
    );
    // The edit reaches past the scrutinee, so the header keeps its
    // match-arm probe over the whole old line.
    assert!(
        probes.iter().any(|probe| {
            probe.family == ProbeFamily::MatchArm
                && probe.before.as_deref() == Some("match kind { 0 => 1, _ => 9 }")
        }),
        "{probes:?}"
    );
}

/// #7020: a body edit falls outside the head shape, so `before` keeps
/// the whole old arm that `tuple_match` parses for its old result.
#[test]
fn match_arm_body_edit_keeps_the_whole_old_arm() {
    let probes = single_shape_probes(
        "(true, false) => \"new\",",
        "(true, false) => \"old\",",
        ProbeShapeKind::MatchArm,
        "(true, false) =>",
        "",
    );

    let arm = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::MatchArm);
    assert_eq!(
        arm.and_then(|probe| probe.before.as_deref()),
        Some("(true, false) => \"old\","),
        "{probes:?}"
    );
}

/// #7074: an arm-head edit leaves the arm's return value untouched, so
/// the line carries only the arm probe, not a return-value probe that
/// would ask for a discriminator of a value that never changed.
#[test]
fn arm_head_edit_drops_the_unchanged_return_value() {
    let probes = shapes_probes(
        "\"warning\" | \"warn\" => Ok(Level::Warn),",
        "\"warn\" => Ok(Level::Warn),",
        &[
            (ProbeShapeKind::MatchArm, "\"warning\" | \"warn\" =>"),
            (ProbeShapeKind::ReturnValue, "Ok(Level::Warn)"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert!(families.contains(&ProbeFamily::MatchArm), "{probes:?}");
    assert!(!families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
}

/// #7074 control: a body edit changes the return value itself, so its
/// probe stays.
#[test]
fn arm_body_edit_keeps_the_changed_return_value() {
    let probes = shapes_probes(
        "\"warn\" => Ok(Level::Error),",
        "\"warn\" => Ok(Level::Warn),",
        &[
            (ProbeShapeKind::MatchArm, "\"warn\" =>"),
            (ProbeShapeKind::ReturnValue, "Ok(Level::Error)"),
        ],
        "",
    );

    assert!(
        probes
            .iter()
            .any(|probe| probe.family == ProbeFamily::ReturnValue),
        "{probes:?}"
    );
}

/// #7074 control: when no other shape on the line holds the edit, the
/// return value is kept so the line still has a probe, even though the
/// edit (`warn()` to `log()`) lies outside it.
#[test]
fn unchanged_return_value_stays_when_no_other_shape_holds_the_edit() {
    let probes = shapes_probes(
        "log(); return Ok(Level::Warn);",
        "warn(); return Ok(Level::Warn);",
        &[(ProbeShapeKind::ReturnValue, "Ok(Level::Warn)")],
        "",
    );

    assert!(
        probes
            .iter()
            .any(|probe| probe.family == ProbeFamily::ReturnValue),
        "{probes:?}"
    );
}

/// #7074 control: a return value that contains the shape holding the
/// edit changed with it, so it stays.
#[test]
fn a_return_value_containing_the_edit_stays() {
    let probes = shapes_probes(
        "Ok(if a >= b { 1 } else { 2 })",
        "Ok(if a > b { 1 } else { 2 })",
        &[
            (ProbeShapeKind::Predicate, "a >= b"),
            (
                ProbeShapeKind::ReturnValue,
                "Ok(if a >= b { 1 } else { 2 })",
            ),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert!(families.contains(&ProbeFamily::Predicate), "{probes:?}");
    assert!(families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
}

/// A respelled integer literal in an arm's value holds the same value, so
/// the line keeps the arm probe and drops the return-value probe that
/// would ask for a discriminator of a value that never changed.
#[test]
fn a_respelled_arm_value_drops_the_return_value_probe() {
    let probes = shapes_probes(
        "\"ftp\" => Some(0x15),",
        "\"ftp\" => Some(21),",
        &[
            (ProbeShapeKind::MatchArm, "\"ftp\" =>"),
            (ProbeShapeKind::ReturnValue, "Some(0x15)"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert!(families.contains(&ProbeFamily::MatchArm), "{probes:?}");
    assert!(!families.contains(&ProbeFamily::ReturnValue), "{probes:?}");
}

/// Controls: a different value, a respelling that is not an equal integer
/// literal, and a respelled value with no other shape on the line all keep
/// the return-value probe.
#[test]
fn a_changed_or_unreadable_arm_value_keeps_the_return_value_probe() {
    for (after, before, value) in [
        (
            "\"ftp\" => Some(0x16),",
            "\"ftp\" => Some(21),",
            "Some(0x16)",
        ),
        (
            "\"ftp\" => Some(21u8),",
            "\"ftp\" => Some(21),",
            "Some(21u8)",
        ),
        (
            "\"ftp\" => Some(1.5e0),",
            "\"ftp\" => Some(1.5),",
            "Some(1.5e0)",
        ),
        ("\"ftp\" => \"0x15\",", "\"ftp\" => \"21\",", "\"0x15\""),
    ] {
        let probes = shapes_probes(
            after,
            before,
            &[
                (ProbeShapeKind::MatchArm, "\"ftp\" =>"),
                (ProbeShapeKind::ReturnValue, value),
            ],
            "",
        );
        assert!(
            probes
                .iter()
                .any(|probe| probe.family == ProbeFamily::ReturnValue),
            "{after}: {probes:?}"
        );
    }
    let alone = shapes_probes(
        "Some(0x15)",
        "Some(21)",
        &[(ProbeShapeKind::ReturnValue, "Some(0x15)")],
        "",
    );
    assert!(
        alone
            .iter()
            .any(|probe| probe.family == ProbeFamily::ReturnValue),
        "{alone:?}"
    );
}

#[test]
fn integer_respelling_compares_values_and_nothing_else() {
    assert!(is_integer_respelling("Some(0x15)", "Some(21)"));
    assert!(is_integer_respelling("n + 1_000", "n + 1000"));
    assert!(is_integer_respelling("x = 0b101u8;", "x = 5u8;"));
    assert!(is_integer_respelling("-0o17", "-15"));
    assert!(!is_integer_respelling("Some(21)", "Some(21)"));
    assert!(!is_integer_respelling("Some(0x16)", "Some(21)"));
    // A suffix, a float, a tuple index and a longer token are not integers.
    assert!(!is_integer_respelling("5u16", "5u8"));
    assert!(!is_integer_respelling("1e3", "1000"));
    assert!(!is_integer_respelling("x.0x1", "x.1"));
    assert!(!is_integer_respelling("v0x15", "v21"));
    assert!(!is_integer_respelling("na\u{ef}ve0x1", "na\u{ef}ve1"));
    // Text that can observe its spelling is never a respelling.
    assert!(!is_integer_respelling("f(\"a\", 0x15)", "f(\"a\", 21)"));
    assert!(!is_integer_respelling("stringify!(0x15)", "stringify!(21)"));
    assert!(!is_integer_respelling("'a' as u8 + 0x15", "'a' as u8 + 21"));
}

/// A guard-only edit is the guard's predicate finding: the arm head adds
/// a selection question arm selection cannot answer through a guard,
/// and the old line is not probed again as deleted behavior
/// (grid-match-guard).
#[test]
fn guard_only_edit_keeps_only_the_guard_predicate() {
    let probes = shapes_probes(
        "n if 0 > n => -1,",
        "n if n < 0 => -1,",
        &[
            (ProbeShapeKind::MatchArm, "n if 0 > n =>"),
            (ProbeShapeKind::Predicate, "0 > n"),
        ],
        "",
    );

    let families = probes
        .iter()
        .map(|probe| probe.family.clone())
        .collect::<Vec<_>>();
    assert_eq!(families, vec![ProbeFamily::Predicate], "{probes:?}");
    assert_eq!(probes[0].before.as_deref(), Some("n < 0"), "{probes:?}");
}

/// Control: an edit that also renames the arm's binding reaches past the
/// guard predicate, so the arm head keeps its probe.
#[test]
fn a_pattern_and_guard_edit_keeps_the_arm_head() {
    let probes = shapes_probes(
        "m if 0 > m => -1,",
        "n if n < 0 => -1,",
        &[
            (ProbeShapeKind::MatchArm, "m if 0 > m =>"),
            (ProbeShapeKind::Predicate, "0 > m"),
        ],
        "",
    );

    assert!(
        probes
            .iter()
            .any(|probe| probe.family == ProbeFamily::MatchArm),
        "{probes:?}"
    );
}

/// Control: a predicate edit in the arm body is not a guard edit, so the
/// arm head stays.
#[test]
fn a_body_predicate_edit_keeps_the_arm_head() {
    let probes = shapes_probes(
        "Some(v) => v >= 4,",
        "Some(v) => v > 4,",
        &[
            (ProbeShapeKind::MatchArm, "Some(v) =>"),
            (ProbeShapeKind::Predicate, "v >= 4"),
        ],
        "",
    );

    assert!(
        probes
            .iter()
            .any(|probe| probe.family == ProbeFamily::MatchArm
                && probe.after.as_deref() == Some("Some(v) =>")),
        "{probes:?}"
    );
}

#[test]
fn match_arm_head_edit_on_a_two_arrow_line_keeps_the_whole_old_line() {
    for (added, removed, shape) in [
        (
            "\"a\" => 1, \"b\" | \"d\" => 2,",
            "\"a\" => 1, \"b\" | \"c\" => 2,",
            "\"b\" | \"d\" =>",
        ),
        (
            "\"b\" | \"d\" => match n { 0 => 3, _ => 2 },",
            "\"b\" | \"c\" => match n { 0 => 3, _ => 2 },",
            "\"b\" | \"d\" =>",
        ),
    ] {
        let probes = single_shape_probes(added, removed, ProbeShapeKind::MatchArm, shape, "");
        let arm = probes
            .iter()
            .find(|probe| probe.family == ProbeFamily::MatchArm);
        assert_eq!(
            arm.and_then(|probe| probe.before.as_deref()),
            Some(removed),
            "{probes:?}"
        );
    }
}

#[test]
fn same_connectives_reads_operators_not_empty_closures() {
    // An edit inside one operand keeps the chain.
    assert!(same_connectives("a > 0 && b < 1", "a > 0 && b <= 1"));
    // A dropped or added operand changes it (#7898).
    assert!(!same_connectives("b < 1", "a > 0 && b <= 1"));
    assert!(!same_connectives("a > 0 || b < 1", "b <= 1"));
    assert!(!same_connectives("a || b && c", "a && b || c"));
    // `||` that opens an empty closure is not an operator.
    assert!(same_connectives(
        "x.unwrap_or_else(|| 0) > 1",
        "x.unwrap_or_else(|| 0) >= 1"
    ));
    assert!(!same_connectives(
        "n > 1",
        "n.map_or_else(|| 0, f) >= 1 && ok"
    ));
    assert!(same_connectives("f(|| 1) && g", "f(|| 2) && g"));
    assert!(same_connectives("move || 1", "return || 2"));
    assert!(same_connectives("x => || 1", "x => || 2"));
    assert!(same_connectives("Foo { f: || 1 }", "Foo { f: || 2 }"));
    assert!(same_connectives("remove || a", "remove || b"));
    // A name that merely ends in `move` or `return` is an operand.
    assert!(!same_connectives("100 < p", "should_remove || 100 <= p"));
    assert!(!same_connectives("100 < p", "early_return || 100 <= p"));
    assert!(!same_connectives("100 < p", "café_move || 100 <= p"));
    assert!(!same_connectives("100 < p", "r#move || 100 <= p"));
    assert!(!same_connectives("100 < p", "r#return || 100 <= p"));
    // A literal left of `||` is an operand, not a closure opener.
    assert!(!same_connectives(
        "100 < p",
        "name == \"admin\" || 100 <= p"
    ));
    assert!(!same_connectives("100 < p", "c == 'x' || 100 <= p"));
    assert!(!same_connectives("100 < p", "flag == '(' || 100 <= p"));
    assert!(same_connectives("f(\"a\", || 1)", "f(\"b\", || 2)"));
    // A comment before `||` changes neither reading.
    assert!(!same_connectives("x || y", "f(/*c*/ || 1)"));
    assert!(!same_connectives("100 < p", "a // note:\n || 100 <= p"));
    // A line comment ending in a quote is not a literal.
    assert!(same_connectives("f( // \"x\"\n || 1)", "f( // ok\n || 2)"));
    assert!(same_connectives("f( // r#\n || 1)", "f( // ok\n || 2)"));
    // A comment beside the literal does not hide it.
    assert!(!same_connectives(
        "a == \"x\" /* c */",
        "a == \"x\" /* c */ || b"
    ));
    assert!(!same_connectives(
        "a == 'x' /* c */",
        "a == 'x' /* c */ || b"
    ));
    assert!(!same_connectives(
        "a == /* c */ \"y\"",
        "a == /* c */ \"y\" || b"
    ));
    assert!(!same_connectives(
        "a == \"x\" // c\n",
        "a == \"x\" // c\n || b"
    ));
    assert!(!same_connectives("a == r#\"x\"#", "a == r#\"x\"# || b"));
    assert!(same_connectives(
        "f(\"a\" /*c*/, || 1)",
        "f(\"b\" /*c*/, || 2)"
    ));
    // Operators in strings or comments are masked.
    assert!(same_connectives("s == \"a && b\"", "s != \"a && b\""));
}

#[test]
fn removed_span_of_shape_cuts_only_when_the_edit_is_inside_the_shape() {
    assert_eq!(
        removed_span_of_shape("if a >= b {", "a >= b", "if a > b {").as_deref(),
        Some("a > b")
    );
    // The edit is the shape's whole tail, including the line's end.
    assert_eq!(
        removed_span_of_shape("x if x <= 10 =>", "x <= 10", "x if x < 10 =>").as_deref(),
        Some("x < 10")
    );
    // Multibyte text around the edit keeps byte offsets on char boundaries.
    assert_eq!(
        removed_span_of_shape("if é >= ü {", "é >= ü", "if é > ü {").as_deref(),
        Some("é > ü")
    );
    // A shape that ends its line is anchored by a common suffix inside it…
    assert_eq!(
        removed_span_of_shape("return a >= b", "a >= b", "return a > b").as_deref(),
        Some("a > b")
    );
    // …and without one the old tail cannot be told apart from the shape.
    assert_eq!(
        removed_span_of_shape("if a != b", "a != b", "if a == b {"),
        None
    );
    // An edit outside the shape has no faithful cut.
    assert_eq!(
        removed_span_of_shape("if a >= b {", "a >= b", "while a > b {"),
        None
    );
    assert_eq!(
        removed_span_of_shape("if a >= b {", "a >= b", "if a >= b { x"),
        None
    );
    // A shape that is not on the added line.
    assert_eq!(
        removed_span_of_shape("if a >= b {", "c < d", "if a > b {"),
        None
    );
    // Identical lines: nothing changed inside the shape.
    assert_eq!(
        removed_span_of_shape("if a >= b {", "a >= b", "if a >= b {"),
        None
    );
    // A repeated shape text cannot say which occurrence the parser
    // chose: an unchanged decoy before a changed predicate, and a changed
    // decoy before an unchanged predicate, both keep the whole old line.
    assert_eq!(
        removed_span_of_shape(
            "let d = \"a >= b\"; if a >= b {",
            "a >= b",
            "let d = \"a >= b\"; if a > b {"
        ),
        None
    );
    assert_eq!(
        removed_span_of_shape(
            "let d = \"a >= b\"; if a >= b {",
            "a >= b",
            "let d = \"a > b\"; if a >= b {"
        ),
        None
    );
}

fn require_find(source: &str, needle: &str, label: &str) -> Result<usize, String> {
    source
        .find(needle)
        .ok_or_else(|| format!("{label} {needle:?} missing from {source:?}"))
}

fn require_second(source: &str, needle: &str) -> Result<(usize, usize), String> {
    let first = require_find(source, needle, "first")?;
    let rest = source
        .get(first.saturating_add(1)..)
        .ok_or_else(|| format!("slice after first {needle:?} is not a scalar boundary"))?;
    let second = rest
        .find(needle)
        .map(|offset| first.saturating_add(1).saturating_add(offset))
        .ok_or_else(|| format!("second {needle:?} missing from {source:?}"))?;
    Ok((first, second))
}

fn predicate_shape(start_byte: usize, text: &str) -> super::super::classify::ParserProbeShape<'_> {
    super::super::classify::ParserProbeShape {
        family: ProbeFamily::Predicate,
        start_line: 2,
        start_byte,
        text,
        standalone_call: false,
        unsafe_boundary: None,
        unsafe_interior: false,
        removed_arm: None,
    }
}

#[test]
fn canonical_parser_span_skips_string_decoy_on_the_same_line() -> Result<(), String> {
    const PREDICATE: &str = "montant_é > discount_threshold";
    let path = PathBuf::from("src/lib.rs");
    let source = concat!(
        "pub fn price(montant_é: i32, discount_threshold: i32) -> bool {\n",
        "    let decoy = \"montant_é > discount_threshold\"; if montant_é > discount_threshold { false } else { true }\n",
        "}\n",
    );
    let (decoy, producer) = require_second(source, PREDICATE)?;
    if decoy >= producer {
        return Err(format!("decoy {decoy} is not before producer {producer}"));
    }
    let line = source
        .lines()
        .nth(1)
        .ok_or_else(|| "missing predicate line".to_string())?
        .to_string();
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: line,
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    let decoy = \"montant_é > discount_threshold\"; if montant_é > discount_threshold { true } else { false }".to_string(),
        }],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                functions: vec![FunctionFact {
                    id: SymbolId("price".to_string()),
                    name: "price".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 3,
                    body: source.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_context: Default::default(),
                    item: Default::default(),
                }],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 2,
                    end_line: 2,
                    start_byte: crate::analysis::facts::probe_shape_position(producer),
                    end_byte: crate::analysis::facts::probe_shape_position(
                        producer + PREDICATE.len(),
                    ),
                    kind: ProbeShapeKind::Predicate,
                    text: PREDICATE.into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });
    let seeded = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);
    let predicate = seeded
        .iter()
        .find(|item| item.probe.family == ProbeFamily::Predicate)
        .ok_or_else(|| "predicate probe missing".to_string())?;
    assert_eq!(
        predicate.parser_span,
        Some(crate::analysis::diagnostic_origin::ParserByteSpan {
            start_byte: producer,
        })
    );
    assert_ne!(
        predicate.parser_span.map(|span| span.start_byte),
        Some(decoy)
    );
    assert_eq!(predicate.probe.expression, PREDICATE);
    Ok(())
}

#[test]
fn parser_span_is_dropped_when_canonical_text_differs_from_shape() {
    let shape = predicate_shape(12, "montant_é > discount_threshold");
    assert_eq!(
        parser_span_for_canonical_shape("let _ = montant_é > discount_threshold;", &shape),
        None
    );
    assert_eq!(
        parser_span_for_canonical_shape(shape.text, &shape),
        Some(ParserByteSpan { start_byte: 12 })
    );
}

#[test]
fn parser_span_is_dropped_for_multiline_shape_text() {
    let shape = predicate_shape(0, "montant_é >\ndiscount_threshold");
    assert_eq!(parser_span_for_canonical_shape(shape.text, &shape), None);
}

#[test]
fn probes_for_file_emits_multiline_parser_shape_once() -> Result<(), String> {
    let path = PathBuf::from("src/gate_watchdog.rs");
    let expression = "watchdog_reason(\n    \"run-missing\",\n    receipt,\n)";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            ChangedLine {
                line: 10,
                new_side_line: 10,
                text: "watchdog_reason(".to_string(),
            },
            ChangedLine {
                line: 11,
                new_side_line: 11,
                text: "\"run-missing\",".to_string(),
            },
            ChangedLine {
                line: 12,
                new_side_line: 12,
                text: "receipt,".to_string(),
            },
            ChangedLine {
                line: 13,
                new_side_line: 13,
                text: ")".to_string(),
            },
        ],
        removed_lines: vec![],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: format!("{expression};").into(),
                functions: vec![FunctionFact {
                    id: SymbolId("gate_watchdog::classify".to_string()),
                    name: "classify".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 20,
                    body: expression.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 10,
                    end_line: 13,
                    start_byte: 0,
                    end_byte: crate::analysis::facts::probe_shape_position(expression.len()),
                    kind: ProbeShapeKind::CallDeletion,
                    text: expression.into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    if probes.len() != 1 {
        return Err(format!(
            "expected one semantic probe for multiline call, got {probes:?}"
        ));
    }
    let Some(probe) = probes.first() else {
        return Err("missing semantic probe".to_string());
    };
    if probe.expression != expression || probe.location.line != 10 {
        return Err(format!("unexpected semantic probe: {probe:?}"));
    }
    Ok(())
}

#[test]
fn probes_for_file_does_not_borrow_unchanged_outer_shape() -> Result<(), String> {
    let path = PathBuf::from("src/hir.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 12,
            new_side_line: 12,
            text: "storage,".to_string(),
        }],
        removed_lines: vec![],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                probe_shapes: vec![ProbeShapeFact {
                    start_line: 10,
                    end_line: 13,
                    start_byte: 100,
                    end_byte: 133,
                    kind: ProbeShapeKind::ReturnValue,
                    text: "HirLet {\n    name,\n    storage,\n}".into(),
                    value_consumed: false,
                    source_lines: None,
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let Some(probe) = probes.first() else {
        return Err("expected physical-line fallback probe".to_string());
    };
    if probe.expression != "storage," || probe.family != ProbeFamily::ReturnValue {
        return Err(format!(
            "isolated field edit borrowed unchanged outer shape: {probe:?}"
        ));
    }
    Ok(())
}

/// R3 (OSS replay, tokio-rs/bytes 7930d93): the emitted probes, not only
/// the lexical classifier, keep a macro-argument arrow out of
/// `match_arm` on both diff sides, while real arms and `macro_rules!`
/// rule arms keep it.
#[test]
fn probes_for_file_keeps_macro_argument_arrows_out_of_match_arm() -> Result<(), String> {
    let path = PathBuf::from("src/buf_impl.rs");
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            line(20, "Some(v) => v + 1,"),
            line(30, "buf_try_get_impl!(le => self, i64, 8);"),
        ],
        removed_lines: vec![
            line(40, "buf_try_get_impl!(be => self, i64, 8);"),
            line(50, "macro_rules! choose { ($v:expr) => { $v } }"),
        ],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let families_at = |number: usize| -> Vec<ProbeFamily> {
        probes
            .iter()
            .filter(|probe| probe.location.line == number)
            .map(|probe| probe.family.clone())
            .collect()
    };
    for number in [30, 40] {
        let families = families_at(number);
        if families.is_empty() || families.contains(&ProbeFamily::MatchArm) {
            return Err(format!(
                "macro call on line {number} must probe without match_arm: {families:?}"
            ));
        }
    }
    for number in [20, 50] {
        let families = families_at(number);
        if !families.contains(&ProbeFamily::MatchArm) {
            return Err(format!(
                "arm on line {number} must keep match_arm: {families:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn probes_for_file_preserves_wildcard_discard_head() -> Result<(), String> {
    for changed_text in [
        "let _ = compute_fee(amount * 9);",
        "let _ : u32 = compute_fee(amount * 9);",
        "let _= compute_fee(amount * 9);",
    ] {
        let path = PathBuf::from("src/lib.rs");
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: vec![ChangedLine {
                line: 4,
                new_side_line: 4,
                text: changed_text.to_string(),
            }],
            removed_lines: vec![],
        };
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path,
                    probe_shapes: vec![ProbeShapeFact {
                        start_line: 4,
                        end_line: 4,
                        start_byte: 40,
                        end_byte: 63,
                        kind: ProbeShapeKind::CallDeletion,
                        text: "compute_fee(amount * 9)".into(),
                        value_consumed: false,
                        source_lines: None,
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        });

        let probes = probes_for_file(Path::new("workspace"), &changed, &index);
        let Some(probe) = probes.first() else {
            return Err("expected wildcard-discard call probe".to_string());
        };
        if probe.expression != changed_text {
            return Err(format!("wildcard discard context was erased: {probe:?}"));
        }
        let sinks = crate::analysis::classify::local_flow_sinks(probe, None);
        if !sinks
            .first()
            .is_some_and(|sink| sink.kind == crate::domain::FlowSinkKind::Unknown)
        {
            return Err(format!(
                "wildcard discard did not produce an unknown sink: {probe:?}"
            ));
        }
        if probe.family != ProbeFamily::CallDeletion {
            return Err(format!(
                "wildcard-discard call must reach infection stage via call_deletion, got {probe:?}"
            ));
        }
    }
    Ok(())
}

#[test]
fn probes_for_file_skips_lines_owned_by_test_functions() {
    let path = PathBuf::from("src/config.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "let config = toml::from_str(text)?;".to_string(),
        }],
        removed_lines: vec![],
    };
    let index_with = |source_role: FunctionSourceRole| {
        RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files: BTreeMap::from([(
                path.clone(),
                FileFacts {
                    path: path.clone(),
                    functions: vec![FunctionFact {
                        id: SymbolId("config::tests::parses".to_string()),
                        name: "parses".to_string(),
                        file: path.clone(),
                        start_line: 1,
                        end_line: 5,
                        body: "fn parses() { let config = toml::from_str(text)?; }".into(),
                        calls: crate::analysis::facts::SharedFactSlice::empty(),
                        returns: vec![],
                        literals: crate::analysis::facts::SharedFactSlice::empty(),
                        source_role,
                        attrs: crate::analysis::facts::SharedFactSlice::empty(),
                        impl_attrs: Vec::new(),
                        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                        item: Default::default(),
                        impl_context: Default::default(),
                    }],
                    ..FileFacts::default()
                },
            )]),
            ..Default::default()
        })
    };

    // Control: a production owner still probes the error path.
    let production = probes_for_file(
        Path::new("workspace"),
        &changed,
        &index_with(FunctionSourceRole::Production),
    );
    assert!(
        !production.is_empty(),
        "a non-test error path should still generate a probe"
    );

    // #1055: the same line owned by a `#[test]` function generates nothing —
    // the test is the instrument, not the surface under test.
    let in_test = probes_for_file(
        Path::new("workspace"),
        &changed,
        &index_with(FunctionSourceRole::TestAttribute),
    );
    assert!(
        in_test.is_empty(),
        "a line owned by a test function must not generate probes, got {in_test:?}"
    );
}

#[test]
fn ownerless_fields_consume_only_resolved_test_context() -> Result<(), String> {
    let test_path = PathBuf::from("src/support.rs");
    let production_path = PathBuf::from("src/model.rs");
    let changed = |path: PathBuf| ChangedFile {
        path,
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "    allowed: usize,".to_string(),
        }],
        removed_lines: vec![],
    };
    let test_provenance = SourceRoleProvenance {
        edges: vec![SourceRoleProvenanceEdge {
            kind: SourceRoleProvenanceEdgeKind::Module,
            parent: PathBuf::from("src/lib.rs"),
            child: test_path.clone(),
            declaration: "mod support;".to_string(),
            line: 2,
            requires_test: true,
            block_level: false,
        }],
        earliest_unresolved_reason: None,
        ..Default::default()
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([
            (
                test_path.clone(),
                FileFacts {
                    path: test_path.clone(),
                    role_provenance: test_provenance,
                    ..FileFacts::default()
                },
            ),
            (production_path.clone(), FileFacts::default()),
        ]),
        ..Default::default()
    });

    let test_probes = probes_for_file(Path::new("workspace"), &changed(test_path), &index);
    if !test_probes.is_empty() {
        return Err(format!("resolved test field emitted {test_probes:?}"));
    }
    let production_probes =
        probes_for_file(Path::new("workspace"), &changed(production_path), &index);
    if production_probes.len() != 1
        || production_probes.first().map(|probe| &probe.family)
            != Some(&ProbeFamily::FieldConstruction)
    {
        return Err(format!(
            "production field was hidden: {production_probes:?}"
        ));
    }

    for provenance in [
        SourceRoleProvenance::default(),
        SourceRoleProvenance {
            edges: vec![SourceRoleProvenanceEdge {
                kind: SourceRoleProvenanceEdgeKind::Module,
                parent: PathBuf::from("src/lib.rs"),
                child: PathBuf::from("src/support.rs"),
                declaration: "mod support;".to_string(),
                line: 2,
                requires_test: true,
                block_level: false,
            }],
            earliest_unresolved_reason: Some("rust_module_context_conflict".to_string()),
            ..Default::default()
        },
        SourceRoleProvenance {
            edges: vec![SourceRoleProvenanceEdge {
                kind: SourceRoleProvenanceEdgeKind::Module,
                parent: PathBuf::from("src/lib.rs"),
                child: PathBuf::from("src/support.rs"),
                declaration: "mod support;".to_string(),
                line: 2,
                requires_test: false,
                block_level: false,
            }],
            earliest_unresolved_reason: None,
            ..Default::default()
        },
    ] {
        let mut conservative_index = index.clone();
        let facts = conservative_index
            .file_data_mut(Path::new("src/support.rs"))
            .ok_or("fixture support file is missing")?;
        facts.role_provenance = provenance;
        let probes = probes_for_file(
            Path::new("workspace"),
            &changed(PathBuf::from("src/support.rs")),
            &conservative_index,
        );
        if probes.len() != 1 {
            return Err(format!(
                "conservative context was incorrectly hidden: {probes:?}"
            ));
        }
    }
    Ok(())
}

/// #4216 row 5: a newly added function seeds probes only on lines that
/// carry an expression. Brace-only and else-only lines emitted
/// `static_unknown` probes that inflated the summary; the tail value
/// `amount` is the else-branch return value and keeps its probe.
#[test]
fn probes_for_file_skips_brace_and_else_lines_of_new_function() {
    let lines = [
        (
            28,
            "pub fn loyalty_price(amount: u64, member_years: u32) -> u64 {",
        ),
        (29, "    if member_years >= 5 {"),
        (30, "        amount - amount * 5 / 100"),
        (31, "    } else {"),
        (32, "        amount"),
        (33, "    }"),
        (34, "}"),
    ];
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: lines
            .iter()
            .map(|(line, text)| ChangedLine {
                line: *line,
                new_side_line: *line,
                text: (*text).to_string(),
            })
            .collect(),
        removed_lines: vec![],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
    let mut probe_lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    probe_lines.dedup();

    assert_eq!(probe_lines, vec![28, 29, 30, 32], "probes: {probes:?}");
}

fn loyalty_index_and_change(removed_signature: bool) -> (RustIndex, ChangedFile) {
    let source = "pub fn loyalty_price(amount: u64, member_years: u32) -> u64 {\n    if member_years >= 5 {\n        amount - amount * 5 / 100\n    } else {\n        amount\n    }\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let added_lines = source
        .lines()
        .enumerate()
        .filter(|(offset, _)| !removed_signature || *offset == 0)
        .map(|(offset, text)| ChangedLine {
            line: offset + 1,
            new_side_line: offset + 1,
            text: text.to_string(),
        })
        .collect();
    let removed_lines = if removed_signature {
        vec![ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "pub fn loyalty_price(amount: u64, member_years: u8) -> u64 {".to_string(),
        }]
    } else {
        Vec::new()
    };
    (
        index,
        ChangedFile {
            path,
            added_lines,
            removed_lines,
        },
    )
}

/// RC walk: the signature of a new function repeated its body findings as
/// a `static_unknown` (later `no_static_path`) probe of its own; TS and
/// Python skip the same line.
#[test]
fn probes_for_file_skips_signature_line_of_new_function_with_added_body() {
    let (index, changed) = loyalty_index_and_change(false);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert!(
        probes.iter().any(|probe| probe.location.line == 2),
        "premise: the body predicate is probed: {probes:?}"
    );
    assert!(
        probes.iter().all(|probe| probe.location.line != 1),
        "{probes:?}"
    );
}

#[test]
fn probes_for_file_keeps_changed_signature_line() {
    let (index, changed) = loyalty_index_and_change(true);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert!(
        probes.iter().any(|probe| probe.location.line == 1),
        "{probes:?}"
    );
}

/// Review of #4428: git can pair the old signature with an unrelated
/// inserted line, so a changed signature whose body also changed would
/// read as a new function. A removed `fn` of the same name keeps it.
#[test]
fn probes_for_file_keeps_changed_signature_when_git_pairs_it_elsewhere() {
    let (index, mut changed) = loyalty_index_and_change(false);
    changed.removed_lines.push(ChangedLine {
        line: 1,
        new_side_line: 40,
        text: "pub fn loyalty_price(amount: u64) -> u64 {".to_string(),
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert!(
        probes.iter().any(|probe| probe.location.line == 1),
        "{probes:?}"
    );
}

const WRAPPED_SIGNATURE: &str = "pub fn price(\n    amount: u64,\n    years: u32,\n) -> u64\nwhere\n    u64: Copy,\n{\n    if years >= 5 {\n        amount - 1\n    } else {\n        amount\n    }\n}\n";

fn wrapped_signature_change(
    added: &[usize],
    removed: &[(usize, &str)],
) -> (RustIndex, ChangedFile) {
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), WRAPPED_SIGNATURE.to_string()),
    );
    let lines = WRAPPED_SIGNATURE.lines().collect::<Vec<_>>();
    let added_lines = added
        .iter()
        .map(|&line| ChangedLine {
            line,
            new_side_line: line,
            text: lines[line - 1].to_string(),
        })
        .collect();
    let removed_lines = removed
        .iter()
        .map(|&(line, text)| ChangedLine {
            line,
            new_side_line: line,
            text: text.to_string(),
        })
        .collect();
    (
        index,
        ChangedFile {
            path,
            added_lines,
            removed_lines,
        },
    )
}

/// #8999: a new function whose signature wraps over several physical
/// lines (params, return type, body-opening brace) seeds no probe on those
/// lines, exactly like the one-line form. #17431: base source holds no
/// function of that name, so its `where` clause and bound are not a changed
/// bound either; the body keeps its own probe.
#[test]
fn probes_for_file_skips_wrapped_signature_and_bound_lines_of_new_function() {
    let (index, changed) = wrapped_signature_change(&(1..=13).collect::<Vec<_>>(), &[]);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert!(
        probes.iter().any(|probe| probe.location.line == 8),
        "premise: the body predicate is probed: {probes:?}"
    );
    let signature = probes
        .iter()
        .filter(|probe| probe.location.line <= 7)
        .map(|probe| (probe.location.line, probe.expression.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(signature, Vec::new(), "{probes:?}");
}

/// #17431 control: the same bound lines added to a function that exists at
/// base keep their declaration probes (bound contract, #8999).
#[test]
fn probes_for_file_keeps_bound_added_to_existing_wrapped_function() {
    let (index, changed) = wrapped_signature_change(&[5, 6], &[]);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    let signature = probes
        .iter()
        .filter(|probe| probe.location.line <= 7)
        .map(|probe| (probe.location.line, probe.expression.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        signature,
        vec![(5, "where"), (6, "u64: Copy,")],
        "{probes:?}"
    );
}

/// #8999: two physical lines of one existing signature changing is one
/// declaration change: one probe, kept on the first changed line.
#[test]
fn probes_for_file_groups_changed_wrapped_signature_lines_into_one_probe() -> Result<(), String> {
    // A parsed diff, so the removed lines carry the parser's real
    // coordinates and the positional old counterparts pair as in production.
    let diff = "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n pub fn price(\n-    amount: u32,\n-    years: u8,\n+    amount: u64,\n+    years: u32,\n ) -> u64\n where\n";
    let (index, _) = wrapped_signature_change(&[], &[]);
    let changed = crate::analysis::diff::parse_unified_diff(diff)
        .into_iter()
        .next()
        .ok_or_else(|| "diff fixture yields no changed file".to_string())?;
    assert_eq!(changed.added_lines.len(), 2);
    assert_eq!(changed.removed_lines.len(), 2);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    let lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    assert_eq!(lines, vec![2], "{probes:?}");
    // The retained probe carries every grouped line's new text and old
    // counterpart, so the second edited parameter keeps its evidence.
    let after = probes[0].after.as_deref().unwrap_or_default();
    let before = probes[0].before.as_deref().unwrap_or_default();
    assert!(
        after.contains("amount: u64,") && after.contains("years: u32,"),
        "{probes:?}"
    );
    assert!(
        before.contains("amount: u32,") && before.contains("years: u8,"),
        "{probes:?}"
    );
    Ok(())
}

fn all_added_probes(source: &str) -> Vec<Probe> {
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let added_lines = source
        .lines()
        .enumerate()
        .map(|(offset, text)| ChangedLine {
            line: offset + 1,
            new_side_line: offset + 1,
            text: text.to_string(),
        })
        .collect();
    let changed = ChangedFile {
        path,
        added_lines,
        removed_lines: Vec::new(),
    };
    probes_for_file(Path::new("workspace"), &changed, &index)
}

/// #8999 review: a bound that shares a line with parameters or the body
/// opener is not grouped away from a wrapped function that exists at base.
/// #17431: in a function base source does not hold, the same lines seed no
/// probe, since nothing in its header changed from an earlier version.
#[test]
fn probes_for_file_keeps_bound_sharing_a_header_line_only_in_existing_function() {
    let generic = all_added_probes("fn f<T: Clone>(\n    a: T,\n) -> T {\n    a.clone()\n}\n");
    assert!(
        generic.iter().all(|probe| probe.location.line > 3),
        "new function header probed: {generic:?}"
    );
    let opener =
        all_added_probes("fn f<T>(\n    a: T,\n) -> T\nwhere T: Clone {\n    a.clone()\n}\n");
    assert!(
        opener.iter().all(|probe| probe.location.line > 4),
        "new function header probed: {opener:?}"
    );
    // Control: the same bound lines changed in a function that exists at
    // base keep their probes.
    let existing = added_lines_probes(
        "fn f<T: Clone>(\n    a: T,\n) -> T {\n    a.clone()\n}\n",
        &[1],
        &[(1, "fn f<T>(")],
    );
    assert!(
        existing.iter().any(|probe| probe.location.line == 1),
        "inline generic bound lost: {existing:?}"
    );
    let existing = added_lines_probes(
        "fn f<T>(\n    a: T,\n) -> T\nwhere T: Clone {\n    a.clone()\n}\n",
        &[4],
        &[(4, "where T: Copy {")],
    );
    assert!(
        existing.iter().any(|probe| probe.location.line == 4),
        "where bound sharing the body opener lost: {existing:?}"
    );
}

fn added_lines_probes(source: &str, lines: &[usize], removed: &[(usize, &str)]) -> Vec<Probe> {
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let text = source.lines().collect::<Vec<_>>();
    let added_lines = lines
        .iter()
        .filter_map(|&line| {
            Some(ChangedLine {
                line,
                new_side_line: line,
                text: (*text.get(line - 1)?).to_string(),
            })
        })
        .collect();
    let removed_lines = removed
        .iter()
        .map(|&(line, text)| ChangedLine {
            line,
            new_side_line: line,
            text: text.to_string(),
        })
        .collect();
    let changed = ChangedFile {
        path,
        added_lines,
        removed_lines,
    };
    probes_for_file(Path::new("workspace"), &changed, &index)
}

/// #8999 negative: grouping stops at the signature. A changed body line
/// of the same function keeps its own probe beside the changed signature
/// line's probe.
#[test]
fn probes_for_file_keeps_body_probe_beside_changed_wrapped_signature() {
    let (index, changed) =
        wrapped_signature_change(&[3, 8], &[(3, "    years: u8,"), (8, "    if years > 5 {")]);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    let mut lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    lines.sort_unstable();
    lines.dedup();
    assert_eq!(lines, vec![3, 8], "{probes:?}");
}

/// #8999 review: the grouping skip needs the `fn` line itself to be an
/// added line. A parameter inserted into an existing wrapped signature
/// is a changed signature, not part of a new function, and keeps its probe.
#[test]
fn probes_for_file_keeps_parameter_inserted_into_existing_wrapped_signature() {
    let (index, changed) = wrapped_signature_change(&[3], &[]);

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    let lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    assert_eq!(lines, vec![3], "{probes:?}");
}

/// #8999 review: grouping reads an emitted probe, never assumes one. A
/// carrier line that was dropped (a block-comment line inside the header)
/// leaves the next changed line to keep its own probe.
#[test]
fn probes_for_file_keeps_probe_when_earlier_signature_line_emitted_none() {
    let source = "pub fn price(\n    /* a */\n    amount: u32,\n) -> u64 {\n    amount\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let changed = ChangedFile {
        path,
        added_lines: vec![
            ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "    /* a */".to_string(),
            },
            ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "    amount: u32,".to_string(),
            },
        ],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "    amount: u64,".to_string(),
        }],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert!(
        probes.iter().any(|probe| probe.location.line == 3),
        "{probes:?}"
    );
}

fn signature_open_line_of(source: &str, line: usize) -> Option<usize> {
    let path = PathBuf::from("src/lib.rs");
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let function = find_owner_function(&index, &path, line)?;
    signature_open_line(&index, &path, function, line, &SignatureContext::default())
}

/// #8999 review: the signature extent is claimed only when unambiguous.
#[test]
fn signature_open_line_fails_closed_on_ambiguous_headers() {
    // Positive control: plain wrapped header.
    assert_eq!(
        signature_open_line_of(
            "fn f<const N: usize>(\n    a: [u8; N],\n) -> u8 {\n    a[0]\n}\n",
            1
        ),
        Some(3)
    );
    // One-line body.
    assert_eq!(
        signature_open_line_of("pub fn f(a: u8) -> u8 { a + 1 }\n", 1),
        None
    );
    // Body-less trait declaration.
    assert_eq!(
        signature_open_line_of("trait T {\n    fn f(\n        a: u8,\n    ) -> u8;\n}\n", 2),
        None
    );
    // Braces inside the header (array length expression).
    assert_eq!(
        signature_open_line_of("fn f(\n    a: [u8; { 3 }],\n) -> u8 {\n    a[0]\n}\n", 1),
        None
    );
    // Comments are masked: a trailing comment, with or without a brace,
    // neither hides nor fakes the body-opening brace.
    assert_eq!(
        signature_open_line_of("fn f(\n    a: u8,\n) -> u8 { // {\n    a\n}\n", 1),
        Some(3)
    );
    assert_eq!(
        signature_open_line_of(
            "fn f(\n    a: u8, // note\n) -> u8 { // note\n    a\n}\n",
            1
        ),
        Some(3)
    );
}

#[test]
fn declares_fn_named_matches_only_the_declared_name() {
    assert!(declares_fn_named("pub async fn price(a: u8) {", "price"));
    assert!(declares_fn_named("fn r#price() {", "price"));
    assert!(!declares_fn_named("pub fn prices(a: u8) {", "price"));
    assert!(!declares_fn_named("let fnprice = price(1);", "price"));
    assert!(!declares_fn_named("price(1)", "price"));
}

/// F1 (#4216 row 5 review): a lone `} else {` on either side is the
/// whole change, so it keeps its probe; a structural line is skipped
/// only when its contiguous run holds a behavioral line.
#[test]
fn probes_for_file_keeps_lone_structural_line_hunks() {
    let lone = |line: usize| ChangedLine {
        line,
        new_side_line: 4,
        text: "    } else {".to_string(),
    };
    for (side, changed) in [
        (
            "added",
            ChangedFile {
                path: PathBuf::from("src/lib.rs"),
                added_lines: vec![lone(4)],
                removed_lines: vec![],
            },
        ),
        (
            "removed",
            ChangedFile {
                path: PathBuf::from("src/lib.rs"),
                added_lines: vec![],
                removed_lines: vec![lone(4)],
            },
        ),
    ] {
        let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
        assert!(
            !probes.is_empty(),
            "{side}: lone `}} else {{` lost its probe"
        );
    }

    // A separate run of only braces keeps its probe even when another
    // run in the same file carries behavior.
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let total = discounted;".to_string(),
            },
            ChangedLine {
                line: 9,
                new_side_line: 9,
                text: "} else {".to_string(),
            },
        ],
        removed_lines: vec![],
    };
    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
    assert!(
        probes.iter().any(|probe| probe.location.line == 9),
        "{probes:?}"
    );
}

/// #4216 row 5 review: `} else {` inserted together with `audit();`
/// between existing `a();` and `b();` closes a block opened outside the
/// run, so it moves existing `b()` into the else branch. The run holds a
/// behavioral line, yet the structural line keeps its probe.
#[test]
fn probes_for_file_keeps_structural_line_closing_outside_block_in_mixed_run() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            ChangedLine {
                line: 4,
                new_side_line: 4,
                text: "    } else {".to_string(),
            },
            ChangedLine {
                line: 5,
                new_side_line: 5,
                text: "        audit();".to_string(),
            },
        ],
        removed_lines: vec![],
    };
    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
    assert!(
        probes.iter().any(|probe| probe.location.line == 4),
        "{probes:?}"
    );
    assert!(
        probes.iter().any(|probe| probe.location.line == 5),
        "{probes:?}"
    );
}

/// #9080: an atomic `Ordering` swap is not a value or effect change a
/// test can observe, but a changed value argument on the same call is.
#[test]
fn atomic_ordering_swap_is_static_unknown_and_value_argument_change_is_not() {
    let call_family = |old: &str, new: &str| {
        let changed = ChangedFile {
            path: PathBuf::from("src/lib.rs"),
            added_lines: vec![ChangedLine {
                line: 10,
                new_side_line: 10,
                text: new.to_string(),
            }],
            removed_lines: vec![ChangedLine {
                line: 10,
                new_side_line: 10,
                text: old.to_string(),
            }],
        };
        probes_for_file(Path::new("workspace"), &changed, &RustIndex::default())
            .into_iter()
            .map(|probe| probe.family)
            .collect::<Vec<_>>()
    };
    let ordering = call_family(
        "self.inner.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire);",
        "self.inner.compare_exchange(0, v, Ordering::Release, Ordering::Acquire);",
    );
    assert!(
        !ordering.is_empty() && ordering.iter().all(|f| *f == ProbeFamily::StaticUnknown),
        "{ordering:?}"
    );
    let value = call_family(
        "self.inner.compare_exchange(0, v, Ordering::AcqRel, Ordering::Acquire);",
        "self.inner.compare_exchange(1, v, Ordering::AcqRel, Ordering::Acquire);",
    );
    assert!(
        value.contains(&ProbeFamily::CallDeletion),
        "a value argument change keeps its call family: {value:?}"
    );
    let cmp = call_family(
        "self.sort(a, b, cmp::Ordering::Less);",
        "self.sort(a, b, cmp::Ordering::Greater);",
    );
    assert!(
        cmp.contains(&ProbeFamily::CallDeletion),
        "cmp::Ordering is not an atomic ordering: {cmp:?}"
    );
}

/// #9080: a returned atomic operation whose only edit is an ordering argument
/// seeds no value family, while a returned `Ordering` value keeps its value
/// family. Driven through a parsed index: without one the lexical classifier
/// reads the returned call as `call_deletion`, which the statement rule already
/// demoted, so the `return_value` path this fixes would not be reached.
#[test]
fn returned_atomic_ordering_swap_is_static_unknown_and_a_returned_ordering_value_is_not()
-> Result<(), String> {
    let families = |candidate: &str, old: &str, new: &str| -> Result<Vec<ProbeFamily>, String> {
        let path = PathBuf::from("src/lib.rs");
        let mut index = RustIndex::default();
        index.insert_file_only(
            path.clone(),
            crate::analysis::rust_index::summarize_file(path.clone(), candidate.to_string()),
        );
        let diff = format!(
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,4 +1,4 @@\n use std::sync::atomic::{{AtomicUsize, Ordering}};\n pub fn f(v: &AtomicUsize) -> R {{\n-{old}\n+{new}\n }}\n"
        );
        let changed = crate::analysis::diff::parse_unified_diff(&diff)
            .into_iter()
            .next()
            .ok_or_else(|| "diff fixture yields no changed file".to_string())?;
        Ok(probes_for_file(Path::new("workspace"), &changed, &index)
            .into_iter()
            .map(|probe| probe.family)
            .collect())
    };
    let source = |line: &str, ret: &str| {
        format!(
            "use std::sync::atomic::{{AtomicUsize, Ordering}};\npub fn f(v: &AtomicUsize) -> {ret} {{\n{line}\n}}\n"
        )
    };
    let swapped = "    v.compare_exchange(0, 1, Ordering::Release, Ordering::Acquire).is_ok()";
    let returned = families(
        &source(swapped, "R"),
        "    v.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok()",
        swapped,
    )?;
    assert!(
        !returned.is_empty() && returned.iter().all(|f| *f == ProbeFamily::StaticUnknown),
        "a returned ordering-only swap seeds no value family: {returned:?}"
    );
    let changed_value = "    v.compare_exchange(1, 1, Ordering::AcqRel, Ordering::Acquire).is_ok()";
    let value = families(
        &source(changed_value, "R"),
        "    v.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).is_ok()",
        changed_value,
    )?;
    assert!(
        value.contains(&ProbeFamily::ReturnValue),
        "premise: the same returned call with a value edit is a return_value probe: {value:?}"
    );
    let ordering_value = families(
        &source("    Ordering::Acquire", "R"),
        "    Ordering::Release",
        "    Ordering::Acquire",
    )?;
    assert!(
        ordering_value.contains(&ProbeFamily::ReturnValue),
        "a returned Ordering is a value an exact assertion sees: {ordering_value:?}"
    );
    Ok(())
}

#[test]
fn probes_for_file_falls_back_to_static_unknown_without_syntax_shape() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 10,
            new_side_line: 10,
            text: "let total = discounted;".to_string(),
        }],
        removed_lines: vec![],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

    assert_eq!(probes.len(), 1);
    assert_eq!(probes[0].id.0, "probe:src_lib.rs:static_unknown:1e078e9a");
    assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
    assert_eq!(probes[0].before, None);
}

#[test]
fn probes_for_file_keeps_removed_only_behavior_changes() {
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![],
        removed_lines: vec![ChangedLine {
            line: 4,
            new_side_line: 4,
            text: "events.publish(invoice);".to_string(),
        }],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("billing::record_invoice".to_string()),
                    name: "record_invoice".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 6,
                    body: "fn record_invoice() { }".into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file(Path::new("workspace"), &changed, &index);

    assert_eq!(probes.len(), 2);
    let side_effect_position = probes
        .iter()
        .position(|probe| probe.family == ProbeFamily::SideEffect);
    assert_ne!(
        side_effect_position, None,
        "removed side effect should stay visible as a probe"
    );
    let Some(side_effect_position) = side_effect_position else {
        return;
    };
    let side_effect = &probes[side_effect_position];
    assert_eq!(side_effect.id.0, "probe:src_lib.rs:side_effect:682b613e");
    assert_eq!(
        side_effect.before,
        Some("events.publish(invoice);".to_string())
    );
    assert_eq!(side_effect.after, None);
    assert_eq!(side_effect.expression, "events.publish(invoice);");
    assert_eq!(
        side_effect.owner,
        Some(SymbolId("billing::record_invoice".to_string()))
    );
}

#[test]
fn probes_for_file_does_not_duplicate_replacements_as_removed_only_changes() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if amount >= threshold {".to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if amount > threshold {".to_string(),
        }],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

    assert_eq!(probes.len(), 1);
    assert_eq!(
        probes[0].before,
        Some("if amount > threshold {".to_string())
    );
    assert_eq!(
        probes[0].after,
        Some("if amount >= threshold {".to_string())
    );
}

// Regression: an added line adjacent to a removed line that shares no
// identifier token must still fall back to that *nearby* removed line
// (not `None`, and not an unrelated line from elsewhere in the file).
#[test]
fn match_arm_body_change_pairs_with_its_own_removed_arm() {
    let line = |line: usize, text: &str| ChangedLine {
        line,
        new_side_line: line,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            line(3, "        Kind::Alpha => 4,"),
            line(4, "        Kind::Beta => 5,"),
            line(5, "        Kind::Gamma => 6,"),
        ],
        removed_lines: vec![
            line(3, "        Kind::Alpha => 1,"),
            line(3, "        Kind::Beta  =>  2,"),
            line(3, "        Kind::Gamma => 3,"),
        ],
    };
    // Every removed arm shares `Kind`; the arm with the same pattern is
    // the original, whatever its position or spacing.
    let starts = changed.added_run_starts();
    assert_eq!(
        nearby_removed_line(4, "        Kind::Beta => 5,", &changed, &starts),
        Some("Kind::Beta  =>  2,".to_string())
    );
    // A changed pattern keeps the token rule.
    assert_eq!(
        nearby_removed_line(4, "        Kind::Delta => 5,", &changed, &starts),
        Some("Kind::Alpha => 1,".to_string())
    );
}

#[test]
fn probes_for_file_falls_back_to_nearby_removed_line_without_token_match() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if enabled {".to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if legacy_flag {".to_string(),
        }],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

    // No shared token means the removed line isn't deduped as this added
    // line's replacement (see `has_matching_added_line`), so it also
    // surfaces as its own probe; both are expected here.
    assert_eq!(probes.len(), 2);
    let inserted = probes
        .iter()
        .find(|probe| probe.expression == "if enabled {");
    assert!(
        inserted.is_some(),
        "expected a probe for the added line, got {probes:?}"
    );
    if let Some(inserted) = inserted {
        assert_eq!(inserted.before, Some("if legacy_flag {".to_string()));
    }
}

/// #14325: a changed tail literal (`1200` -> `1500`) is judged by the
/// added return-value probe, which pairs the removed text as `before`;
/// the removed literal adds no base-side static-unknown twin. A removed
/// literal with no positional replacement keeps its removed-side probe,
/// even when an equal literal is replaced elsewhere in the file.
#[test]
fn a_replaced_bare_literal_adds_no_base_side_static_unknown_twin() {
    let head = "pub fn default_timeout_ms() -> u64 {\n    1500\n}\n";
    // The parser reports the added tail literal as a return shape, as it
    // does for `fn f() -> u64 { 1500 }` in a real index.
    let probes = single_shape_probes(
        "    1500",
        "    1200",
        ProbeShapeKind::ReturnValue,
        "1500",
        head,
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.family != ProbeFamily::StaticUnknown
                && probe.before.as_deref() == Some("1200")),
        "fixture: the added probe must pair the removed literal: {probes:?}"
    );
    assert!(
        probes.iter().all(|probe| probe.expression != "1200"),
        "a replaced bare literal must not get its own removed-side probe: {probes:?}"
    );
    // A trailing `,` on the removed line still pairs with the
    // span-cut `before` of the added literal's probe.
    let comma = single_shape_probes(
        "    1500,",
        "    1200,",
        ProbeShapeKind::ReturnValue,
        "1500",
        "fn limits() -> [u64; 1] {\n    [\n    1500,\n    ]\n}\n",
    );
    assert!(
        comma
            .iter()
            .any(|probe| probe.family != ProbeFamily::StaticUnknown),
        "fixture: the added literal must get a modeled probe: {comma:?}"
    );
    assert!(
        comma
            .iter()
            .all(|probe| probe.family != ProbeFamily::StaticUnknown || probe.after.is_some()),
        "a replaced literal with a trailing comma must not get a removed-side twin: {comma:?}"
    );

    // Control: the same literal also deleted outright in a later hunk
    // has no replacement, so it keeps its removed-side probe even though
    // the first hunk's probe carries the equal text as `before`.
    let mixed = shapes_probes_with_deletions(
        "    1500",
        "    1200",
        &[(9, "    1200")],
        &[(ProbeShapeKind::ReturnValue, "1500")],
        head,
    );
    let base_side: Vec<&Probe> = mixed
        .iter()
        .filter(|probe| probe.expression == "1200")
        .collect();
    assert_eq!(
        base_side.len(),
        1,
        "only the unpaired deletion keeps a removed-side probe: {mixed:?}"
    );
    assert!(
        base_side.iter().all(|probe| probe.location.line == 9),
        "the kept probe is the deleted line's, not the replaced one's: {mixed:?}"
    );
}

/// #7807: a changed tail expression (`x * 5` -> `x * 10`) reads only the
/// catch-all on the removed side, where it is classified without its
/// context. The added return-value probe carries the whole removed text
/// as `before`, so no base-side twin is added. The same text deleted
/// outright in a later hunk keeps its removed-side probe.
#[test]
fn a_replaced_tail_expression_adds_no_base_side_static_unknown_twin() {
    let head = "pub fn scaled(x: i32) -> i32 {\n    x * 10\n}\n";
    let probes = single_shape_probes(
        "    x * 10",
        "    x * 5",
        ProbeShapeKind::ReturnValue,
        "x * 10",
        head,
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.family != ProbeFamily::StaticUnknown
                && probe.before.as_deref() == Some("x * 5")),
        "fixture: the added probe must pair the removed expression: {probes:?}"
    );
    assert!(
        probes.iter().all(|probe| probe.expression != "x * 5"),
        "a replaced tail expression must not get its own removed-side probe: {probes:?}"
    );

    let mixed = shapes_probes_with_deletions(
        "    x * 10",
        "    x * 5",
        &[(9, "    x * 5")],
        &[(ProbeShapeKind::ReturnValue, "x * 10")],
        head,
    );
    let base_side: Vec<&Probe> = mixed
        .iter()
        .filter(|probe| probe.expression == "x * 5")
        .collect();
    assert!(
        !base_side.is_empty() && base_side.iter().all(|probe| probe.location.line == 9),
        "only the unpaired deletion keeps a removed-side probe: {mixed:?}"
    );

    // Control: an old line that also held a write models more than the
    // returned value, so its removed-side probe stays.
    let write = single_shape_probes(
        "    x * 10",
        "    *state = 1; x * 5",
        ProbeShapeKind::ReturnValue,
        "x * 10",
        "pub fn scaled(state: &mut i32, x: i32) -> i32 {\n    x * 10\n}\n",
    );
    assert!(
        write
            .iter()
            .any(|probe| probe.family == ProbeFamily::StaticUnknown
                && probe.expression == "*state = 1; x * 5"),
        "a removed line with a second statement keeps its probe: {write:?}"
    );
}

#[test]
fn bare_literal_lines_are_single_literals_only() {
    for bare in [
        "1200", "-3", "1_000u64", "2.5f32", "1.", "true", "\"v1\",", "'x';", "0x1F",
    ] {
        assert!(is_bare_literal_line(bare), "{bare} must read as bare");
    }
    for not_bare in [
        "1..10",
        "a | b",
        "1 + 2",
        "x",
        "f(1)",
        "\"a\" + b",
        "1.max(2)",
        "1.max",
        "1.0.abs",
        "1.2.3",
        "Some(1)",
        "",
        "\"unterminated",
        "\"a\" \"b\"",
        "r\"raw\"",
        "b'x'",
        "-",
    ] {
        assert!(
            !is_bare_literal_line(not_bare),
            "{not_bare} must not read as bare"
        );
    }
}

/// #6675: an operand-swap rewrite keeps one probe on the added line,
/// whose `before` is the removed text; the removed side adds no second
/// static-unknown catch-all. A rewrite that changes characters
/// (`|` -> `&`) still keeps the removed side's static-unknown probe.
#[test]
fn reordered_replacement_does_not_repeat_the_removed_static_unknown() {
    let swap = |removed: &str, added: &str| ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 36,
            new_side_line: 36,
            text: added.to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 36,
            new_side_line: 36,
            text: removed.to_string(),
        }],
    };
    let removed = "(u16::from(hi) << 8) | u16::from(lo)";
    assert_eq!(
        classify_changed_line(removed),
        vec![ProbeFamily::StaticUnknown],
        "fixture: the removed line must reach the static-unknown catch-all"
    );
    let probes = probes_for_file(
        Path::new("workspace"),
        &swap(removed, "u16::from(lo) | (u16::from(hi) << 8)"),
        &RustIndex::default(),
    );
    assert!(
        probes.iter().all(|probe| probe.expression != removed),
        "the reordered removed line must not get its own probe: {probes:?}"
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.before.as_deref() == Some(removed)),
        "the added line's probe must keep the removed text as before: {probes:?}"
    );

    let changed_operator = probes_for_file(
        Path::new("workspace"),
        &swap(removed, "u16::from(lo) & (u16::from(hi) << 8)"),
        &RustIndex::default(),
    );
    assert!(
        changed_operator
            .iter()
            .any(|probe| probe.expression == removed && probe.family == ProbeFamily::StaticUnknown),
        "a changed operator keeps the removed static-unknown probe: {changed_operator:?}"
    );
    // A raw string's inner `"` flips the plain string scan: `r#"a" b"#`
    // and `r#"a"b"#` hold different values, yet the plain scan drops the
    // space it misreads as outside a string, so their sorted characters
    // agree. The raw-string guard keeps the removed probe.
    let raw = "f(r#\"a\" b\"#) | y";
    let raw_changed = "f(r#\"a\"b\"#) | y";
    assert_eq!(
        sorted_code_characters(raw),
        sorted_code_characters(raw_changed),
        "premise: the plain scan misreads the raw string"
    );
    let raw_swapped = swap(raw, raw_changed);
    assert!(
        raw_swapped.removed_lines.first().is_some_and(|line| {
            !has_adjacent_reordered_added_line(line, &raw_swapped, &raw_swapped.added_run_starts())
        }),
        "a raw-string line is never read as a reorder"
    );
    // An adjacent character-equal added line whose probe does not carry
    // the removed text as `before` (positional pairing gives it the
    // other removed line) does not suppress the removed probe.
    let paired_elsewhere = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            ChangedLine {
                line: 36,
                new_side_line: 36,
                text: "u16::from(lo) | (u16::from(hi) << 8)".to_string(),
            },
            ChangedLine {
                line: 37,
                new_side_line: 37,
                text: String::new(),
            },
        ],
        removed_lines: vec![
            ChangedLine {
                line: 36,
                new_side_line: 36,
                text: "let total = base + 1;".to_string(),
            },
            ChangedLine {
                line: 37,
                new_side_line: 36,
                text: removed.to_string(),
            },
        ],
    };
    assert!(
        paired_elsewhere.removed_lines.get(1).is_some_and(|line| {
            has_adjacent_reordered_added_line(
                line,
                &paired_elsewhere,
                &paired_elsewhere.added_run_starts(),
            )
        }),
        "premise: the added line is an adjacent reorder of the removed one"
    );
    let paired_probes = probes_for_file(
        Path::new("workspace"),
        &paired_elsewhere,
        &RustIndex::default(),
    );
    assert!(
        paired_probes
            .iter()
            .filter(|probe| probe.expression != removed)
            .all(|probe| probe.before.as_deref() != Some(removed)),
        "premise: no added probe carries the removed text: {paired_probes:?}"
    );
    assert!(
        paired_probes
            .iter()
            .any(|probe| probe.expression == removed && probe.family == ProbeFamily::StaticUnknown),
        "without a carrying added probe the removed static-unknown stays: {paired_probes:?}"
    );
    assert!(has_unpaired_quote_literal("x == '\"' | y"));
    assert!(has_unpaired_quote_literal("br\"a\" | y"));
    assert!(!has_unpaired_quote_literal("bar(\"x\") | y"));
    // Whitespace inside a string literal is content, not layout.
    let spaced = "log(\"a b\", x) | y";
    assert_ne!(
        sorted_code_characters(spaced),
        sorted_code_characters("log(\"ab\", x) | y")
    );
    assert_eq!(
        sorted_code_characters(spaced),
        sorted_code_characters("y | log(\"a b\",x)")
    );
}

// Regression: in a multi-line replacement block (`-a -b -c +x +y +z`),
// every removed line in the run shares the SAME `new_side_line` (the
// diff parser only advances it on `+`/context lines), while the added
// lines advance one per line. A naive `abs_diff <= 1` window around a
// single added line therefore loses the removed context entirely for
// the later added lines in the run (e.g. the third). The later added
// lines must still recover `before` context from the same block instead
// of getting `None`.
#[test]
fn probes_for_file_pairs_third_added_line_of_multiline_replacement() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            ChangedLine {
                line: 10,
                new_side_line: 10,
                text: "if flag_one_updated {".to_string(),
            },
            ChangedLine {
                line: 11,
                new_side_line: 11,
                text: "if flag_two_updated {".to_string(),
            },
            ChangedLine {
                line: 12,
                new_side_line: 12,
                text: "if flag_three_updated {".to_string(),
            },
        ],
        removed_lines: vec![
            ChangedLine {
                line: 10,
                new_side_line: 10,
                text: "if flag_one {".to_string(),
            },
            ChangedLine {
                line: 11,
                new_side_line: 10,
                text: "if flag_two {".to_string(),
            },
            ChangedLine {
                line: 12,
                new_side_line: 10,
                text: "if flag_three {".to_string(),
            },
        ],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

    let third = probes
        .iter()
        .find(|probe| probe.expression == "if flag_three_updated {");
    assert!(
        third.is_some(),
        "expected a probe for the third added line, got {probes:?}"
    );
    if let Some(third) = third {
        assert!(
            third.before.is_some(),
            "the third added line in a multi-line replacement must recover \
                 `before` context from its own block, not None"
        );
    }
}

// Regression: an added line with no removed counterpart nearby must not
// borrow `before` from an unrelated removed line elsewhere in the file.
#[test]
fn probes_for_file_does_not_attribute_unrelated_hunk_as_before_context() {
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if amount >= threshold {".to_string(),
            },
            ChangedLine {
                line: 50,
                new_side_line: 50,
                text: "events.notify(user_id);".to_string(),
            },
        ],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "if amount > threshold {".to_string(),
        }],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());

    let inserted = probes
        .iter()
        .find(|probe| probe.expression == "events.notify(user_id);");
    assert!(
        inserted.is_some(),
        "expected a probe for the pure insertion, got {probes:?}"
    );
    if let Some(inserted) = inserted {
        assert_eq!(
            inserted.before, None,
            "a pure insertion far from any removed line must not borrow \
                 an unrelated hunk's removed text as `before`"
        );
    }
}

#[test]
fn probes_for_file_ignores_non_behavior_lines() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![
            ChangedLine {
                line: 1,
                new_side_line: 1,
                text: "use crate::pricing;".to_string(),
            },
            ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "// comment".to_string(),
            },
        ],
        removed_lines: vec![],
    };

    let probes = probes_for_file(Path::new("workspace"), &changed, &RustIndex::default());
    assert!(probes.is_empty());
}

// RIPR-SPEC-0357: a changed `let` whose binding reaches the returned
// slice keeps its generic probe on the changed line; the flow rides along.
#[test]
fn changed_binding_return_flow_keeps_the_probe_on_the_changed_line() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let body = "pub fn family(sku: &str) -> &str {\n    let end = sku.find('-').unwrap_or_else(|| sku.len());\n    &sku[..end]\n}";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "let end = sku.find('-').unwrap_or_else(|| sku.len());".to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "let end = sku.find('-').unwrap_or(sku.len());".to_string(),
        }],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("src/lib.rs::family".to_string()),
                    name: "family".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 4,
                    body: body.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

    let [seeded] = probes.as_slice() else {
        return Err(format!("expected one probe, got {probes:?}"));
    };
    if seeded.probe.family != ProbeFamily::StaticUnknown || seeded.probe.location.line != 2 {
        return Err(format!(
            "probe must stay on the changed line: {:?}",
            seeded.probe
        ));
    }
    if seeded.binding_relation.is_some() {
        return Err("no predicate relation applies".to_string());
    }
    let flow = seeded
        .binding_return
        .as_ref()
        .ok_or_else(|| "expected a return flow".to_string())?;
    if flow.return_expression != "&sku[..end]" || flow.return_line != 3 {
        return Err(format!("unexpected flow: {flow:?}"));
    }
    Ok(())
}

// #3294: the changed `let` initializer retargets to its same-function
// predicate use. The probe is predicate-shaped at the predicate line,
// the initializers stay causal before/after evidence, and the typed
// relation rides along with the probe.
#[test]
fn changed_binding_initializer_retargets_to_predicate_use() -> Result<(), String> {
    let path = PathBuf::from("src/split.rs");
    let body = "pub fn split_first(input: &str, delim: char) -> &str {\n    let end = input.rfind(delim).map_or(0, |idx| idx);\n    let start = delim.chars().next().map_or(0, |c| c.len_utf8());\n    if end == start {\n        &input[..end]\n    } else {\n        input\n    }\n}";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "let end = input.rfind(delim).map_or(0, |idx| idx);".to_string(),
        }],
        removed_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "let end = input.rfind(delim).map_or(0, |idx| idx + 1);".to_string(),
        }],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path: path.clone(),
                functions: vec![FunctionFact {
                    id: SymbolId("src/split.rs::split_first".to_string()),
                    name: "split_first".to_string(),
                    file: path.clone(),
                    start_line: 1,
                    end_line: 9,
                    body: body.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

    let [seeded] = probes.as_slice() else {
        return Err(format!("expected one retargeted probe, got {probes:?}"));
    };
    let probe = &seeded.probe;
    let relation = &seeded.binding_relation;
    if probe.family != ProbeFamily::Predicate {
        return Err(format!("expected predicate family, got {probe:?}"));
    }
    if probe.expression != "if end == start {" || probe.location.line != 4 {
        return Err(format!(
            "probe must sit on the predicate use, got {probe:?}"
        ));
    }
    if probe.before.as_deref() != Some("input.rfind(delim).map_or(0, |idx| idx + 1)") {
        return Err(format!("old initializer is causal evidence: {probe:?}"));
    }
    if probe.after.as_deref() != Some("input.rfind(delim).map_or(0, |idx| idx)") {
        return Err(format!("new initializer is causal evidence: {probe:?}"));
    }
    let relation = relation
        .as_ref()
        .ok_or_else(|| "retargeted probe must carry the relation".to_string())?;
    if relation.binding != "end" || relation.predicate_line != 4 {
        return Err(format!(
            "relation must name the binding and use: {relation:?}"
        ));
    }
    Ok(())
}

// #3294 control: when the binding never reaches a predicate directly
// (inner-scope shadowing), the generic static-unknown path stays.
#[test]
fn shadowed_binding_initializer_keeps_static_unknown() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let body = "pub fn f() -> bool {\n    let end = 1;\n    {\n        let end = 2;\n        end == 3\n    }\n}";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 2,
            new_side_line: 2,
            text: "let end = 1;".to_string(),
        }],
        removed_lines: vec![],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                functions: vec![FunctionFact {
                    id: SymbolId("src/lib.rs::f".to_string()),
                    name: "f".to_string(),
                    file: PathBuf::from("src/lib.rs"),
                    start_line: 1,
                    end_line: 8,
                    body: body.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

    let [seeded] = probes.as_slice() else {
        return Err(format!("expected the generic probe only, got {probes:?}"));
    };
    if seeded.probe.family != ProbeFamily::StaticUnknown || seeded.binding_relation.is_some() {
        return Err(format!(
            "shadowed binding must keep the generic path: {probes:?}"
        ));
    }
    Ok(())
}

// #3294 control: a predicate line the diff itself changes keeps its
// own direct probe; the changed binding does not retarget onto it.
#[test]
fn retarget_skips_predicate_lines_that_are_changed() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let body = "pub fn f(flag: bool) -> bool {\n    let end = 1;\n    if end == 2 {\n        true\n    } else {\n        false\n    }\n}";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            ChangedLine {
                line: 2,
                new_side_line: 2,
                text: "let end = 1;".to_string(),
            },
            ChangedLine {
                line: 3,
                new_side_line: 3,
                text: "if end == 2 {".to_string(),
            },
        ],
        removed_lines: vec![],
    };
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: BTreeMap::from([(
            path.clone(),
            FileFacts {
                path,
                functions: vec![FunctionFact {
                    id: SymbolId("src/lib.rs::f".to_string()),
                    name: "f".to_string(),
                    file: PathBuf::from("src/lib.rs"),
                    start_line: 1,
                    end_line: 8,
                    body: body.into(),
                    calls: crate::analysis::facts::SharedFactSlice::empty(),
                    returns: vec![],
                    literals: crate::analysis::facts::SharedFactSlice::empty(),
                    source_role: FunctionSourceRole::Production,
                    attrs: crate::analysis::facts::SharedFactSlice::empty(),
                    impl_attrs: Vec::new(),
                    nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
                    let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
                    item: Default::default(),
                    impl_context: Default::default(),
                }],
                ..FileFacts::default()
            },
        )]),
        ..Default::default()
    });

    let probes = probes_for_file_with_relations(Path::new("workspace"), &changed, &index, &[]);

    // The changed let stays generic; the changed predicate carries its
    // own probe; neither is a retarget.
    if probes.len() != 2 {
        return Err(format!("expected two direct probes, got {probes:?}"));
    }
    if probes
        .iter()
        .any(|seeded| seeded.binding_relation.is_some())
    {
        return Err(format!(
            "no retarget may attach to a changed predicate: {probes:?}"
        ));
    }
    Ok(())
}
