#![cfg(not(ripr_lib_test_skip = "analysis::probes"))]
use super::super::super::diff::ChangedLine;
use super::super::super::rust_index::RustIndex;
use super::*;
use crate::domain::{ProbeFamily, SourceCurrentness, SymbolId};
use std::path::{Path, PathBuf};

fn removed_only_changed(line: usize, new_side_line: usize, text: &str) -> ChangedFile {
    ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![],
        removed_lines: vec![ChangedLine {
            line,
            new_side_line,
            text: text.to_string(),
        }],
    }
}

#[test]
fn removed_only_probe_resolves_base_deleted_and_keeps_new_side_coordinate() -> Result<(), String> {
    // The #3212 incident shape: a base expression whose candidate file
    // no longer contains it. In the producer slice the probe's recorded
    // coordinate stays the projected new-side position (#1222 RANK-1:
    // the index, flow classifiers, and IDE navigation all read the new
    // file); the revision semantics are carried by the disposition, and
    // consumer re-coordination is the #3212 projection slice.
    let changed = removed_only_changed(29, 13, "events.publish(invoice);");
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let Some(probe) = probes
        .iter()
        .find(|probe| probe.after.is_none() && probe.family == ProbeFamily::SideEffect)
    else {
        return Err("side-effect probe expected".to_string());
    };
    assert_eq!(
        probe.location.line, 13,
        "producer slice keeps the projected new-side coordinate"
    );
    assert_eq!(
        resolve_probe_source_currentness(&changed, probe),
        SourceCurrentness::BaseDeleted
    );
    Ok(())
}

/// #15335: the old line comes from the diff, not from the projected
/// current-file coordinate every line of a removed run shares.
#[test]
fn removed_probe_base_line_is_the_old_file_line() -> Result<(), String> {
    let mut changed = removed_only_changed(29, 13, "events.publish(invoice);");
    changed.removed_lines.push(ChangedLine {
        line: 30,
        new_side_line: 13,
        text: "ledger.persist(invoice);".to_string(),
    });
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let line_of = |text: &str| {
        probes
            .iter()
            .find(|probe| probe.after.is_none() && probe.before.as_deref() == Some(text))
            .map(|probe| {
                (
                    probe.location.line,
                    resolve_probe_base_line(&changed, probe, 0, 1),
                )
            })
    };
    assert_eq!(
        line_of("events.publish(invoice);"),
        Some((13, Some(29))),
        "{probes:?}"
    );
    assert_eq!(
        line_of("ledger.persist(invoice);"),
        Some((13, Some(30))),
        "{probes:?}"
    );
    Ok(())
}

/// Two removed lines with the same text in one run cannot be told apart
/// from the probe alone (no position), and a candidate-side probe has no old line to name.
#[test]
fn base_line_is_withheld_when_it_cannot_be_singled_out() -> Result<(), String> {
    let mut twice = removed_only_changed(29, 13, "events.publish(invoice);");
    twice.removed_lines.push(ChangedLine {
        line: 30,
        new_side_line: 13,
        text: "events.publish(invoice);".to_string(),
    });
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &twice, &index);
    let Some(removed) = probes.iter().find(|probe| probe.after.is_none()) else {
        return Err("removed-only probe expected".to_string());
    };
    assert_eq!(resolve_probe_base_line(&twice, removed, 0, 1), None);

    let added = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 7,
            new_side_line: 7,
            text: "events.publish(invoice);".to_string(),
        }],
        removed_lines: vec![],
    };
    let probes = probes_for_file(Path::new("workspace"), &added, &index);
    let Some(current) = probes.first() else {
        return Err("added probe expected".to_string());
    };
    assert_eq!(resolve_probe_base_line(&added, current, 0, 1), None);
    Ok(())
}

#[test]
fn moved_expression_resolves_moved_or_renamed() -> Result<(), String> {
    let mut changed = removed_only_changed(4, 4, "events.publish(invoice);");
    // The same expression re-appears, non-adjacent, further down the
    // candidate file: movement evidence exists, exact identity does not.
    changed.added_lines.push(ChangedLine {
        line: 50,
        new_side_line: 50,
        text: "events.publish(invoice);".to_string(),
    });
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let Some(probe) = probes
        .iter()
        .find(|probe| probe.after.is_none() && probe.family == ProbeFamily::SideEffect)
    else {
        return Err("side-effect probe expected".to_string());
    };
    assert_eq!(
        resolve_probe_source_currentness(&changed, probe),
        SourceCurrentness::MovedOrRenamed
    );
    Ok(())
}

#[test]
fn added_probe_keeps_new_side_line_and_resolves_candidate_current() -> Result<(), String> {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 7,
            new_side_line: 7,
            text: "events.publish(invoice);".to_string(),
        }],
        removed_lines: vec![],
    };
    // An index without the file keeps the added-line path on the lexical
    // classifier, which is what seeds the side-effect family here.
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let Some(probe) = probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::SideEffect)
    else {
        return Err("side-effect probe expected".to_string());
    };
    assert_eq!(probe.location.line, 7);
    assert_eq!(
        resolve_probe_source_currentness(&changed, probe),
        SourceCurrentness::CandidateCurrent
    );
    // Reused line number with a different expression must not inherit
    // base identity: ids are content-addressed over the expression.
    let other = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![ChangedLine {
            line: 7,
            new_side_line: 7,
            text: "ledger.persist(invoice);".to_string(),
        }],
        removed_lines: vec![],
    };
    let other_probes = probes_for_file(Path::new("workspace"), &other, &index);
    let Some(other_probe) = other_probes
        .iter()
        .find(|probe| probe.family == ProbeFamily::SideEffect)
    else {
        return Err("side-effect probe expected".to_string());
    };
    assert_ne!(probe.id.0, other_probe.id.0);
    Ok(())
}

/// #8838: `x >= 34804` and `x >= 44638` share the eight-hex fingerprint
/// `10e1cf10` at one owner. Which of the two takes the `.2` suffix must
/// not depend on the order the diff presents them in, and exact
/// duplicates of one expression keep their encounter-order ordinals.
fn collision_probe(expression: &str) -> SeededProbe {
    let path = PathBuf::from("src/lib.rs");
    let owner = SymbolId("src/lib.rs::collision".to_string());
    SeededProbe::from_probe(Probe {
        before_condition: None,
        id: diff_probe_id(&path, &ProbeFamily::Predicate, Some(&owner), expression, 1),
        location: SourceLocation::new(path, 1, 1),
        owner: Some(owner),
        family: ProbeFamily::Predicate,
        delta: super::super::family::delta_for_family(&ProbeFamily::Predicate),
        before: None,
        after: Some(expression.to_string()),
        expression: expression.to_string(),
        expected_sinks: vec![],
        required_oracles: vec![],
    })
}

fn ids_by_expression(probes: &[SeededProbe]) -> Vec<(String, String)> {
    let mut pairs = probes
        .iter()
        .map(|seeded| (seeded.probe.expression.clone(), seeded.probe.id.0.clone()))
        .collect::<Vec<_>>();
    pairs.sort();
    pairs
}

#[test]
fn colliding_distinct_expressions_keep_their_ids_under_reorder() -> Result<(), String> {
    let first = "x >= 34804";
    let second = "x >= 44638";
    let mut ab = vec![collision_probe(first), collision_probe(second)];
    let mut ba = vec![collision_probe(second), collision_probe(first)];
    assert_eq!(
        ab[0].probe.id.0, ab[1].probe.id.0,
        "fixture must be an actual fp8 collision"
    );
    dedup_probe_ids(&mut ab);
    dedup_probe_ids(&mut ba);
    assert_ne!(ab[0].probe.id.0, ab[1].probe.id.0);
    assert_eq!(
        ids_by_expression(&ab),
        ids_by_expression(&ba),
        "expression-to-id association must not follow encounter order"
    );
    // The real payload digests begin `10e1cf105ca4` (first) and
    // `10e1cf10d8ef` (second): the first keeps the bare id it has always
    // had in the order the diff listed it, so an existing suppression
    // for it still names it.
    let base = "probe:src_lib.rs:predicate:10e1cf10";
    assert_eq!(
        ids_by_expression(&ab),
        vec![
            (first.to_string(), base.to_string()),
            (second.to_string(), format!("{base}.2"))
        ]
    );
    Ok(())
}

#[test]
fn exact_duplicate_expressions_keep_encounter_order_ordinals() {
    let line = "x >= 34804";
    let mut probes = vec![
        collision_probe(line),
        collision_probe(line),
        collision_probe(line),
    ];
    let base = probes[0].probe.id.0.clone();
    dedup_probe_ids(&mut probes);
    let ids = probes
        .iter()
        .map(|seeded| seeded.probe.id.0.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        vec![base.clone(), format!("{base}.2"), format!("{base}.3")]
    );
}

#[test]
fn resolver_stays_unresolved_without_diff_evidence() {
    let changed = ChangedFile {
        path: PathBuf::from("src/lib.rs"),
        added_lines: vec![],
        removed_lines: vec![],
    };
    let bare = Probe {
        before_condition: None,
        id: diff_probe_id(
            &changed.path,
            &ProbeFamily::SideEffect,
            Some(&SymbolId("owner".to_string())),
            "x()",
            1,
        ),
        location: SourceLocation::new(PathBuf::from("src/lib.rs"), 1, 1),
        owner: None,
        family: ProbeFamily::SideEffect,
        delta: super::super::family::delta_for_family(&ProbeFamily::SideEffect),
        before: None,
        after: None,
        expression: "x()".to_string(),
        expected_sinks: vec![],
        required_oracles: vec![],
    };
    assert_eq!(
        resolve_probe_source_currentness(&changed, &bare),
        SourceCurrentness::UnresolvedSubject
    );
}

/// A production fn and a `#[test]` fn opening on one physical line must
/// not turn the production candidate into test evidence; a line owned
/// only by the test fn still is evidence.
#[test]
fn same_line_production_and_test_fn_keeps_production_eligible() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "pub fn g(x: i32) -> bool { x > 2 } #[test] fn t() { assert!(true); }\n\
                      #[test]\n\
                      fn only_test() { assert!(true); }\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
    let test_fn = facts
        .functions
        .iter()
        .find(|f| f.name == "t")
        .ok_or("fn t not indexed")?;
    assert!(
        test_fn.source_role.is_evidence_role(),
        "fixture: t is a test"
    );
    assert!(!changed_line_is_test_evidence(&index, &path, 1, &[]));
    assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
    Ok(())
}

/// #9177: a helper `fn` declared inside a `#[test]` body is part of the
/// test, not a production candidate; a production fn's own nested helper
/// stays eligible.
#[test]
fn helper_fn_nested_in_a_test_fn_is_test_evidence() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "#[test]\n\
                      fn check_it() {\n\
                      fn assert_send<T: Send>() {}\n\
                      assert_send::<u8>();\n\
                      }\n\
                      pub fn prod(x: i32) -> i32 {\n\
                      fn helper(y: i32) -> i32 { y + 1 }\n\
                      helper(x)\n\
                      }\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
    let nested = facts
        .functions
        .iter()
        .find(|f| f.name == "assert_send")
        .ok_or("nested helper not indexed")?;
    assert!(
        !nested.source_role.is_evidence_role(),
        "fixture: the nested helper is indexed with a production role"
    );
    assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
    assert!(!changed_line_is_test_evidence(&index, &path, 7, &[]));
    Ok(())
}

/// A helper opened on its test's opening line owns that shared line
/// ambiguously, but its later body lines are still test evidence.
#[test]
fn helper_sharing_the_test_opening_line_keeps_later_lines_test_evidence() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "#[test]\n\
                      fn check_it() { fn helper() {\n\
                      persist();\n\
                      } }\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
    let helper = facts
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .ok_or("fn helper not indexed")?;
    assert!(
        !helper.source_role.is_evidence_role(),
        "fixture: helper is indexed as production"
    );
    assert!(changed_line_is_test_evidence(&index, &path, 3, &[]));
    Ok(())
}

/// A production fn that starts on a test fn's closing line is a sibling,
/// not a nested helper, so its probe stays production-eligible.
#[test]
fn sibling_fn_on_a_test_fns_closing_line_stays_production() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "#[test]\n\
                      fn check_it() {\n\
                      assert!(true);\n\
                      } fn live() { persist(); }\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
    let live = facts
        .functions
        .iter()
        .find(|f| f.name == "live")
        .ok_or("fn live not indexed")?;
    assert!(
        !live.source_role.is_evidence_role(),
        "fixture: live is production"
    );
    assert!(!changed_line_is_test_evidence(&index, &path, 4, &[]));
    Ok(())
}

/// A test fn nested on its enclosing production fn's opening line owns
/// only that shared line ambiguously; its later body lines stay evidence.
#[test]
fn nested_same_line_test_fn_body_lines_stay_test_evidence() -> Result<(), String> {
    let path = PathBuf::from("src/lib.rs");
    let source = "fn outer() { #[cfg(test)] fn helper() {\n\
                      assert!(true);\n\
                      } }\n";
    let mut index = RustIndex::default();
    index.insert_file_only(
        path.clone(),
        crate::analysis::rust_index::summarize_file(path.clone(), source.to_string()),
    );
    let facts = find_file_facts(&index, &path).ok_or("file facts missing")?;
    let helper = facts
        .functions
        .iter()
        .find(|f| f.name == "helper")
        .ok_or("fn helper not indexed")?;
    assert!(
        helper.source_role.is_evidence_role(),
        "fixture: helper is test"
    );
    assert!(!changed_line_is_test_evidence(&index, &path, 1, &[]));
    assert!(changed_line_is_test_evidence(&index, &path, 2, &[]));
    Ok(())
}

/// #3718: lines inside an inline `#[cfg(test)]` module are test
/// evidence even when no function owns them; anything else fails
/// closed to production-eligible (false).
#[test]
fn cfg_test_module_scope_grants_evidence_without_function_owner() {
    let source = "pub fn triage(input: &str) -> bool {\n\
             \x20   !input.is_empty()\n\
             }\n\
             \n\
             #[cfg(test)]\n\
             mod tests {\n\
             \x20   const FIXTURE_JSON: &str = r#\"{\n\
             \x20       \"producer_id\": \"abc\",\n\
             \x20   }\"#;\n\
             }\n";
    // The raw-string data line inside the cfg(test) module.
    assert!(line_in_cfg_test_module(source, 8));
    // The module opener and production lines are not evidence.
    assert!(!line_in_cfg_test_module(source, 6));
    assert!(!line_in_cfg_test_module(source, 2));
    // A bare `mod tests` without cfg(test) grants nothing.
    let bare = source.replace("#[cfg(test)]\n", "");
    assert!(!line_in_cfg_test_module(&bare, 7));
    // Out-of-line declarations contribute no scope here.
    assert!(!line_in_cfg_test_module("mod tests;\n", 1));
    // Degenerate inputs fail closed.
    assert!(!line_in_cfg_test_module(source, 0));
    assert!(!line_in_cfg_test_module(source, 99));
}

/// #3718: comments between `pub` and `const`-style items and nested
/// modules resolve through the same masked scan.
#[test]
fn cfg_test_module_scope_handles_comments_and_nesting() {
    let source = "#[cfg(test)]\n\
             mod outer {\n\
             \x20   // a comment with { brace\n\
             \x20   mod inner {\n\
             \x20       const DEEP: u32 = 1;\n\
             \x20   }\n\
             }\n\
             pub fn live() {}\n";
    assert!(line_in_cfg_test_module(source, 5));
    assert!(!line_in_cfg_test_module(source, 8));
}

/// Review (#3721): string-bearing predicates, one-line modules,
/// same-line nested openers, and spaced visibility all resolve.
#[test]
fn cfg_test_module_scope_covers_predicates_and_brace_edges() {
    // `feature = "slow"` keeps its literal for the shared classifier.
    let gated = "#[cfg(all(test, feature = \"slow\"))]\n\
             mod tests {\n\
             \x20   const JSON: &str = \"{}\";\n\
             }\n\
             pub fn live() {}\n";
    assert!(line_in_cfg_test_module(gated, 3));
    assert!(!line_in_cfg_test_module(gated, 5));
    // A one-line module contributes no scope to later lines.
    let one_liner = "#[cfg(test)] mod tests {}\n\
             const LIMIT: usize = 2;\n";
    assert!(!line_in_cfg_test_module(one_liner, 2));
    // A same-line nested opener never shifts the parent entry: one
    // `}` closes the nested block while the outer test scope stays
    // open; only the second `}` ends it.
    let nested_same_line = "#[cfg(test)] mod tests { mod nested {\n\
             \x20   const DEEP: u32 = 1;\n\
             }\n\
             }\n\
             const LIMIT: usize = 2;\n";
    assert!(line_in_cfg_test_module(nested_same_line, 2));
    assert!(!line_in_cfg_test_module(nested_same_line, 5));
    // Spaced visibility is legal Rust.
    let spaced = "#[cfg(test)]\n\
             pub (crate) mod tests {\n\
             \x20   const VALUE: u32 = 3;\n\
             }\n";
    assert!(line_in_cfg_test_module(spaced, 3));
}

/// #1428: the closing brace of a requires_test inline module is test
/// evidence like its contents; a production closing brace stays
/// eligible, and the module opener stays outside the scope.
#[test]
fn cfg_test_module_scope_includes_closing_brace() {
    let source = "#[cfg(test)]\n\
         mod tests {\n\
         \x20   #[test]\n\
         \x20   fn case() {\n\
         \x20       assert!(true);\n\
         \x20   }\n\
         }\n";
    assert!(!line_in_cfg_test_module(source, 2));
    assert!(line_in_cfg_test_module(source, 4));
    assert!(line_in_cfg_test_module(source, 6));
    assert!(line_in_cfg_test_module(source, 7));
    let production = "pub fn live() -> bool {\n\
         \x20   true\n\
         }\n";
    assert!(!line_in_cfg_test_module(production, 3));
}

/// #14089: the module brace offset was measured from the text after the
/// same-line attribute and indentation, then used to slice the whole
/// line, which landed inside a multibyte char of the module name.
#[test]
fn cfg_test_module_scope_reads_a_same_line_attribute_before_a_non_ascii_name() {
    let source = "#[cfg(test)] mod dक्iscarded {\n\
             \x20   const DEEP: u32 = 1;\n\
             }\n\
             const LIMIT: usize = 2;\n";
    assert!(line_in_cfg_test_module(source, 2));
    assert!(!line_in_cfg_test_module(source, 4));
    // Indented, with visibility, and a same-line nested block.
    let nested = "    #[cfg(test)] pub(crate) mod 日本 { mod inner {\n\
             \x20       const DEEP: u32 = 1;\n\
             \x20   }\n\
             }\n\
             const LIMIT: usize = 2;\n";
    assert!(line_in_cfg_test_module(nested, 2));
    assert!(line_in_cfg_test_module(nested, 3));
    assert!(!line_in_cfg_test_module(nested, 5));
    // `modé` is one identifier, not the `mod` keyword.
    let not_a_module = "#[cfg(test)]\nmodé {\n    const X: u32 = 1;\n}\n";
    assert!(!line_in_cfg_test_module(not_a_module, 3));
}
fn macro_source_index(path: &Path, source: &str) -> RustIndex {
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files: std::collections::BTreeMap::from([(
            path.to_path_buf(),
            crate::analysis::FileFacts {
                path: path.to_path_buf(),
                source: source.into(),
                ..crate::analysis::FileFacts::default()
            },
        )]),
        ..Default::default()
    })
}

/// #8999 item 6 (log 756c279): changed matcher/transcriber lines of a
/// `macro_rules!` definition are token text, so they seed one honest
/// `static_unknown` probe per definition, never `field_construction`,
/// `match_arm` or `call_deletion`; an ordinary fn body beside the
/// definition keeps its expression probe.
#[test]
fn macro_rules_definition_lines_seed_one_static_unknown_not_expression_probes() {
    let source = "macro_rules! info {\n    ($args:ident) => {\n        log!(Level::Info, $args)\n    };\n    ($name:ident: $ty:ty) => {\n        $name { field: $ty }\n    };\n}\nfn check(n: usize) -> bool {\n    n >= 4\n}\n";
    let path = PathBuf::from("src/macros.rs");
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            line(2, "($args:ident) => {"),
            line(3, "log!(Level::Info, $args)"),
            line(5, "($name:ident: $ty:ty) => {"),
            line(6, "$name { field: $ty }"),
            line(10, "n >= 4"),
        ],
        removed_lines: vec![line(10, "n > 4")],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let in_macro = probes
        .iter()
        .filter(|probe| probe.location.line <= 8)
        .collect::<Vec<_>>();
    assert_eq!(in_macro.len(), 1, "one probe per definition: {in_macro:?}");
    assert_eq!(in_macro[0].family, ProbeFamily::StaticUnknown);
    assert!(
        probes
            .iter()
            .any(|probe| probe.location.line == 10 && probe.family == ProbeFamily::Predicate),
        "ordinary fn body beside the macro keeps its probe: {probes:?}"
    );
}

/// #13983: parameter lines of a fn declared in a macro invocation body are
/// declarations, never `field_construction`; the fn body keeps its probe,
/// the same list outside a macro behaves as before, and a real record
/// initializer in a macro body still probes as `field_construction`.
#[test]
fn macro_body_fn_parameters_are_not_field_construction_probes() {
    let path = PathBuf::from("src/lib.rs");
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    let families = |source: &str, lines: &[(usize, &str)]| {
        let changed = ChangedFile {
            path: path.clone(),
            added_lines: lines.iter().map(|(n, t)| line(*n, t)).collect(),
            removed_lines: Vec::new(),
        };
        let index = macro_source_index(&path, source);
        probes_for_file(Path::new("workspace"), &changed, &index)
            .iter()
            .map(|probe| (probe.location.line, probe.family.clone()))
            .collect::<Vec<_>>()
    };
    let params = [
        (3, "    pub fn mul3("),
        (4, "        a: u32,"),
        (5, "        b: u32,"),
        (6, "        c: u32,"),
        (7, "    ) -> u32 {"),
        (8, "        a * b * c"),
    ];
    let in_macro = "macro_rules! feature { ($($i:item)*) => { $($i)* } }\nfeature! {\n    pub fn mul3(\n        a: u32,\n        b: u32,\n        c: u32,\n    ) -> u32 {\n        a * b * c\n    }\n}\n";
    let found = families(in_macro, &params);
    assert!(
        !found
            .iter()
            .any(|(l, f)| (4..=6).contains(l) && *f == ProbeFamily::FieldConstruction),
        "macro fn parameter probed as field_construction: {found:?}"
    );
    assert!(
        found.iter().any(|(l, _)| *l == 8),
        "fn body in the macro keeps a probe: {found:?}"
    );

    // Control: the same list outside a macro never reads as a field.
    let plain =
        "pub fn mul3(\n    a: u32,\n    b: u32,\n    c: u32,\n) -> u32 {\n    a * b * c\n}\n";
    let found = families(
        plain,
        &[(2, "    a: u32,"), (3, "    b: u32,"), (4, "    c: u32,")],
    );
    assert!(
        !found
            .iter()
            .any(|(_, f)| *f == ProbeFamily::FieldConstruction),
        "plain fn parameter probed as field_construction: {found:?}"
    );

    // Negative control: a record initializer in a macro body still probes.
    let record = "wrap! {\n    Task {\n        buffered: None,\n    }\n}\n";
    let found = families(record, &[(3, "        buffered: None,")]);
    assert!(
        found
            .iter()
            .any(|(l, f)| *l == 3 && *f == ProbeFamily::FieldConstruction),
        "macro-body construction lost its probe: {found:?}"
    );

    // A call (not a fn header) in a macro body is not a parameter list.
    let call = "wrap! {\n    make(\n        a: 1,\n    )\n}\n";
    let found = families(call, &[(3, "        a: 1,")]);
    assert!(
        found
            .iter()
            .any(|(l, f)| *l == 3 && *f == ProbeFamily::FieldConstruction),
        "macro-body call argument lost its probe: {found:?}"
    );
}

/// #13983 remainder: the same holds behind a generic list with `=`/`->`
/// bounds, in a macro-wrapped `impl`/`trait` body and in a nested item
/// macro; a call argument in a method body there keeps its probe.
#[test]
fn macro_body_fn_parameters_in_item_containers_are_not_field_construction_probes() {
    let path = PathBuf::from("src/lib.rs");
    let source = "feature! {\n    pub fn assoc<I: Iterator<Item = u8>, F: Fn() -> u8>(\n        it: I,\n    ) -> usize {\n        it.count()\n    }\n    impl Foo {\n        pub fn method(\n            n: u32,\n        ) -> u32 {\n            make(\n                n: 1,\n            )\n        }\n    }\n    pub trait Tr {\n        fn req(\n            m: u32,\n        ) -> u32;\n    }\n    feature! {\n        pub fn nested(\n            z: u32,\n        ) -> u32 {\n            z\n        }\n    }\n}\n";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: source
            .lines()
            .enumerate()
            .map(|(index, text)| ChangedLine {
                line: index + 1,
                new_side_line: index + 1,
                text: text.to_string(),
            })
            .collect(),
        removed_lines: Vec::new(),
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let fields = probes
        .iter()
        .filter(|probe| probe.family == ProbeFamily::FieldConstruction)
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    // Lines 3, 9, 18 and 23 are parameters; line 12 is a call argument.
    assert_eq!(fields, vec![12], "all probes: {probes:?}");
    assert!(
        probes.iter().any(|probe| probe.location.line == 5),
        "fn body in the macro keeps a probe: {probes:?}"
    );
}

/// RIPR-SPEC-0369: changed lines inside `verus! { .. }` are Verus syntax.
/// Exec text, `ensures`, `spec fn` and `proof` lines seed one
/// `static_unknown` probe per region and diff side (a replaced line pairs its
/// old text into the added-side probe), never an expression family; an
/// ordinary fn beside the block keeps its normal probe.
#[test]
fn verus_region_lines_seed_one_static_unknown_not_expression_probes() {
    let source = "use vstd::prelude::*;\nverus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n    ensures r <= 200,\n{\n    x + 2\n}\nspec fn adult(age: u32) -> bool { age >= 21 }\nproof fn lemma(x: int) {\n    assert(x / 2 <= x + 1) by (nonlinear_arith);\n}\n}\nfn check(n: usize) -> bool {\n    n >= 4\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![
            line(4, "requires x < 100,"),
            line(5, "ensures r <= 200,"),
            line(7, "x + 2"),
            line(9, "spec fn adult(age: u32) -> bool { age >= 21 }"),
            line(11, "assert(x / 2 <= x + 1) by (nonlinear_arith);"),
            line(15, "n >= 4"),
        ],
        removed_lines: vec![line(5, "ensures r <= 100,"), line(15, "n > 4")],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let inside = probes
        .iter()
        .filter(|probe| probe.location.line <= 13)
        .collect::<Vec<_>>();
    assert!(
        inside
            .iter()
            .all(|probe| probe.family == ProbeFamily::StaticUnknown),
        "{inside:?}"
    );
    // A removed line replaced by an added one is paired into the added-side
    // probe (`before` carries the old text); only a removed line with no
    // added counterpart gets a removed-side probe (see the removed-only test).
    assert_eq!(
        inside.len(),
        1,
        "one paired probe for the region: {inside:?}"
    );
    assert!(
        inside[0].before.is_some() && inside[0].after.is_some(),
        "removed text is paired into the added-side probe: {inside:?}"
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.location.line == 15 && probe.family == ProbeFamily::Predicate),
        "ordinary fn beside the block keeps its probe: {probes:?}"
    );
}

/// RIPR-SPEC-0369: a removed-only edit inside a region seeds exactly one
/// removed-side `static_unknown` probe from the old-source region, even when
/// the new file no longer holds the deleted lines.
#[test]
fn removed_only_verus_region_lines_seed_one_removed_side_static_unknown() {
    let source =
        "verus! {\nfn inc(x: u32) -> (r: u32)\n    requires x < 100,\n{\n    x + 2\n}\n}\n";
    let path = PathBuf::from("src/lib.rs");
    let line = |number: usize, new_side: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: new_side,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![],
        removed_lines: vec![line(4, 4, "ensures r <= 200,"), line(5, 4, "decreases x,")],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
    assert!(probes[0].after.is_none() && probes[0].before.is_some());
}

/// RIPR-SPEC-0369: a changed line that also holds code outside the `verus!`
/// extent keeps ordinary seeding end to end.
#[test]
fn a_line_mixing_verus_region_and_outside_code_keeps_ordinary_probes() {
    let source = "fn a(n: usize) -> bool { verus! { fn b() {} } n >= 4 }\n";
    let path = PathBuf::from("src/lib.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![ChangedLine {
            line: 1,
            new_side_line: 1,
            text: "fn a(n: usize) -> bool { verus! { fn b() {} } n >= 4 }".to_string(),
        }],
        removed_lines: vec![],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    assert!(
        probes
            .iter()
            .all(|probe| probe.family != ProbeFamily::StaticUnknown)
            && !probes.is_empty(),
        "{probes:?}"
    );
}

/// Removed-only macro definition text is also macro text.
#[test]
fn removed_macro_rules_lines_do_not_seed_expression_probes() {
    let path = PathBuf::from("src/macros.rs");
    // New file has the (already edited) macro; old text is reconstructed.
    let source = "macro_rules! m {\n    () => {\n        1\n    };\n}\n";
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![],
        removed_lines: vec![ChangedLine {
            line: 3,
            new_side_line: 3,
            text: "$name { field: $ty }".to_string(),
        }],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
    assert_eq!(probes[0].before.as_deref(), Some("$name { field: $ty }"));
}
/// Same-named definitions (cfg-exclusive pair) each keep their own probe.
#[test]
fn same_named_macro_definitions_each_seed_their_own_unknown() {
    let source = "#[cfg(unix)]\nmacro_rules! m {\n    () => { 1 };\n}\n#[cfg(not(unix))]\nmacro_rules! m {\n    () => { 2 };\n}\n";
    let path = PathBuf::from("src/macros.rs");
    let line = |number: usize, text: &str| ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    };
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![line(3, "() => { 1 };"), line(7, "() => { 2 };")],
        removed_lines: vec![],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let mut lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    lines.sort_unstable();
    assert_eq!(lines, vec![3, 7], "{probes:?}");
    assert!(
        probes
            .iter()
            .all(|probe| probe.family == ProbeFamily::StaticUnknown)
    );
}
fn macro_line(number: usize, text: &str) -> ChangedLine {
    ChangedLine {
        line: number,
        new_side_line: number,
        text: text.to_string(),
    }
}

/// Devin: an edited macro inside an inline `#[cfg(test)]` module is test
/// evidence, not a production probe; the production macro is the control.
#[test]
fn macro_inside_an_inline_test_module_seeds_no_probe() {
    let source = "macro_rules! prod {\n    () => { 1 };\n}\n#[cfg(test)]\nmod tests {\n    macro_rules! helper {\n        () => { 2 };\n    }\n}\n";
    let path = PathBuf::from("src/macros.rs");
    let changed = ChangedFile {
        path: path.clone(),
        added_lines: vec![macro_line(2, "() => { 1 };"), macro_line(7, "() => { 2 };")],
        removed_lines: vec![],
    };
    let index = macro_source_index(&path, source);
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    let lines = probes
        .iter()
        .map(|probe| probe.location.line)
        .collect::<Vec<_>>();
    assert_eq!(lines, vec![2], "test-module macro stays out: {probes:?}");
    assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
}

/// Devin: an attribute-only edit inside a transcriber is a macro edit on
/// both diff sides, despite the general `#` line exclusion.
#[test]
fn attribute_only_edit_inside_a_macro_seeds_unknown_on_both_sides() {
    let source = "macro_rules! m {\n    () => {\n        #[derive(Clone, Debug)]\n        struct S;\n    };\n}\n";
    let path = PathBuf::from("src/macros.rs");
    let index = macro_source_index(&path, source);
    let both = ChangedFile {
        path: path.clone(),
        // Faithful diff text keeps the source indentation, so the old
        // file can be reconstructed and the removed side is macro-owned.
        added_lines: vec![macro_line(3, "        #[derive(Clone, Debug)]")],
        removed_lines: vec![macro_line(3, "        #[derive(Clone)]")],
    };
    let probes = probes_for_file(Path::new("workspace"), &both, &index);
    // One probe per diff side: the added probe pairs its old line as
    // `before`, and the removed side seeds its own.
    assert_eq!(probes.len(), 2, "{probes:?}");
    assert!(
        probes
            .iter()
            .any(|probe| probe.before.as_deref() == Some("#[derive(Clone)]")
                && probe.after.is_some()),
        "{probes:?}"
    );
    assert!(
        probes
            .iter()
            .any(|probe| probe.before.is_some() && probe.after.is_none()),
        "{probes:?}"
    );
    assert!(
        probes
            .iter()
            .all(|probe| probe.family == ProbeFamily::StaticUnknown)
    );
    let removed_only = ChangedFile {
        path: path.clone(),
        added_lines: vec![],
        removed_lines: vec![macro_line(3, "#[derive(Clone)]")],
    };
    let probes = probes_for_file(Path::new("workspace"), &removed_only, &index);
    assert_eq!(probes.len(), 1, "{probes:?}");
    assert_eq!(probes[0].family, ProbeFamily::StaticUnknown);
    // Control: the same attribute outside any macro is still ignored.
    let plain = macro_source_index(&path, "#[derive(Clone, Debug)]\nstruct S;\n");
    let outside = ChangedFile {
        path,
        added_lines: vec![macro_line(1, "#[derive(Clone, Debug)]")],
        removed_lines: vec![],
    };
    assert!(probes_for_file(Path::new("workspace"), &outside, &plain).is_empty());
}

/// Devin: a one-line macro definition sharing its line with changed code
/// outside its extent must not swallow that code.
#[test]
fn a_line_mixing_a_macro_definition_and_other_code_keeps_normal_seeding() {
    let text = "fn f() { macro_rules! m { () => { 1 } } let n = 3; if n > 4 { go(); } }";
    let path = PathBuf::from("src/macros.rs");
    let index = macro_source_index(&path, &format!("{text}\n"));
    let changed = ChangedFile {
        path,
        added_lines: vec![macro_line(1, text)],
        removed_lines: vec![],
    };
    let probes = probes_for_file(Path::new("workspace"), &changed, &index);
    assert!(
        probes
            .iter()
            .any(|probe| probe.family != ProbeFamily::StaticUnknown),
        "code outside the macro extent keeps an expression probe: {probes:?}"
    );
}

/// #18014: identical-text removed lines of one run name their own old line by
/// probe position, but only when the count of twins equals the count of
/// identical removed lines; otherwise the pairing is undetermined.
#[test]
fn identical_removed_lines_are_named_by_position_only_when_it_determines_them() -> Result<(), String>
{
    let mut twice = removed_only_changed(29, 13, "events.publish(invoice);");
    twice.removed_lines.push(ChangedLine {
        line: 30,
        new_side_line: 13,
        text: "events.publish(invoice);".to_string(),
    });
    let index = RustIndex::default();
    let probes = probes_for_file(Path::new("workspace"), &twice, &index);
    let Some(removed) = probes.iter().find(|probe| probe.after.is_none()) else {
        return Err("removed-only probe expected".to_string());
    };
    assert_eq!(resolve_probe_base_line(&twice, removed, 0, 2), Some(29));
    assert_eq!(resolve_probe_base_line(&twice, removed, 1, 2), Some(30));
    // Twin count disagreeing with the identical lines: undetermined.
    assert_eq!(resolve_probe_base_line(&twice, removed, 0, 3), None);
    assert_eq!(resolve_probe_base_line(&twice, removed, 2, 2), None);
    Ok(())
}
