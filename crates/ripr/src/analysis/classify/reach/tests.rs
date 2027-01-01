#![cfg(not(ripr_lib_test_skip = "analysis::classify::reach"))]
use super::*;
use crate::analysis::facts::{FileFacts, FunctionSourceRole, OwnedRustIndex};
use crate::domain::SymbolId;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn parsed_index(files: &[(&str, &str)]) -> Result<RustIndex, String> {
    use crate::analysis::syntax::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let mut index = RustIndex::default();
    for (path, source) in files {
        let facts = RaRustSyntaxAdapter.summarize_file(Path::new(path), source)?;
        let functions = facts.functions.clone();
        let tests = facts.tests.clone();
        index.insert_file_only(PathBuf::from(path), facts);
        index.extend_functions(functions);
        index.extend_tests(tests);
    }
    Ok(index)
}

fn owner_named<'a>(index: &'a RustIndex, name: &str) -> Result<&'a FunctionSummary, String> {
    index
        .functions()
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| format!("owner {name} indexed"))
}

/// #12900: a private helper behind a public entry that a test calls is
/// tested through that caller chain, at any hop up to the bound.
#[test]
fn helper_behind_a_tested_public_entry_is_tested_through_a_caller() -> Result<(), String> {
    let lib = "pub fn parse(s: &str) -> u32 { step(s) }\n\
                   fn step(s: &str) -> u32 { digits(s) + 1 }\n\
                   fn digits(s: &str) -> u32 { s.len() as u32 }\n";
    let test = "#[test]\nfn parses() { assert!(parse(\"ab\") > 0); }\n";
    let index = parsed_index(&[("src/lib.rs", lib), ("tests/parse.rs", test)])?;
    for owner in ["step", "digits"] {
        assert!(
            owner_tested_through_production_caller(owner_named(&index, owner)?, &index),
            "{owner} is reached through the tested entry `parse`"
        );
    }
    Ok(())
}

/// The negative: a caller that no test calls (an unexercised sibling, the
/// `compile_time_marker_test_no_observation` shape) gives no such chain,
/// and neither does an owner with no production caller at all.
#[test]
fn unexercised_sibling_caller_or_no_caller_is_not_a_tested_chain() -> Result<(), String> {
    let lib = "struct W(u32);\n\
                   impl W {\n    fn peek(&self) -> u32 { self.get() }\n    fn get(&self) -> u32 { self.0 }\n}\n\
                   pub fn lonely() -> u32 { 1 }\n";
    let test = "#[test]\nfn unrelated() { assert_eq!(2, 2); }\n";
    let index = parsed_index(&[("src/lib.rs", lib), ("tests/t.rs", test)])?;
    for owner in ["get", "lonely"] {
        assert!(
            !owner_tested_through_production_caller(owner_named(&index, owner)?, &index),
            "{owner} has no production caller that tests call"
        );
    }
    Ok(())
}

/// A caller in a test-only module is a test-side lookalike, not a
/// production link, and a caller name that more than
/// `MAX_LINK_DEFINITIONS` production functions define is not followed: a
/// test calling `run` could mean any of them.
#[test]
fn test_module_caller_and_ambiguous_caller_name_are_not_links() -> Result<(), String> {
    let lib = "fn helper() -> u32 { 1 }\n\
                   pub mod a { pub fn run() -> u32 { super::helper() } }\n\
                   pub mod b { pub fn run() -> u32 { 2 } }\n\
                   pub mod c { pub fn run() -> u32 { 3 } }\n\
                   pub mod d { pub fn run() -> u32 { 4 } }\n\
                   fn lonely() -> u32 { 3 }\n\
                   pub fn entry() -> u32 { orphan() }\n\
                   fn orphan() -> u32 { 5 }\n\
                   #[cfg(test)]\nmod tests {\n    fn wrap() -> u32 { super::lonely() }\n    fn unused() -> u32 { super::entry() }\n    #[test]\n    fn calls_wrap() { assert_eq!(wrap(), 3); }\n}\n";
    let test = "#[test]\nfn runs() { assert!(ripr_fixture::a::run() > 0); }\n";
    let index = parsed_index(&[("src/lib.rs", lib), ("tests/run.rs", test)])?;
    for owner in ["helper", "lonely", "orphan"] {
        assert!(
            !owner_tested_through_production_caller(owner_named(&index, owner)?, &index),
            "{owner} must not be tested through an ambiguous, test-side or dead-helper caller"
        );
    }
    Ok(())
}

fn tally<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
    let mut counts: HashMap<&'a str, usize> = HashMap::new();
    for name in names {
        *counts.entry(name).or_insert(0) += 1;
    }
    counts
}

#[test]
fn one_identifier_walk_keeps_named_and_free_occurrences_in_order() {
    let source = "fn café() { café(); m::café(); x.café(); T::café(); } // café in prose";
    IDENTIFIER_WALKS.with(|walks| walks.set(0));
    let packed = scan_source_namings(source);
    assert_eq!(IDENTIFIER_WALKS.with(|walks| walks.get()), 1);
    assert_eq!(
        packed.iter().collect::<Vec<_>>(),
        [
            ("T", 1, 1),
            ("café", 5, 2),
            ("fn", 1, 1),
            ("in", 1, 0),
            ("m", 1, 1),
            ("prose", 1, 0),
            ("x", 1, 1),
        ]
    );
}

#[test]
fn given_free_and_method_names_when_packed_then_every_name_keeps_both_counts() {
    let source =
        "use crate::m::kb;\nfn kb() {}\nfn f() { kb(); kb(); x.kb(); Size::mb(); mb(); }\n";
    let expected_named: HashMap<String, usize> = tally(identifiers_outside_fn_definition(source))
        .into_iter()
        .map(|(name, n)| (name.to_string(), n))
        .collect();
    let expected_free: HashMap<String, usize> = tally(free_function_namings(source))
        .into_iter()
        .map(|(name, n)| (name.to_string(), n))
        .collect();
    assert!(!expected_named.is_empty() && !expected_free.is_empty());
    let packed = scan_source_namings(source);
    let mut named = HashMap::new();
    let mut free = HashMap::new();
    let mut previous: Option<&str> = None;
    for (name, named_count, free_count) in packed.iter() {
        assert!(previous < Some(name), "names are distinct and sorted");
        previous = Some(name);
        assert!(named_count + free_count > 0, "{name} carries a count");
        add_tally(&mut named, name, named_count);
        add_tally(&mut free, name, free_count);
    }
    assert_eq!(named, expected_named);
    assert_eq!(free, expected_free);
    assert_eq!(packed.tallies.len(), packed.iter().count());
    assert_eq!(scan_source_namings(""), SourceNamings::default());
}

#[test]
fn given_no_related_tests_when_building_reach_evidence_then_stage_is_no() {
    let evidence = reach_evidence(&[], None, || false);

    assert_eq!(evidence.state, StageState::No);
    assert_eq!(evidence.confidence, Confidence::Medium);
    assert_eq!(
        evidence.summary,
        "No static test path found for the changed owner"
    );
}

#[test]
fn given_related_tests_when_building_reach_evidence_then_names_owner_and_tests() {
    let owner = function("discounted_total");
    let first = test("below_threshold");
    let second = test("at_threshold");
    let third = test("above_threshold");
    let fourth = test("large_amount");
    let related = vec![
        (&first, RelationReason::DirectOwnerCall),
        (&second, RelationReason::DirectOwnerCall),
        (&third, RelationReason::DirectOwnerCall),
        (&fourth, RelationReason::DirectOwnerCall),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(evidence.confidence, Confidence::Medium);
    assert_eq!(
        evidence.summary,
        "Related tests appear to reach discounted_total: below_threshold, at_threshold, above_threshold"
    );
}

#[test]
fn given_only_proximity_relations_when_building_reach_evidence_then_reach_is_no() {
    let owner = function("untested_rounding");
    let neighbour = test("discount_applies_at_100");
    let token_match = test("rounding_table_loads");
    let module_peer = test("module_smoke");
    let related = vec![
        (&neighbour, RelationReason::SameTestFile),
        (&token_match, RelationReason::WeakTokenSubstring),
        (&module_peer, RelationReason::SameModule),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::No);
    assert_eq!(evidence.confidence, Confidence::Medium);
    // #8387: a name-token neighbour is not a place to look. File and
    // module rows may still be named; the token match must not lead.
    assert_eq!(
        evidence.summary,
        "No test is seen calling untested_rounding; tests share only its file or a name token: discount_applies_at_100, module_smoke"
    );
    assert!(
        !evidence.summary.contains("rounding_table_loads"),
        "name-token tests must not appear in reach look-text: {}",
        evidence.summary
    );
}

/// #8387 (serde_json `d8bbd39`): a name-token test the diff itself adds is
/// named first, ahead of same-file neighbours; untouched name-token tests
/// stay unnamed and the reach state and confidence do not move.
#[test]
fn given_a_diff_added_name_token_test_when_building_reach_evidence_then_it_is_named_first() {
    let owner = function("as_f32");
    let doc = TestSummary {
        file: PathBuf::from("src/number.rs"),
        start_line: 176,
        end_line: 180,
        ..test("src/number.rs - from_f64 (line 176)")
    };
    let added = TestSummary {
        file: PathBuf::from("tests/test.rs"),
        start_line: 2178,
        end_line: 2191,
        ..test("test_partialeq_f32_out_of_range")
    };
    let other_token = TestSummary {
        file: PathBuf::from("tests/lexical/num.rs"),
        start_line: 72,
        end_line: 80,
        ..test("float_test")
    };
    let related = vec![
        (&doc, RelationReason::SameTestFile),
        (&added, RelationReason::WeakTokenSubstring),
        (&other_token, RelationReason::WeakTokenSubstring),
    ];
    let files = [crate::analysis::diff::ChangedFile {
        path: PathBuf::from("tests/test.rs"),
        added_lines: vec![crate::analysis::diff::ChangedLine {
            line: 2180,
            text: String::new(),
            new_side_line: 2180,
        }],
        removed_lines: Vec::new(),
    }];
    let touched = crate::analysis::classify::DiffTouchedTests::from_changed_files(
        &files,
        [&doc, &added, &other_token],
    );

    let plain = reach_evidence(&related, Some(&owner), || false);
    let with_diff = reach_evidence_with_diff(&related, Some(&owner), Some(&touched), || false);

    assert_eq!(
        plain.summary,
        "No test is seen calling as_f32; tests share only its file or a name token: src/number.rs - from_f64 (line 176)"
    );
    assert_eq!(
        with_diff.summary,
        "No test is seen calling as_f32; tests share only its file or a name token: test_partialeq_f32_out_of_range, src/number.rs - from_f64 (line 176)"
    );
    assert!(
        !with_diff.summary.contains("float_test"),
        "{}",
        with_diff.summary
    );
    assert_eq!(with_diff.state, plain.state);
    assert_eq!(with_diff.confidence, plain.confidence);
}

/// #8387: when every related row is a name-token match, reach still
/// reports the honest no-call fact but must not name those tests as
/// where to look.
#[test]
fn given_only_name_token_relations_when_building_reach_evidence_then_names_no_test() {
    let owner = function("pad_using");
    let next_token = test("next_returns_none");
    let fold_token = test("fold_accumulates");
    let related = vec![
        (&next_token, RelationReason::WeakTokenSubstring),
        (&fold_token, RelationReason::WeakTokenSubstring),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::No);
    assert_eq!(evidence.confidence, Confidence::Medium);
    assert_eq!(
        evidence.summary,
        "No test is seen calling pad_using; tests share only a name token"
    );
    assert!(
        !evidence.summary.contains("next_returns_none")
            && !evidence.summary.contains("fold_accumulates"),
        "name-token tests must not appear in reach look-text: {}",
        evidence.summary
    );
}

#[test]
fn given_proximity_test_invoking_a_custom_macro_when_building_reach_evidence_then_reach_stays_weak()
{
    let owner = function("tax_total");
    let mut macro_caller = test("vat_boundary_is_checked_by_macro");
    macro_caller.body = "assert_eq!(macro_tax_case!(100), 120);".into();
    let related = vec![(&macro_caller, RelationReason::WeakTokenSubstring)];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(evidence.confidence, Confidence::Low);
    assert_eq!(
        evidence.summary,
        "No test is seen calling tax_total; tests share only a name token"
    );
    assert!(
        !evidence
            .summary
            .contains("vat_boundary_is_checked_by_macro"),
        "name-token tests must not appear in reach look-text: {}",
        evidence.summary
    );
}

/// #17339: a same-file macro whose definition ripr reads in full hides no
/// call, so it no longer keeps an unnamed owner "maybe reached". A macro from
/// elsewhere still does.
#[test]
fn a_neighbour_test_using_only_a_macro_its_file_defines_leaves_reach_at_no() -> Result<(), String> {
    let source = |definition: &str| {
        format!(
            "pub fn bounded_len(len: usize) -> usize {{ len }}\n\n#[cfg(test)]\nmod tests {{\n    {definition}\n\n    #[test]\n    fn ratio() {{\n        assert_delta!(1.0, 1.0);\n    }}\n}}\n"
        )
    };
    let seen = "macro_rules! assert_delta { ($x:expr, $y:expr) => { assert!($x == $y) }; }";
    let hidden = "macro_rules! assert_delta { ($x:expr, $y:expr) => { helpers::check!($x, $y) }; }";
    for (definition, with_index, expected) in [
        (seen, true, StageState::No),
        (seen, false, StageState::Weak),
        (hidden, true, StageState::Weak),
        ("use helpers::assert_delta;", true, StageState::Weak),
    ] {
        let index = parsed_index(&[("src/lib.rs", &source(definition))])?;
        let owner = owner_named(&index, "bounded_len")?;
        let neighbour = index
            .tests()
            .first()
            .ok_or("the neighbour test is indexed")?;
        let related = vec![(neighbour, RelationReason::SameTestFile)];
        let evidence = reach_evidence_reading_macros(
            &related,
            Some(owner),
            None,
            ProximityMacros(&|_| false, with_index.then_some(&index)),
            || owner_may_be_reached_unseen(owner, &index),
        );
        assert_eq!(evidence.state, expected, "{definition} {with_index}");
    }
    // A macro body that names the owner may call it.
    let named = "macro_rules! assert_delta { ($x:expr, $y:expr) => { bounded_len(1) }; }";
    let index = parsed_index(&[("src/lib.rs", &source(named))])?;
    let owner = owner_named(&index, "bounded_len")?;
    let neighbour = index
        .tests()
        .first()
        .ok_or("the neighbour test is indexed")?;
    let evidence = reach_evidence_reading_macros(
        &[(neighbour, RelationReason::SameTestFile)],
        Some(owner),
        None,
        ProximityMacros(&|_| false, Some(&index)),
        || owner_may_be_reached_unseen(owner, &index),
    );
    assert_eq!(evidence.state, StageState::Weak);
    Ok(())
}

/// A closed macro is accepted by its whole bare name only: a non-ASCII or raw
/// spelling names another macro, and a path may lead to one.
#[test]
fn a_closed_macro_is_accepted_only_by_its_whole_bare_name() {
    let closed = BTreeSet::from(["check".to_string()]);
    let outside = |body: &str| invokes_macro_outside(body, &|_| false, &closed);
    assert!(!outside("check!(1); assert!(ok);"));
    assert!(!outside("check!(cfg!(miri));"));
    for body in [
        "\u{e9}check!(1);",
        "r#check!(1);",
        "helpers::check!(1);",
        "helpers::/* here */check!(1);",
        "check!(other!(1));",
    ] {
        assert!(outside(body), "{body}");
    }
}

#[test]
fn given_owner_named_and_token_relations_when_building_reach_evidence_then_omits_token_name() {
    let owner = function("parse_summary");
    let named = test("parse_summary_callee_witness_pins_variant");
    let token_match = test("parse_summary_other_receiver_pins_same_variant");
    let related = vec![
        (&named, RelationReason::OwnerNamedTest),
        (&token_match, RelationReason::WeakTokenSubstring),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || true);

    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(evidence.confidence, Confidence::Low);
    assert_eq!(
        evidence.summary,
        "No test is seen calling parse_summary; tests share only its file or a name token: parse_summary_callee_witness_pins_variant"
    );
    assert!(
        !evidence
            .summary
            .contains("parse_summary_other_receiver_pins_same_variant"),
        "name-token tests must not appear in reach look-text: {}",
        evidence.summary
    );
}

#[test]
fn given_only_proximity_relations_for_an_owner_named_elsewhere_then_reach_stays_weak() {
    let owner = function("check_score_invariants");
    let neighbour = test("validate_score_accepts_in_range_values");
    let related = vec![(&neighbour, RelationReason::WeakTokenSubstring)];

    let evidence = reach_evidence(&related, Some(&owner), || true);

    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(evidence.confidence, Confidence::Low);
    assert_eq!(
        evidence.summary,
        "No test is seen calling check_score_invariants; tests share only a name token"
    );
    assert!(
        !evidence
            .summary
            .contains("validate_score_accepts_in_range_values"),
        "name-token tests must not appear in reach look-text: {}",
        evidence.summary
    );
}

#[test]
fn owner_name_counts_as_referenced_anywhere_but_its_fn_line() {
    let own = "pub fn fragile_fee(w: u32) -> u32 {\n    w\n}\n";
    assert!(!names_identifier_outside_fn_definition(own, "fragile_fee"));
    assert!(!names_identifier_outside_fn_definition(
        "fn r#fragile_fee() {}\nfn fragile_fees() {}\nlet x = my_fragile_fee;",
        "fragile_fee"
    ));
    for referencing in [
        "quote(fragile_fee(1))",
        "v.map(fragile_fee)",
        "pub use crate::fragile_fee as fee;",
        "/// assert_eq!(fragile_fee(1), 0);",
        "proptest! { fn p(w in 0u32..) { fragile_fee(w); } }",
        "let f = crate::fragile_fee;",
    ] {
        assert!(
            names_identifier_outside_fn_definition(&format!("{own}{referencing}"), "fragile_fee"),
            "{referencing}"
        );
    }
    // `fn` must be the keyword, not the tail of another identifier.
    assert!(names_identifier_outside_fn_definition(
        "let cfn fragile_fee",
        "fragile_fee"
    ));
}

#[test]
fn unseen_reach_names_parses_each_file_once_not_per_owner() {
    let mut files = BTreeMap::new();
    let mut functions = Vec::new();
    for file_i in 0..4 {
        let path = PathBuf::from(format!("src/mod{file_i}.rs"));
        // Three files parse `doc`+`!` but are not external docs, so the
        // uncached `.any()` walk cannot short-circuit before the last file.
        let mut source = if file_i == 3 {
            String::from("#![doc = include_str!(\"README.md\")]\n")
        } else {
            String::from("#[doc = \"include_str! is described here\"]\n")
        };
        for fn_i in 0..10 {
            let name = format!("owner_{file_i}_{fn_i}");
            source.push_str(&format!("pub fn {name}() {{}}\n"));
            let mut owner = function(&name);
            owner.file = path.clone();
            functions.push(owner);
        }
        files.insert(
            path.clone(),
            FileFacts {
                path,
                source: source.into(),
                ..FileFacts::default()
            },
        );
    }
    let index = RustIndex::from_owned(OwnedRustIndex {
        files,
        functions: functions.clone(),
        ..Default::default()
    });
    let _ = take_external_docs_parse_count();
    let names = UnseenReachNames::build(&index);
    assert_eq!(
        take_external_docs_parse_count(),
        4,
        "workspace unseen-reach must parse each external-doc file once"
    );
    for _ in 0..5 {
        for owner in &functions {
            assert!(
                names.may_reach_unseen(owner),
                "external docs keep every owner possibly unseen"
            );
        }
    }
    assert_eq!(
        take_external_docs_parse_count(),
        0,
        "cached may_reach_unseen must not reparse"
    );
    let _ = take_external_docs_parse_count();
    for owner in &functions {
        assert!(owner_may_be_reached_unseen(owner, &index));
    }
    assert_eq!(
        take_external_docs_parse_count(),
        4 * functions.len(),
        "the uncached per-owner path still parses every file for every owner"
    );
}

/// #13754: the file-fact producer answers external docs from the clean
/// parse it already holds, so the unseen-reach scan reads the stored bit
/// and parses nothing; facts without the answer still parse, with the
/// same verdict.
#[test]
fn producer_answers_external_docs_so_unseen_reach_parses_nothing() -> Result<(), String> {
    let plain = [
        ("src/plain.rs", "pub fn plain() {}\n"),
        (
            "src/literal.rs",
            "#![doc = \"mentions include_str! in a literal\"]\npub fn lit() {}\n",
        ),
        (
            "src/let_doc.rs",
            "pub fn read() -> &'static str {\n    let doc = include_str!(\"x.md\");\n    doc\n}\n",
        ),
    ];
    let documented = [
        (
            "src/gated.rs",
            "#![cfg_attr(docsrs, doc = include_str!(\"../README.md\"))]\npub fn gated() {}\n",
        ),
        (
            "src/lib.rs",
            "#![doc = include_str!(\"../README.md\")]\npub fn documented() {}\n",
        ),
    ];
    // Premise: each stored answer is the gated parse's answer for that
    // clean source, and the producer stored one for every file.
    for (path, source) in plain.iter().chain(&documented) {
        let index = parsed_index(&[(path, source)])?;
        let file = index
            .files()
            .get(Path::new(path))
            .ok_or_else(|| format!("{path} indexed"))?;
        assert!(
            file.data().macro_candidates.is_some(),
            "{path} parses cleanly"
        );
        let expected = documented.iter().any(|(doc_path, _)| doc_path == path);
        assert_eq!(file.data().external_docs, Some(expected), "{path}");
        assert_eq!(
            includes_external_docs_with(source, true),
            expected,
            "{path}"
        );
    }

    let without_docs = parsed_index(&plain)?;
    let mut with_docs_files = plain.to_vec();
    with_docs_files.extend(documented);
    let with_docs = parsed_index(&with_docs_files)?;
    let _ = take_external_docs_parse_count();
    assert!(!UnseenReachNames::build(&without_docs).external_docs);
    assert!(UnseenReachNames::build(&with_docs).external_docs);
    let owner = owner_named(&with_docs, "plain")?;
    assert!(owner_may_be_reached_unseen(owner, &with_docs));
    assert_eq!(
        take_external_docs_parse_count(),
        0,
        "stored answers leave nothing to parse"
    );

    // Hand-built facts carry no answer: the scan parses them and agrees.
    let mut owned = with_docs.clone();
    for (path, _) in &with_docs_files {
        let mut facts = owned
            .owned_file(Path::new(path))
            .ok_or_else(|| format!("{path} indexed"))?;
        facts.external_docs = None;
        owned.insert_file_only(PathBuf::from(path), facts);
    }
    let _ = take_external_docs_parse_count();
    assert!(UnseenReachNames::build(&owned).external_docs);
    assert_eq!(
        take_external_docs_parse_count(),
        4,
        "without stored answers each file that passes the text gate parses"
    );
    Ok(())
}

#[test]
fn unseen_reach_names_agrees_with_per_owner_scan() {
    let named = "pub fn fragile_fee(w: u32) -> u32 { w }\nfn helper() { fragile_fee(1); }\n";
    let silent = "pub fn lonely() {}\n";
    let docs = "#![doc = include_str!(\"README.md\")]\npub fn unused() {}\n";
    let file = |path: &str, source: &str| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                source: source.into(),
                ..FileFacts::default()
            },
        )
    };
    let index_for = |files, functions| {
        RustIndex::from_owned(OwnedRustIndex {
            files,
            functions,
            ..Default::default()
        })
    };
    let named_index = index_for(
        BTreeMap::from([file("src/named.rs", named), file("src/silent.rs", silent)]),
        vec![function("fragile_fee"), function("lonely")],
    );
    let docs_index = index_for(
        BTreeMap::from([file("src/docs.rs", docs)]),
        vec![function("unused"), function("lonely")],
    );
    let mut trait_owner = function("fmt");
    trait_owner.id = SymbolId("src/lib.rs::impl Display for Money::fmt".to_string());
    let trait_index = index_for(
        BTreeMap::from([file("src/silent.rs", silent)]),
        vec![trait_owner],
    );
    for index in [&named_index, &docs_index, &trait_index] {
        let names = UnseenReachNames::build(index);
        for owner in index.functions().iter() {
            assert_eq!(
                names.may_reach_unseen(owner),
                owner_may_be_reached_unseen(owner, index),
                "{}",
                owner.name
            );
        }
    }
    let names = UnseenReachNames::build(&named_index);
    assert!(names.may_reach_unseen(&function("fragile_fee")));
    assert!(!names.may_reach_unseen(&function("lonely")));
    assert!(UnseenReachNames::build(&docs_index).may_reach_unseen(&function("lonely")));
}

/// #13577: one diff run builds this struct over several overlapping
/// indexes (one per distinct reach closure), and each build rescanned
/// every source. Inside a run scope each distinct text scans once; the
/// tallies equal an independent per-source reference, and a changed
/// source (a renamed free function) rescans only itself.
#[test]
fn unseen_reach_names_scan_each_source_once_per_run() {
    let reference = |sources: &[&str]| {
        let mut named: HashMap<String, usize> = HashMap::new();
        let mut free: HashMap<String, usize> = HashMap::new();
        for source in sources {
            for name in identifiers_outside_fn_definition(source) {
                *named.entry(name.to_string()).or_insert(0) += 1;
            }
            for name in free_function_namings(source) {
                *free.entry(name.to_string()).or_insert(0) += 1;
            }
        }
        (named, free)
    };
    let before = [
        "pub fn price(w: u32) -> u32 { w }\nfn helper() { price(1); Money::price(2); }\n",
        "pub fn lonely() {}\nfn other() { lonely(); }\n",
        "fn third() { price(3); }\n",
    ];
    let renamed_text = before.map(|source| source.replace("price", "unit_price"));
    let renamed = [
        renamed_text[0].as_str(),
        renamed_text[1].as_str(),
        renamed_text[2].as_str(),
    ];
    let index_of = |sources: &[&str]| {
        let files = sources
            .iter()
            .enumerate()
            .map(|(position, source)| {
                let path = PathBuf::from(format!("src/f{position}.rs"));
                (
                    path.clone(),
                    FileFacts {
                        path,
                        source: (*source).into(),
                        ..FileFacts::default()
                    },
                )
            })
            .collect();
        RustIndex::from_owned(OwnedRustIndex {
            files,
            ..Default::default()
        })
    };
    let _ = take_source_namings_scans();
    let _scope = crate::analysis::syntax::run_memo::enter();
    for (round, sources) in [&before, &before, &before, &renamed, &renamed]
        .into_iter()
        .enumerate()
    {
        let names = UnseenReachNames::build(&index_of(sources));
        let (named, free) = reference(sources);
        assert_eq!(names.named, named, "round {round}");
        assert_eq!(names.named_free, free, "round {round}");
    }
    // Three distinct texts, then the two the rename touched (the third is
    // unchanged and stays served): not five builds times three files.
    assert_eq!(take_source_namings_scans(), 5);
}

/// #9169: a foreign trait's method runs through language dispatch that
/// never spells its name, so it keeps the unseen-reach allowance; a
/// workspace-declared trait's method does not.
#[test]
fn a_workspace_trait_impl_method_gets_no_unseen_reach_allowance() {
    let silent = "pub fn lonely() {}\n";
    let impl_method = |name: &str, id: &str, trait_path: &str| {
        let mut owner = function(name);
        owner.id = SymbolId(id.to_string());
        owner.item.container = FunctionContainer::TraitImpl {
            trait_path: trait_path.to_string(),
            self_ty: "Inc".to_string(),
            impl_generics: None,
        };
        owner
    };
    let mut declared = function("process");
    declared.item.container = FunctionContainer::Trait {
        trait_name: "Step".to_string(),
    };
    let workspace_impl = impl_method("process", "src/lib.rs::impl Step for Inc::process", "Step");
    let crate_path_impl = impl_method(
        "process",
        "src/lib.rs::impl crate::Step for Inc::process",
        "crate::Step",
    );
    let generic_impl = impl_method(
        "process",
        "src/lib.rs::impl Step<u8> for Inc::process",
        "Step<u8>",
    );
    let foreign_impl = impl_method("fmt", "src/lib.rs::impl Display for Inc::fmt", "Display");
    // A same-named workspace trait does not make a path through another
    // crate the workspace's own.
    let mut shadowed = function("fmt");
    shadowed.item.container = FunctionContainer::Trait {
        trait_name: "Display".to_string(),
    };
    let std_path_impl = impl_method(
        "fmt",
        "src/lib.rs::impl fmt::Display for Inc::fmt",
        "fmt::Display",
    );
    let functions = vec![
        declared,
        workspace_impl.clone(),
        crate_path_impl.clone(),
        generic_impl.clone(),
        foreign_impl.clone(),
        shadowed,
        std_path_impl.clone(),
    ];
    let index = RustIndex::from_owned(OwnedRustIndex {
        files: BTreeMap::from([(
            PathBuf::from("src/silent.rs"),
            FileFacts {
                path: PathBuf::from("src/silent.rs"),
                source: silent.into(),
                ..FileFacts::default()
            },
        )]),
        functions,
        ..Default::default()
    });
    let names = UnseenReachNames::build(&index);
    for owner in [&workspace_impl, &crate_path_impl, &generic_impl] {
        assert!(
            !owner_may_be_reached_unseen(owner, &index),
            "{}",
            owner.id.0
        );
        assert!(!names.may_reach_unseen(owner), "{}", owner.id.0);
    }
    // `Display` is declared in the workspace here, so the bare path is the
    // workspace's; only the path through `fmt::` stays foreign.
    assert!(!owner_may_be_reached_unseen(&foreign_impl, &index));
    assert!(owner_may_be_reached_unseen(&std_path_impl, &index));
    assert!(names.may_reach_unseen(&std_path_impl));
    // With no workspace declaration, the same bare name is a foreign trait.
    let foreign_only = RustIndex::from_owned(OwnedRustIndex {
        functions: vec![foreign_impl.clone()],
        ..Default::default()
    });
    assert!(owner_may_be_reached_unseen(&foreign_impl, &foreign_only));
    assert!(UnseenReachNames::build(&foreign_only).may_reach_unseen(&foreign_impl));
}

/// #9169 review: a module-qualified workspace path is the workspace's, and
/// a bare name the file imports from another crate is not, even when the
/// workspace declares a trait of the same name (`std::ops::Add`).
#[test]
fn trait_identity_follows_the_path_and_the_files_foreign_imports() {
    let impl_method = |name: &str, trait_path: &str, file: &str| {
        let mut owner = function(name);
        owner.id = SymbolId(format!("{file}::impl {trait_path} for Num::{name}"));
        owner.file = PathBuf::from(file);
        owner.item.container = FunctionContainer::TraitImpl {
            trait_path: trait_path.to_string(),
            self_ty: "Num".to_string(),
            impl_generics: None,
        };
        owner
    };
    let declared = |trait_name: &str| {
        let mut declaration = function("m");
        declaration.item.container = FunctionContainer::Trait {
            trait_name: trait_name.to_string(),
        };
        declaration
    };
    let file = |path: &str, source: &str| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                source: source.into(),
                ..FileFacts::default()
            },
        )
    };
    let nested = impl_method("process", "crate::traits::Step", "src/a.rs");
    let parent = impl_method("process", "super::traits::Step", "src/a.rs");
    let imported_std = impl_method("add", "Add", "src/ops.rs");
    let local_bare = impl_method("add", "Add", "src/local.rs");
    // A crate named like a local root keyword prefix is still foreign.
    let lookalike = impl_method("add", "Add", "src/lookalike.rs");
    let index = RustIndex::from_owned(OwnedRustIndex {
        files: BTreeMap::from([
            file("src/a.rs", "pub fn lonely() {}\n"),
            file("src/ops.rs", "use std::ops::Add;\npub fn lonely() {}\n"),
            file("src/local.rs", "use crate::Add;\npub fn lonely() {}\n"),
            file(
                "src/lookalike.rs",
                "use crates_x::Add;\nuse selfish::Sub;\npub fn lonely() {}\n",
            ),
        ]),
        functions: vec![
            declared("Step"),
            declared("Add"),
            nested.clone(),
            parent.clone(),
            imported_std.clone(),
            local_bare.clone(),
            lookalike.clone(),
        ],
        ..Default::default()
    });
    let names = UnseenReachNames::build(&index);
    for owner in [&nested, &parent, &local_bare] {
        assert!(
            !owner_may_be_reached_unseen(owner, &index),
            "{}",
            owner.id.0
        );
        assert!(!names.may_reach_unseen(owner), "{}", owner.id.0);
    }
    for owner in [&nested, &parent, &local_bare, &imported_std, &lookalike] {
        assert_eq!(
            names.runs_through_language_dispatch(owner),
            owner_runs_through_language_dispatch(owner, &index),
            "{}",
            owner.id.0
        );
    }
    // The operator `+` runs `add` without spelling it.
    assert!(owner_may_be_reached_unseen(&imported_std, &index));
    assert!(names.may_reach_unseen(&imported_std));
    assert!(names.runs_through_language_dispatch(&imported_std));
    assert!(owner_may_be_reached_unseen(&lookalike, &index));
    assert!(names.may_reach_unseen(&lookalike));
    assert!(names.runs_through_language_dispatch(&lookalike));
}

/// #10061: a trait declared in a sibling workspace crate is the workspace's
/// whether the impl imports it by name (`use rcore::Stream;`) or spells the
/// crate path, so it gets no unseen-reach allowance. A crate that is not a
/// workspace member keeps the foreign-trait reading, and so does a bare
/// name the file never imports from a workspace crate.
#[test]
fn a_trait_from_a_sibling_workspace_crate_gets_no_unseen_reach_allowance()
-> Result<(), Box<dyn std::error::Error>> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let workspace = std::env::temp_dir().join(format!("ripr-sibling-trait-{stamp}"));
    // `rcore` declares `Stream`; `rmid` only re-exports the foreign `Display`.
    for (member, source) in [
        ("rcore", "pub trait Stream {\n    fn size_hint(&self);\n}\n"),
        ("rmid", "pub use std::fmt::Display;\n"),
    ] {
        std::fs::create_dir_all(workspace.join(member).join("src"))?;
        std::fs::write(workspace.join(member).join("src/lib.rs"), source)?;
    }
    let impl_method = |name: &str, trait_path: &str, file: &str| {
        let mut owner = function(name);
        owner.id = SymbolId(format!("{file}::impl {trait_path} for Take::{name}"));
        owner.file = PathBuf::from(file);
        owner.item.container = FunctionContainer::TraitImpl {
            trait_path: trait_path.to_string(),
            self_ty: "Take".to_string(),
            impl_generics: None,
        };
        owner
    };
    let mut declaration = function("size_hint");
    declaration.item.container = FunctionContainer::Trait {
        trait_name: "Stream".to_string(),
    };
    let file = |path: &str, source: &str| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                source: source.into(),
                ..FileFacts::default()
            },
        )
    };
    let by_import = impl_method("size_hint", "Stream", "util/a.rs");
    let by_path = impl_method("size_hint", "rcore::Stream", "util/b.rs");
    let outside_import = impl_method("size_hint", "Stream", "util/c.rs");
    let outside_path = impl_method("size_hint", "other::Stream", "util/d.rs");
    // A member's re-export of a genuine foreign trait keeps the dispatch
    // allowance: no member declares a trait named `Display`.
    let reexport_import = impl_method("fmt", "Display", "util/e.rs");
    let reexport_path = impl_method("fmt", "rmid::Display", "util/f.rs");
    // With the declaration indexed, and with the member unindexed (the
    // Draft/Fast shape): the root and bare-name arms must not need
    // `traits.contains`. `workspace_crates` names a member that
    // `package_names` (the root manifest alone) does not.
    for declared in [true, false] {
        let mut functions = vec![
            by_import.clone(),
            by_path.clone(),
            outside_import.clone(),
            outside_path.clone(),
            reexport_import.clone(),
            reexport_path.clone(),
        ];
        if declared {
            functions.push(declaration.clone());
        }
        let mut index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([
                file("util/a.rs", "use rcore::Stream;\npub fn lonely() {}\n"),
                file("util/b.rs", "pub fn lonely() {}\n"),
                file("util/c.rs", "use outside::Stream;\npub fn lonely() {}\n"),
                file("util/d.rs", "pub fn lonely() {}\n"),
                file("util/e.rs", "use rmid::Display;\npub fn lonely() {}\n"),
                file("util/f.rs", "pub fn lonely() {}\n"),
            ]),
            functions,
            package_names: BTreeSet::from(["rutil".to_string()]),
            ..Default::default()
        });
        index.workspace_crates =
            BTreeSet::from(["rcore".to_string(), "rmid".to_string(), "rutil".to_string()]);
        index.workspace_member_dirs = vec![workspace.join("rcore"), workspace.join("rmid")];
        let names = UnseenReachNames::build(&index);
        for owner in [&by_import, &by_path] {
            assert!(
                !owner_may_be_reached_unseen(owner, &index),
                "{} declared={declared}",
                owner.id.0
            );
            assert!(
                !names.may_reach_unseen(owner),
                "{} declared={declared}",
                owner.id.0
            );
        }
        // Discriminating negatives: a non-member crate stays foreign.
        for owner in [
            &outside_import,
            &outside_path,
            &reexport_import,
            &reexport_path,
        ] {
            assert!(
                owner_may_be_reached_unseen(owner, &index),
                "{} declared={declared}",
                owner.id.0
            );
            assert!(
                names.may_reach_unseen(owner),
                "{} declared={declared}",
                owner.id.0
            );
        }
    }
    let _ = std::fs::remove_dir_all(&workspace);
    Ok(())
}

/// #14068: a `trait` under a directory the workspace walk never enters
/// (`fixtures`, `node_modules`) is not a member's declaration. Those files
/// are outside the corpus the classified cache key hashes, and reading them
/// let a compile-fail fixture rule reach out. The same trait in the
/// member's `src` still removes the allowance.
#[test]
fn a_trait_under_an_ignored_member_directory_is_not_a_member_declaration()
-> Result<(), Box<dyn std::error::Error>> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let workspace = std::env::temp_dir().join(format!("ripr-ignored-dir-trait-{stamp}"));
    let member = workspace.join("rmid");
    std::fs::create_dir_all(member.join("src"))?;
    std::fs::write(member.join("src/lib.rs"), "pub use std::fmt::Display;\n")?;
    let declaration = "pub trait Display {\n    fn fmt(&self);\n}\n";
    let mut owner = function("fmt");
    owner.id = SymbolId("util/f.rs::impl rmid::Display for Take::fmt".to_string());
    owner.file = PathBuf::from("util/f.rs");
    owner.item.container = FunctionContainer::TraitImpl {
        trait_path: "rmid::Display".to_string(),
        self_ty: "Take".to_string(),
        impl_generics: None,
    };
    let index = || {
        let mut index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("util/f.rs"),
                FileFacts {
                    path: PathBuf::from("util/f.rs"),
                    source: "pub fn lonely() {}\n".into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![owner.clone()],
            package_names: BTreeSet::from(["rutil".to_string()]),
            ..Default::default()
        });
        index.workspace_crates = BTreeSet::from(["rmid".to_string(), "rutil".to_string()]);
        index.workspace_member_dirs = vec![member.clone()];
        index
    };
    let allowed = || {
        let index = index();
        let names = UnseenReachNames::build(&index);
        let direct = owner_may_be_reached_unseen(&owner, &index);
        assert_eq!(direct, names.may_reach_unseen(&owner));
        direct
    };
    for ignored in ["tests/fixtures", "node_modules/pkg", "fixtures"] {
        let directory = member.join(ignored);
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join("declares.rs"), declaration)?;
        assert!(allowed(), "trait under {ignored} must not count");
        std::fs::remove_dir_all(&directory)?;
    }
    // Discriminating positive: the walk still reads the member's sources.
    std::fs::write(member.join("src/declares.rs"), declaration)?;
    assert!(!allowed(), "trait under src must count");
    let _ = std::fs::remove_dir_all(&workspace);
    Ok(())
}

/// #15040: a workspace member outside the root is read from disk but is
/// not in the corpus the cache key hashes, so its identity must move when
/// the trait names or the manifest move, and only then. A workspace with
/// every member below the root has no such identity.
#[test]
fn out_of_root_member_identity_follows_its_traits_and_manifest()
-> Result<(), Box<dyn std::error::Error>> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let base = std::env::temp_dir().join(format!("ripr-out-of-root-member-{stamp}"));
    let root = base.join("ws");
    let shared = base.join("shared");
    std::fs::create_dir_all(root.join("inner/src"))?;
    std::fs::create_dir_all(shared.join("src"))?;
    std::fs::write(root.join("inner/src/lib.rs"), "pub trait Inner {}\n")?;
    std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"shared\"\n")?;
    std::fs::write(shared.join("src/lib.rs"), "pub use std::fmt::Display;\n")?;

    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"inner\"]\n",
    )?;
    assert_eq!(out_of_root_member_identity(&root), None);

    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"inner\", \"../shared\"]\n",
    )?;
    let before = out_of_root_member_identity(&root).ok_or("identity expected")?;
    assert_eq!(
        out_of_root_member_identity(&root).as_deref(),
        Some(before.as_str()),
        "identity is stable for unchanged inputs"
    );
    // An edit that declares no trait is not an input.
    std::fs::write(shared.join("src/helper.rs"), "pub fn helper() {}\n")?;
    assert_eq!(
        out_of_root_member_identity(&root).as_deref(),
        Some(before.as_str())
    );
    // An in-root member is covered by the corpus hash, not by this.
    std::fs::write(root.join("inner/src/more.rs"), "pub trait More {}\n")?;
    assert_eq!(
        out_of_root_member_identity(&root).as_deref(),
        Some(before.as_str())
    );
    std::fs::write(
        shared.join("src/declares.rs"),
        "pub trait Display {\n    fn fmt(&self);\n}\n",
    )?;
    let declared = out_of_root_member_identity(&root).ok_or("identity expected")?;
    assert_ne!(declared, before, "a new trait name moves the identity");
    std::fs::write(shared.join("Cargo.toml"), "[package]\nname = \"renamed\"\n")?;
    let renamed = out_of_root_member_identity(&root).ok_or("identity expected")?;
    assert_ne!(renamed, declared, "the member manifest moves the identity");
    let _ = std::fs::remove_dir_all(&base);
    Ok(())
}

#[test]
fn reach_imported_names_matches_the_filtered_foreign_and_workspace_scans() {
    let source = "use workspace::Add;
use dep::Sub;
use dep::Unrelated;
use crate::Local;
                  mod inner { use workspace::inner::Mul; }
";
    let crates = BTreeSet::from(["workspace".to_string()]);
    let traits = HashSet::from(["Add".to_string(), "Sub".to_string(), "Mul".to_string()]);
    let (foreign, workspace) = reach_imported_names(source, &crates, &traits);
    let filtered_foreign: Vec<String> = foreign_imported_names(source)
        .into_iter()
        .filter(|name| traits.contains(name))
        .collect();
    assert_eq!(foreign, filtered_foreign);
    assert_eq!(workspace, workspace_imported_names(source, &crates));
    assert!(foreign.iter().any(|name| name == "Add"));
    assert!(foreign.iter().any(|name| name == "Sub"));
    assert!(!foreign.iter().any(|name| name == "Unrelated"));
    assert!(!foreign.iter().any(|name| name == "Local"));
    assert!(workspace.iter().any(|name| name == "Add"));
    assert!(!workspace.iter().any(|name| name == "Sub"));
}

/// #9169 review: the `use` scan reads items, not text. A word ending in
/// `use` before a real import, a newline after `use`, and a commented-out
/// import all resolve like the plain `use std::ops::Add;`.
#[test]
fn foreign_imports_are_read_from_use_items_not_from_text() {
    let imports = |source: &str| foreign_imported_names(source).contains(&"Add".to_string());
    assert!(imports("use std::ops::Add;\n"));
    assert!(imports("// because the trait\nuse std::ops::Add;\n"));
    // The matched `use` sits inside a word, with a real import after it.
    assert!(imports(
        "fn reuse() { let because = 1; } use std::ops::Add;\n"
    ));
    assert!(imports("const S: u8 = house; use std::ops::Add;\n"));
    assert!(imports("use\nstd::ops::Add;\n"));
    assert!(imports("pub  use\tstd::ops::Add;\n"));
    assert!(!imports("// use std::ops::Add;\nfn f() {}\n"));
    assert!(!imports("/* use std::ops::Add; */ fn f() {}\n"));
    assert!(!imports("use crate::Add;\n"));
    // Roots that only start like a local keyword are foreign imports.
    assert!(imports("use crates_x::Add;\n"));
    assert!(imports("use selfish::Add;\n"));
    assert!(imports("use superconsole::Add;\n"));
    assert!(!imports("/* /* */ use std::ops::Add; */ fn f() {}\n"));
    // A foreign import after a commented one still counts.
    assert!(imports("/* use crate::Add; */ use std::ops::Add;\n"));
}

/// #10050: the `use` scan masks string and character literals as well as
/// comments, so a comment marker inside a literal never hides a later
/// import, and a `use` quoted in a literal is not an import.
#[test]
fn foreign_imports_survive_comment_markers_inside_literals() {
    let imports = |source: &str| foreign_imported_names(source).contains(&"Add".to_string());
    let after = "use std::ops::Add;\n";
    // The issue's example.
    assert!(imports(&format!("const LABEL: &str = \"//\"; {after}")));
    assert!(imports(&format!("const L: &str = \"/*\"; {after}")));
    assert!(imports(&format!("const L: &str = r#\"//\"#; {after}")));
    assert!(imports(&format!(
        "const L: &str = r##\"a \"# // b\"##; {after}"
    )));
    assert!(imports(&format!("const L: &[u8] = b\"//\"; {after}")));
    assert!(imports(&format!("const L: &[u8] = br#\"/*\"#; {after}")));
    assert!(imports(&format!("const L: &str = \"a\\\"//\"; {after}")));
    assert!(imports(&format!(
        "const C: char = '\"'; const D: &str = \"//\"; {after}"
    )));
    assert!(imports(&format!(
        "const C: char = '/'; const D: char = '\\''; {after}"
    )));
    // A lifetime is not a character literal: the apostrophe must not open
    // a literal that swallows the import.
    assert!(imports(&format!(
        "fn f<'a>(x: &'a str) -> &'a str {{ x }} {after}"
    )));
    assert!(imports(&format!(
        "struct S<'a>(&'a str); const L: &str = \"//\"; {after}"
    )));
    // A nested block comment closes only at its own end.
    assert!(imports(&format!("/* a /* b */ // c */ {after}")));
    assert!(!imports("/* a /* b */ use std::ops::Add; */ fn f() {}\n"));
    // A quoted `use` is text, not an import.
    assert!(!imports("const L: &str = \"use std::ops::Add;\";\n"));
    assert!(!imports("const L: &str = r#\"use std::ops::Add;\"#;\n"));
}

/// #10050: a `//` or `/*` inside a literal before `use std::ops::Add;`
/// must not make a bare `impl Add` read as the workspace's `Add`, on the
/// per-owner and the batch path alike.
#[test]
fn a_literal_before_a_foreign_import_does_not_hide_it_from_either_path() {
    let mut declaration = function("m");
    declaration.item.container = FunctionContainer::Trait {
        trait_name: "Add".to_string(),
    };
    let sources = [
        "const LABEL: &str = \"//\"; use std::ops::Add;\n",
        "const LABEL: &str = \"/*\"; use std::ops::Add;\n",
        "const LABEL: &str = r#\"//\"#;\nuse std::ops::Add;\n",
        "const LABEL: &[u8] = b\"//\"; use std::ops::Add;\n",
        "fn f<'a>(x: &'a str) -> &'a str { x }\nuse std::ops::Add;\n",
        "/* /* */ // */ use std::ops::Add;\n",
    ];
    for source in sources {
        let mut owner = function("add");
        owner.id = SymbolId("src/ops.rs::impl Add for Num::add".to_string());
        owner.file = PathBuf::from("src/ops.rs");
        owner.item.container = FunctionContainer::TraitImpl {
            trait_path: "Add".to_string(),
            self_ty: "Num".to_string(),
            impl_generics: None,
        };
        let index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/ops.rs"),
                FileFacts {
                    path: PathBuf::from("src/ops.rs"),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![declaration.clone(), owner.clone()],
            ..Default::default()
        });
        // The operator `+` runs `add` without spelling it.
        assert!(owner_may_be_reached_unseen(&owner, &index), "{source}");
        assert!(
            UnseenReachNames::build(&index).may_reach_unseen(&owner),
            "{source}"
        );
    }
}

/// #9169 review: dropping the trait allowance keeps the ordinary ones. A
/// workspace-trait impl method that source or a test names, or that
/// external docs may call, stays undecided; only a silent workspace has no
/// path. A name in a comment or string is not a trait declaration.
#[test]
fn a_workspace_trait_impl_method_keeps_the_name_and_external_docs_allowances() {
    let mut declared = function("process");
    declared.item.container = FunctionContainer::Trait {
        trait_name: "Step".to_string(),
    };
    let mut owner = function("process");
    owner.id = SymbolId("src/lib.rs::impl Step for Inc::process".to_string());
    owner.item.container = FunctionContainer::TraitImpl {
        trait_path: "Step".to_string(),
        self_ty: "Inc".to_string(),
        impl_generics: None,
    };
    let index_for = |source: &str, functions: Vec<FunctionSummary>| {
        RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/other.rs"),
                FileFacts {
                    path: PathBuf::from("src/other.rs"),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            functions,
            ..Default::default()
        })
    };
    let verdicts = |source: &str, functions: Vec<FunctionSummary>| {
        let index = index_for(source, functions);
        let single = owner_may_be_reached_unseen(&owner, &index);
        let pass = UnseenReachNames::build(&index).may_reach_unseen(&owner);
        assert_eq!(single, pass, "{source}");
        single
    };
    let both = || vec![declared.clone(), owner.clone()];
    // Silent workspace: no path.
    assert!(!verdicts("pub fn lonely() {}\n", both()));
    // A call that names the method (a test, or any source) keeps it undecided.
    assert!(verdicts("fn t() { Inc.process(1); }\n", both()));
    // External docs may call it.
    assert!(verdicts(
        "#![doc = include_str!(\"../README.md\")]\n",
        both()
    ));
    // The trait is declared only in a comment or string: no declaration, so
    // the owner is a foreign-trait impl and keeps the allowance.
    assert!(verdicts(
        "// trait Step\nconst S: &str = \"trait Step\";\n",
        vec![owner.clone()]
    ));
}

/// #13080: a mention that cannot denote a module-level free function (a
/// receiver or `Type::`-qualified spelling, prose in a string) is no
/// unseen caller of one, while every spelling that can still is.
#[test]
fn only_free_function_capable_namings_keep_a_free_owner_unseen_reachable() {
    let verdict = |source: &str, free: bool| {
        let mut owner = function("kb");
        owner.item.has_body = true;
        owner.item.container = if free {
            FunctionContainer::Free
        } else {
            FunctionContainer::Unknown
        };
        let start = source.find("fn kb").unwrap_or(0);
        let end = start + source[start..].find('}').map_or(0, |close| close + 1);
        owner.body = source[start..end].into();
        let index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![owner.clone()],
            ..Default::default()
        });
        let single = owner_may_be_reached_unseen(&owner, &index);
        let batch = UnseenReachNames::build(&index).may_reach_unseen(&owner);
        assert_eq!(single, batch, "{source}");
        single
    };
    let free = "pub fn kb(n: u64) -> u64 { n * 1000 }\n";
    // Negatives: only `Type::kb`, a receiver call and string prose.
    assert!(!verdict(free, true));
    assert!(!verdict(
        &format!("{free}fn t() {{ assert_eq!(ByteSize::kb(4), ByteSize(4000)); }}\n"),
        true
    ));
    assert!(!verdict(&format!("{free}fn t(x: X) {{ x.kb(); }}\n"), true));
    assert!(!verdict(
        &format!("{free}//! assert_eq!(\"4.1 kb\", s);\nconst S: &str = \"4.1 kb\";\n"),
        true
    ));
    // Controls differing in one respect: each spelling that can name the
    // free function keeps it possibly reached unseen.
    assert!(verdict(&format!("{free}fn t() {{ kb(4); }}\n"), true));
    assert!(verdict(
        &format!("{free}fn t() {{ bytesize::kb(4); }}\n"),
        true
    ));
    assert!(verdict(
        &format!("{free}fn t() {{ [1u64].map(kb); }}\n"),
        true
    ));
    assert!(verdict(&format!("{free}use bytesize::kb as k;\n"), true));
    assert!(verdict(
        &format!("{free}//! ```\n//! let n = bytesize::kb(4u64);\n//! ```\n"),
        true
    ));
    // Review findings: a function named by string path (serde attributes)
    // and a doctest alias still count; quoted prose does not.
    assert!(verdict(
        &format!("{free}#[derive(D)] struct S {{ #[serde(default = \"kb\")] a: u64 }}\n"),
        true
    ));
    assert!(verdict(
        &format!("{free}#[serde(default = \"defaults::kb\")]\nstruct S;\n"),
        true
    ));
    assert!(verdict(
        &format!(
            "{free}/// ```\n/// use bytesize::kb as k;\n/// assert_eq!(k(4), 4000);\n/// ```\n"
        ),
        true
    ));
    // A quoted unit label in a call argument is not a path reference.
    assert!(!verdict(
        &format!("{free}fn t() {{ assert_eq!(\"kb\", \"kb\"); }}\n"),
        true
    ));
    // A whole-string path handed to a macro may dispatch by name.
    assert!(verdict(
        &format!("{free}fn t() {{ twice!(\"kb\"); }}\n"),
        true
    ));
    // The same `Type::kb` mention keeps a non-free (or unestablished) owner
    // undecided: the rule is withheld unless the owner is a free function.
    assert!(verdict(
        &format!("{free}fn t() {{ assert_eq!(ByteSize::kb(4), ByteSize(4000)); }}\n"),
        false
    ));
}

/// #19141: a comment line rustdoc never compiles is no unseen caller of a
/// free function, and a primitive-type spelling in a type position is not a
/// naming of a free function with that name. Every shape that can run or
/// name the function keeps reach undecided.
#[test]
fn inert_comment_lines_and_type_positions_are_not_unseen_callers_of_a_free_fn() {
    let verdict = |name: &str, source: &str| {
        let mut owner = function(name);
        owner.item.has_body = true;
        owner.item.container = FunctionContainer::Free;
        let start = source.find(&format!("fn {name}")).unwrap_or(0);
        let end = start + source[start..].find('}').map_or(0, |close| close + 1);
        owner.body = source[start..end].into();
        let index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![owner.clone()],
            ..Default::default()
        });
        let single = owner_may_be_reached_unseen(&owner, &index);
        let batch = UnseenReachNames::build(&index).may_reach_unseen(&owner);
        assert_eq!(single, batch, "{source}");
        single
    };
    let kb = "pub fn kb(n: u64) -> u64 { n * 1000 }\n";
    let inert = [
        "// See the comment in kb() for more details.\n",
        "    // kb(4) is the old spelling\n",
        "//// kb(4)\n",
        "/*\n// kb(4) inside a block comment\n*/\n",
        "/** ```\n// kb(4);\nlet n = 4;\n``` */\n",
        "/// Function `kb()` is a little simpler.\n",
        "//! Prefer [`kb()`] over this.\n",
        "/// > Quoted: `kb()`.\n",
        "/// Intro.\n///\n/// - `kb()` in a list\n",
        "/// See `crate::kb()` and [`self::kb`]: both are spans.\n",
        // A backtick is not a Rust token, so the span is inert wherever the
        // doc line sits: after a fence, inside one, indented.
        "/// ```\n/// let n = 4;\n/// ```\n/// After the block, `kb()` is prose.\n",
        "/// ```\n/// // old spelling: `kb()`\n/// let n = 4;\n/// ```\n",
        "///     `kb()`\n",
    ];
    for comment in inert {
        assert!(!verdict("kb", &format!("{kb}{comment}")), "{comment}");
    }
    let may_run = [
        // A fenced or indented doc block is a doctest.
        "/// ```\n/// assert_eq!(kb(4), 4000);\n/// ```\n",
        "//! ```rust\n//! kb(4);\n",
        "///     kb(4);\n",
        "///\tkb(4);\n",
        "///  \tkb(4);\n",
        // Fenced calls in every dress: tilde and long fences, a fence in
        // a blockquote or a list item, and a doc block that a plain
        // comment, an attribute or a blank line interrupts.
        "/// ~~~\n/// kb(4);\n/// ~~~\n/// `kb()`\n",
        "/// ````\n/// ```\n/// kb(4);\n",
        "/// > ```\n/// > kb(4);\n/// > ```\n",
        "/// - ```\n///   kb(4);\n///   ```\n",
        "/// ```\n// note\n/// kb(4);\n/// ```\n",
        "/// ```\n#[inline]\n/// kb(4);\n/// ```\n",
        "/// ```\n\n/// kb(4);\n/// ```\n",
        "#[doc = \"```\"]\n/// kb(4);\n",
        "#[cfg_attr(all(), doc = \"```\")]\n/// kb(4);\n/// ```\n",
        "/// ```\n#[cfg_attr(\n    feature = \"x\",\n    doc = \"hi\"\n)]\n/// kb(4);\n/// ```\n",
        "/** ```\n */\n/// kb(4);\n/// ```\n",
        "/// ```\n#[cfg_attr(\n    docsrs,\n    doc(cfg(feature = \"std\"))\n)] // only std\n/// kb(4);\n/// ```\n",
        "/** ```\n */ // x\n/// kb(4);\n/// ```\n",
        "pub fn a() {} /// ```\n/// kb(4);\n/// ```\n",
        "pub const X: u8 = 1; /// ~~~\n/// kb(4);\n/// ~~~\n",
        "pub mod m { //! ```\n//! kb(4);\n//! ```\n}\n",
        // A doc-line mention with no backtick before it keeps the naming,
        // prose or not: the doc block around it is not read. So do a
        // double backtick and a span that does not open at the path.
        "/// See kb() for details.\n",
        "//! Prefer kb() over this.\n",
        "/// Use ``kb()`` here.\n",
        "/// `let n = kb();`\n",
        // Doctests the earlier block scan missed (#19141 review): an
        // indented block under a quote or list marker, outer docs joined
        // to inner ones, a fence spelled by escapes or fed by a macro.
        "/// >     use c::*; kb(4);\n",
        "/// -     kb(4);\n",
        "/// 1.     use c::*; kb(4);\n",
        "/// ```\n/// use c::*;\npub mod m {\n    //! kb(4);\n    //! ```\n}\n",
        "#[doc = \"\\x60\\x60\\x60\"]\n/// kb(4);\n",
        "macro_rules! mk { ($doc:expr) => {\n #[doc = $doc]\n /// kb(4);\n pub fn d() {}\n }; }\n",
        // A `//`-leading line that closes a block comment is code.
        "fn t() { /* a\n// */ kb(4); }\n",
        // So is one inside a block doc comment or a doc string, where it is
        // doctest text: a block comment or a string of the doctest ends on
        // it, or a `\` continuation glues its `//` to a `*`.
        "/** ```\nuse c::*;\n/* c\n// */ kb(4);\n``` */\n",
        "/*! ```\n/* /* c */\n// */ c::kb(4);\n``` */\n",
        "/** ```\nlet _u = \"a\n// b\"; kb(4);\n``` */\n",
        "#[doc = \"```\\nlet y = 6 /* *\\\n// kb(4);\\n```\"]\n",
        "#[doc = \"```\n/* c\n// \\x2a/ kb(4);\n```\"]\n",
        // A trailing comment, a block comment and a one-line string are
        // left as they were.
        "fn t() {} // kb(4)\n",
        "/* kb(4) */\n",
        "/*\n * kb(4)\n */\n",
        "const S: &str = \"// kb(4)\";\n",
    ];
    for source in may_run {
        assert!(verdict("kb", &format!("{kb}{source}")), "{source}");
    }

    let f32_fn = "pub fn f32() -> f32 { with_rng(|r| r.f32()) }\n";
    let type_positions = [
        "",
        "pub fn g(x: f32) -> f32 { x as f32 }\n",
        "const SCALE: f32 = 1.0;\nstruct S { b: Vec<f32>, m: Map<u8, f32> }\n",
        "fn t(r: R) { let x: f32 = r.f32(); let y = <f32>::from(1u8); let z = f32::MAX; let w: f32; }\n",
        "/// Returns an `f32`, or panics.\n",
    ];
    for source in type_positions {
        assert!(!verdict("f32", &format!("{f32_fn}{source}")), "{source}");
    }
    // Every position an expression, an import or a string path can take,
    // and every ambiguous one, keeps the naming.
    let other_positions = [
        "fn t() { let x = f32(); }\n",
        "fn t() { let x = fastrand::f32(); }\n",
        "fn t() { let x = f32::<u8>(); }\n",
        // A call after `<`, `<<`, `as` or `:` is still a call.
        "fn t(x: f32) -> bool { x < f32() }\n",
        "fn t() { assert!(0.5<f32()); }\n",
        "fn t() -> u64 { 1u64 << f32() }\n",
        "fn t(a: usize) -> bool { a < f32 /* c */ () as usize }\n",
        "fn t(a: usize) -> bool { a < f32 // c\n () as usize }\n",
        "fn t() { f32 :: /* c */ <u8>(); }\n",
        "fn t() { f32::<u8> /* c */ (); }\n",
        "fn t() { f32::<u8>\n// c\n(); }\n",
        "fn t() { f32::<u8 /* > */>(); }\n",
        "fn t() { f32::<{ 1 > 0 }>(); }\n",
        "fn t() -> bool { 1 < f32::<{ 1 > 0 }>() }\n",
        "fn t() { f32::<{ '>' == '>' }>(); }\n",
        "fn t() { g( // ->\n f32 ); }\n",
        "fn t() { g( // x :\n f32 ); }\n",
        "fn t() { g( // as\n f32 ); }\n",
        "macro_rules! m { ($x:expr) => { $x < f32() }; }\n",
        "fn t() { let s = S { cb: f32() }; g(s); }\n",
        "fn t() { let v = (0..4).map(|_| 0).map(f32); }\n",
        "fn t() { apply(1, f32); }\n",
        "use fastrand::{f32, f64};\n",
        "use fastrand::f32 as random;\n",
        "use scratch::{f32 as g};\n",
        "fn t() { let make = f32; make(); }\n",
        "fn t() { let f = [f32, f32]; }\n",
        "fn t() { let v = vec![f32]; }\n",
        "fn t(c: u8) { let f = match c { 0 => f32, _ => f32 }; }\n",
        "fn t() { let s = S { cb: f32 }; }\n",
        "fn t() -> F { return f32; }\n",
        "fn t() { ap(&f32); }\n",
        "fn t() { let c = || f32; }\n",
        "fn t() { let p = f32 as F; }\n",
        "#[derive(D)] struct S { #[serde(default = \"f32\")] a: u64 }\n",
        // Ambiguous with a struct literal field or an array of the function.
        "fn g(a: f32, b: u8) {}\n",
        "struct S { a: [f32; 2] }\n",
        "fn g(a: &f32) {}\n",
        // Doc prose without the backtick is not told from a doctest.
        "/// Returns an f32, or panics.\n",
    ];
    for source in other_positions {
        assert!(verdict("f32", &format!("{f32_fn}{source}")), "{source}");
    }
    // The type-position rule is for primitive spellings only: any other free
    // function keeps every bare mention.
    assert!(verdict("kb", &format!("{kb}fn t(x: kb) {{}}\n")));

    // #20012: the look-back for a `//` on the name's line stops at
    // `LINE_COMMENT_LOOKBACK` bytes. A type position on a long line inside
    // that window still drops the naming; one further along a single longer
    // line keeps it, as a comment would.
    let padded = |zeros: usize| {
        format!(
            "{f32_fn}const A: [u8; {zeros}] = [{}]; pub fn g() -> f32 {{ 1.0 }}\n",
            "0,".repeat(zeros)
        )
    };
    assert!(!verdict("f32", &padded(300)));
    assert!(verdict("f32", &padded(600)));
}

/// #10160: a name inside the owner's own body is no unseen caller (the body
/// cannot run before the owner is entered, and the entry spells the name
/// elsewhere); every naming outside that body still keeps reach undecided.
#[test]
fn a_name_inside_the_owners_own_body_is_not_an_unseen_caller() {
    let own = "pub fn get(&self) -> u32 { self.inner.get() }";
    let verdicts = |source: &str, parser_backed: bool| {
        // The owner's body is the `fn get` item, up to its closing brace.
        let start = source.find("fn get").unwrap_or(0);
        let end = start + source[start..].find('}').map_or(0, |close| close + 1);
        let mut owner = function("get");
        owner.body = source[start..end].into();
        owner.item.has_body = parser_backed;
        let index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![owner.clone()],
            ..Default::default()
        });
        let single = owner_may_be_reached_unseen(&owner, &index);
        let batch = UnseenReachNames::build(&index).may_reach_unseen(&owner);
        assert_eq!(single, batch, "{source}");
        single
    };
    // Discriminating negative: the field call `Cell::get` and a plain
    // recursion are the only namings, both inside the owner's body.
    assert!(!verdicts(&format!("impl W {{ {own} }}\n"), true));
    assert!(!verdicts(
        "impl W { pub fn get(&self) -> u32 { self.get() } }\n",
        true
    ));
    // Positive controls, each differing from the negative in one respect.
    // A caller elsewhere names it.
    assert!(verdicts(
        &format!("impl W {{ {own} fn peek(&self) -> u32 {{ self.get() }} }}\n"),
        true
    ));
    assert!(verdicts(
        &format!("impl W {{ {own} }}\nfn t(w: W) {{ W::get(&w); }}\n"),
        true
    ));
    // A same-named call on another receiver elsewhere is not told apart
    // from a call of the owner (fail closed).
    assert!(verdicts(
        &format!("impl W {{ {own} }}\nfn other(c: Cell<u32>) {{ c.get(); }}\n"),
        true
    ));
    // Two impls with the same method name in one file: `B::get`'s body names
    // `get` outside `A::get`'s body, so `A::get` keeps the allowance. With
    // only `A::get` present (the first negative) it stays withdrawn.
    assert!(verdicts(
        "impl A { fn get(&self) -> u32 { self.inner.get() } }\nimpl B { fn get(&self) -> u32 { a.get() } }\n",
        true
    ));
    // External docs may call it.
    assert!(verdicts(
        &format!("#![doc = include_str!(\"../README.md\")]\nimpl W {{ {own} }}\n"),
        true
    ));
    // Without parser facts the body is not trusted, so the allowance stays.
    assert!(verdicts(&format!("impl W {{ {own} }}\n"), false));
}

/// #21271: a comment that cannot run names no caller of a method either. The
/// new method's own docs often name the method they mirror
/// (``/// Analogous to [`slice::nth`].``).
#[test]
fn a_doc_link_or_line_comment_is_not_an_unseen_caller_of_a_method() {
    let own = "pub fn nth(&self) -> u32 { self.0 }";
    let verdict = |rest: &str| {
        let source = format!("impl W {{ {own} }}\n{rest}");
        let mut owner = function("nth");
        owner.body = own.into();
        owner.item.has_body = true;
        let index = RustIndex::from_owned(OwnedRustIndex {
            files: BTreeMap::from([(
                PathBuf::from("src/lib.rs"),
                FileFacts {
                    path: PathBuf::from("src/lib.rs"),
                    source: source.as_str().into(),
                    ..FileFacts::default()
                },
            )]),
            functions: vec![owner.clone()],
            ..Default::default()
        });
        let single = owner_may_be_reached_unseen(&owner, &index);
        let batch = UnseenReachNames::build(&index).may_reach_unseen(&owner);
        assert_eq!(single, batch, "{source}");
        single
    };
    for inert in [
        "",
        "/// Analogous to [`slice::nth`].\n",
        "/// Like `W::nth()`, but sorted.\n",
        "// w.nth() used to be here\n",
    ] {
        assert!(!verdict(inert), "{inert}");
    }
    for may_run in [
        // A doctest, and prose that is not told from one.
        "/// ```\n/// w.nth();\n/// ```\n",
        "/// See nth for details.\n",
        // Code that names it, and a comment that trails code.
        "fn g(w: W) { w.nth(); }\n",
        "fn g(w: W) { w.map(W::nth); }\n",
        "m! { w.nth() }\n",
        "fn g() {} // w.nth()\n",
        "/* a\n// */ fn g(w: W) { w.nth(); }\n",
    ] {
        assert!(verdict(may_run), "{may_run}");
    }
}

/// #23384: the names of one line share what is read of that line, so each is
/// judged by what stands before it.
#[test]
fn each_name_of_a_line_is_read_at_its_own_place() {
    for (source, names) in [
        ("// a(); b(); */ c(); d();\n", vec!["c", "d"]),
        ("// a(); \" b(); c();\n// d();\n", vec!["b", "c"]),
        ("// a(); \\\n// b();\n// c();\n", vec!["b"]),
        ("/// `a()` b() `c()`\n", vec!["b"]),
        (
            "x![\"a\", vec!(\"b\", twice!(\"c\"), \"d\")];\n\"e\"\n",
            vec!["x", "a", "vec", "twice", "c", "d"],
        ),
    ] {
        let read: Vec<&str> = free_function_namings(source).collect();
        assert_eq!(read, names, "{source}");
    }
}

/// #23384: reading the line again for each name took minutes here.
#[test]
fn a_line_of_many_names_is_read_once() {
    let many = 100_000;
    let comment = format!("// {}\n", "ab, ".repeat(many));
    assert_eq!(free_function_namings(&comment).count(), 0);
    let table = format!("twice![{}];\n", "\"ab\", ".repeat(many));
    assert_eq!(count_identifier_outside_fn_definition(&table, "ab"), many);
    let named = free_function_namings(&table).filter(|name| *name == "ab");
    assert_eq!(named.count(), many);
}

#[test]
fn includes_external_docs_many_answers_like_the_single_form() {
    let sources = [
        "pub fn plain() {}",
        "#![doc = include_str!(\"README.md\")]\npub fn a() {}",
        "/// docs! mention the words without an attribute\nfn b() {}",
        "#![doc = \"literal\"] fn c() { assert!(true) }",
        "fn broken( { doc !",
        "#![doc = include_str!(\"README.md\")]\npub fn a() {}",
    ];
    let expected: Vec<bool> = sources
        .iter()
        .map(|source| includes_external_docs(source))
        .collect();
    assert_eq!(expected, vec![false, true, false, false, true, true]);
    let unknown: Vec<(&str, bool)> = sources.iter().map(|source| (*source, false)).collect();
    let _ = take_external_docs_parse_count();
    assert_eq!(includes_external_docs_many(&unknown), expected);
    assert_eq!(
        take_external_docs_parse_count(),
        5,
        "without a scope every source that passes the text gate parses"
    );
    let _scope = crate::analysis::syntax::run_memo::enter();
    assert_eq!(includes_external_docs_many(&unknown), expected);
    assert_eq!(
        take_external_docs_parse_count(),
        4,
        "inside a scope a repeated text parses once"
    );
    assert_eq!(includes_external_docs_many(&unknown), expected);
    assert_eq!(
        take_external_docs_parse_count(),
        0,
        "a second batch is served from the scope"
    );
    assert!(includes_external_docs(sources[1]));
    assert_eq!(
        take_external_docs_parse_count(),
        0,
        "the single form hits too"
    );
}

#[test]
fn a_clean_source_without_a_doc_assignment_skips_the_parse() {
    let _ = take_external_docs_parse_count();
    // `doc` and `!` appear, but no `doc` is followed by `=`.
    let plain = "/// docs! mention\nfn a() { assert!(true); }\nfn doc() {}\n";
    assert!(!includes_external_docs_with(plain, true));
    assert_eq!(take_external_docs_parse_count(), 0, "clean: gated out");
    assert!(!includes_external_docs_with(plain, false));
    assert_eq!(take_external_docs_parse_count(), 1, "unknown: parsed");
    // Whitespace, newlines and comments may sit between `doc` and `=`.
    for source in [
        "#![doc=include_str!(\"R.md\")]",
        "#![doc\n  = include_str!(\"R.md\")]",
        "#![doc /* why */ = include_str!(\"R.md\")]",
        "#![cfg_attr(all(), doc = include_str!(\"R.md\"))]",
    ] {
        let _ = take_external_docs_parse_count();
        assert!(includes_external_docs_with(source, true), "{source}");
        assert_eq!(take_external_docs_parse_count(), 1, "{source}");
    }
    // Rust's lexer skips the left-to-right and right-to-left marks too.
    for mark in ["\u{200E}", "\u{200F}"] {
        let source = format!("#![doc{mark}= concat!(\"a\")] fn f() {{}}");
        assert!(
            crate::analysis::syntax::parse_clean_source_file(&source).is_some(),
            "{mark:?}"
        );
        assert!(includes_external_docs_with(&source, true), "{mark:?}");
    }
    // The batch form applies the flag per source, and keeps its answers
    // aligned with the sources it did not parse.
    let batch = [
        (plain, true),
        ("#![doc = include_str!(\"R.md\")]", true),
        (plain, false),
        ("fn broken( { doc !", false),
    ];
    let _ = take_external_docs_parse_count();
    assert_eq!(
        includes_external_docs_many(&batch),
        vec![false, true, false, true]
    );
    assert_eq!(take_external_docs_parse_count(), 3);
    // An unparseable source is never gated out by the clean test: it
    // answers `true` when it cannot be parsed.
    assert!(includes_external_docs_with("fn broken( { doc !", false));
}

#[test]
fn included_doc_files_count_as_unseen_callers() {
    for (source, expected) in [
        (
            "#![doc = include_str!(\"../README.md\")]\npub fn a() {}",
            true,
        ),
        ("#[doc = include_str!(\"x.md\")] fn a() {}", true),
        ("#![doc =\n include_str ! (\"x.md\")\n]\nfn a() {}", true),
        (
            "#![doc = concat!(\"mean_\", \"latency(&[])\")] fn a() {}",
            true,
        ),
        ("#![doc = env!(\"DOCS\")] fn a() {}", true),
        (
            "const T: &str = include_str!(\"t.txt\");\n#[doc = \"x\"] fn a() {}",
            false,
        ),
        (
            "#[doc = \"x\"] const T: &str = include_str!(\"t.txt\");",
            false,
        ),
        (
            "#[doc = \"include_str! is described here\"] fn a() {}",
            false,
        ),
    ] {
        assert!(
            crate::analysis::syntax::parse_clean_source_file(source).is_some(),
            "{source}"
        );
        assert_eq!(includes_external_docs(source), expected, "{source}");
    }
    let malformed = "const T: &str = include_str!(\"t.txt\");\n#[doc = \"x\"]";
    assert!(crate::analysis::syntax::parse_clean_source_file(malformed).is_none());
    assert!(includes_external_docs(malformed));
}

#[test]
fn trait_impl_methods_are_recognized_from_the_owner_id() {
    let mut owner = function("fmt");
    owner.id = SymbolId("src/lib.rs::impl Display for Money::fmt".to_string());
    assert!(is_trait_impl_method(&owner));
    owner.id = SymbolId("src/lib.rs::impl Money::fmt".to_string());
    assert!(!is_trait_impl_method(&owner));
    owner.id = SymbolId("src/lib.rs::fmt".to_string());
    assert!(!is_trait_impl_method(&owner));
}

#[test]
fn opaque_macro_detection_ignores_assertion_macros_and_operators() {
    assert!(!invokes_opaque_macro(
        "assert_eq!(tax_bps(\"EU\"), 2000); assert!(a != b); let v = vec![1];"
    ));
    assert!(!invokes_opaque_macro("assert!(!flag);"));
    assert!(invokes_opaque_macro("assert_eq!(case!(1), 2);"));
    assert!(invokes_opaque_macro("proptest! { }"));
    assert!(invokes_opaque_macro("check_all![1, 2];"));
    // A multi-byte character before the name must not split a slice.
    assert!(!invokes_opaque_macro("x→assert!(ok);"));
    assert!(invokes_opaque_macro("x→case!(1);"));
}

#[test]
fn a_literal_builtin_macro_is_transparent_only_while_the_workspace_does_not_rebind_it() {
    // #20861: `cfg!` and its siblings expand to a literal, so a proximity
    // test that only uses them cannot call the owner unseen.
    let none = |_: &str| false;
    for body in [
        "let limit = if cfg!(miri) { 40 } else { 280 };",
        "let at = (line!(), column!(), file!(), module_path!());",
        "let v = option_env!(\"X\"); let b = include_bytes!(\"a.bin\");",
        "assert_eq!(used(1), 2); let v = vec![cfg!(unix)];",
    ] {
        assert!(!invokes_unestablished_macro(body, &none), "{body}");
        // The unguarded list still treats every new name as opaque.
        if !body.starts_with("assert_eq!") {
            assert!(invokes_opaque_macro(body), "{body}");
        }
    }
    // A rebinding withholds that built-in only.
    let cfg_rebound = |name: &str| name == "cfg";
    assert!(invokes_unestablished_macro(
        "let b = cfg!(big);",
        &cfg_rebound
    ));
    assert!(!invokes_unestablished_macro(
        "let l = line!();",
        &cfg_rebound
    ));
    // The older list keeps its unguarded reading, as `invokes_opaque_macro`.
    let every = |_: &str| true;
    assert!(!invokes_unestablished_macro(
        "dbg!(x); format!(\"{x}\");",
        &every
    ));
    // A path-qualified call may name a user macro under the built-in's name.
    assert!(invokes_unestablished_macro("let b = my::cfg!(big);", &none));
    assert!(invokes_unestablished_macro(
        "let b = crate :: line!();",
        &none
    ));
    // Any other macro stays opaque.
    assert!(invokes_unestablished_macro("let b = cfg_if!(x);", &none));
    assert!(invokes_unestablished_macro("proptest! { }", &none));
}

#[test]
fn a_literal_builtin_name_is_read_from_lexed_tokens_not_from_the_bytes_before_its_bang() {
    // #20997 review: each spelling compiles, names another macro or a path,
    // and must keep reach undecided as on main.
    let none = |_: &str| false;
    for body in [
        "let b = dep::r#cfg!(big);",
        "let b = r#cfg!(big);",
        "let b = dep:: /* c */ cfg!(big);",
        "let b = dep:: // c\n cfg!(big);",
        "let b = dep::\u{200e}cfg!(big);",
        "let b = \u{e9}cfg!(big);",
        "let b = a\u{b7}cfg!(big);",
        "let b = e\u{301}cfg!(big);",
        "let b = x\u{203f}line!();",
        "let b = cfg!(big); other !(x);",
        "assert!(dep::cfg!(big));",
        // A comment hides these paths from the text scan, and the parser
        // leaves `::` as two `:` tokens inside a macro's arguments (#21613).
        "assert!(dep:: /* c */ cfg!(big));",
        "assert!(at(C { on: :: dep:: /* c */ cfg!(big) }));",
        "let c = C { on: dep:: /* c */ cfg!(big) };",
    ] {
        assert!(invokes_unestablished_macro(body, &none), "{body:?}");
    }
    // Bare built-ins, also inside another macro's arguments, stay transparent.
    for body in [
        "assert!(cfg!(test));",
        "let at = (line!(), /* c */ column!());",
        "let v = vec![file!(), module_path!()]; let s = \"r#cfg!(x)\";",
        // A field value or a comparison names no path (#21613).
        "let c = C { on: cfg!(unix) };",
        "assert!(at(C { on: cfg!(unix) }));",
        "assert!(x > line!());",
        "let after = x > line!();",
    ] {
        assert!(!invokes_unestablished_macro(body, &none), "{body}");
    }
}

#[test]
fn given_a_proximity_test_using_cfg_when_reading_reach_then_a_rebound_cfg_keeps_reach_weak() {
    // #20861: with no rebinding, a `cfg!` neighbour no longer keeps an
    // uncalled owner's reach undecided; a workspace `macro_rules! cfg` may
    // expand to the owner's call (`paste!(v.[<is_ $p>]())`), so it does.
    let owner = function("is_big");
    let mut neighbour = test("t");
    neighbour.body = String::from("let limit = if cfg!(miri) { 40 } else { 280 };").into();
    let related = vec![(&neighbour, RelationReason::SameTestFile)];
    let read = |rebound: &dyn Fn(&str) -> bool| {
        reach_evidence_reading_macros(
            &related,
            Some(&owner),
            None,
            ProximityMacros(rebound, None),
            || false,
        )
        .state
    };
    assert_eq!(read(&|_| false), StageState::No);
    assert_eq!(read(&|name| name == "cfg"), StageState::Weak);
}

#[test]
fn a_workspace_macro_rules_named_like_a_literal_builtin_is_a_rebinding() -> Result<(), String> {
    let shadowed = parsed_index(&[(
        "tests/t.rs",
        "macro_rules! cfg { ($p:ident) => { paste::paste! { crate::[<is_ $p>](100) } }; }\n#[test]\nfn t() { assert!(cfg!(big)); }\n",
    )])?;
    assert!(super::super::macro_names_rebound(&shadowed, &["cfg"]));
    let plain = parsed_index(&[(
        "tests/t.rs",
        "#[test]\nfn t() { let limit = if cfg!(miri) { 40 } else { 280 }; assert_eq!(limit, 280); }\n",
    )])?;
    assert!(!super::super::macro_names_rebound(&plain, &["cfg"]));
    Ok(())
}

#[test]
fn given_one_calling_test_among_proximity_relations_when_building_reach_evidence_then_reach_is_yes()
{
    let owner = function("discount");
    let neighbour = test("tags_nonempty");
    let caller = test("discount_applies_at_100");
    let related = vec![
        (&neighbour, RelationReason::SameTestFile),
        (&caller, RelationReason::DirectOwnerCall),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::Yes);
}

// #3714 round-2 review (devin hDRL2): callee-only relations must not
// claim owner reach in the summary. #7003: the state must agree with
// that summary — `Weak`/`Low`, never `Yes`.
#[test]
fn given_callee_only_relations_when_building_reach_evidence_then_summary_names_callee_affinity() {
    let owner = function("parse_summary");
    let first = test("observes_callee_outcome");
    let second = test("other_callee_probe");
    let related = vec![
        (&first, RelationReason::SeamCalleeCall),
        (&second, RelationReason::SeamCalleeCall),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::Weak);
    assert_eq!(evidence.confidence, Confidence::Low);
    assert_eq!(
        evidence.summary,
        "Related tests exercise the wrapper seam's converted callee (the changed owner is not invoked by them): observes_callee_outcome, other_callee_probe"
    );
}

#[test]
fn given_mixed_reaching_and_proximity_relations_when_building_reach_evidence_then_only_reaching_tests_are_named()
 {
    let owner = function("discount");
    let reaching = test("d");
    let neighbour = test("t");
    let related = vec![
        (&reaching, RelationReason::DirectOwnerCall),
        (&neighbour, RelationReason::SameTestFile),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Related tests appear to reach discount: d"
    );
}

// #3714 round-2 review (devin hDRL2): mixed relations keep the
// established owner-reach phrasing for the owner-anchored tests.
#[test]
fn given_mixed_relations_when_building_reach_evidence_then_owner_reach_is_named() {
    let owner = function("parse_summary");
    let callee_only = test("observes_callee_outcome");
    let anchored = test("parse_summary_fails_closed");
    let related = vec![
        (&callee_only, RelationReason::SeamCalleeCall),
        (&anchored, RelationReason::DirectOwnerCall),
    ];

    let evidence = reach_evidence(&related, Some(&owner), || false);

    // #7003 negative: one owner-anchored relation still reports `Yes`.
    assert_eq!(evidence.state, StageState::Yes);
    assert_eq!(
        evidence.summary,
        "Related tests appear to reach parse_summary: parse_summary_fails_closed"
    );
}

// #5335 review (coderabbitai, devin): a relation that only names the
// owner — in the test's name, an import path, or a fixture-shaped
// helper call — is a suggested location, not owner reach. The reach
// question falls to the unseen-path check, so an uncalled owner stays
// `No` instead of inheriting a sibling's oracle.
#[test]
fn given_only_name_import_or_fixture_affinity_when_building_reach_evidence_then_reach_is_not_yes() {
    let owner = function("discounted_total");
    let named = test("discounted_total_smoke");
    let imported = test("imports_pricing_api");
    let fixtured = test("pricing_fixture_roundtrip");
    for (name, reason) in [
        ("owner_named_test", RelationReason::OwnerNamedTest),
        ("import_path_affinity", RelationReason::ImportPathAffinity),
        (
            "fixture_owner_affinity",
            RelationReason::FixtureOwnerAffinity,
        ),
    ] {
        assert!(
            !relation_establishes_reach(reason, true),
            "{name} must not establish reach for a function owner"
        );
        let evidence = reach_evidence(&[(&named, reason)], Some(&owner), || false);
        assert_eq!(evidence.state, StageState::No, "{name}");
        // A caller that names the owner somewhere unseen keeps it weak.
        let evidence = reach_evidence(&[(&imported, reason)], Some(&owner), || true);
        assert_eq!(evidence.state, StageState::Weak, "{name}");
        assert_eq!(
            reach_evidence(&[(&fixtured, reason)], Some(&owner), || false).state,
            StageState::No,
            "{name}"
        );
    }
}

#[test]
fn unicode_owner_names_are_whole_identifiers_in_the_unseen_scan() {
    // `café` called from a helper: the scan must see the whole name, so
    // a proximity-only seam over `café` stays weak instead of claiming
    // a confirmed gap (#5335 review, devin).
    let source = "fn café() -> u32 { 2 } fn helper() { café(); }";
    assert!(names_identifier_outside_fn_definition(source, "café"));
    assert!(!names_identifier_outside_fn_definition(
        "fn café() -> u32 { 2 }",
        "café"
    ));
    let identifiers: Vec<&str> =
        identifiers_outside_fn_definition("let café_count = café(1);").collect();
    assert_eq!(identifiers, vec!["let", "café_count", "café", "1"]);
}

#[test]
fn relation_establishes_reach_admits_only_owner_execution_paths() {
    for reaching in [
        RelationReason::DirectOwnerCall,
        RelationReason::HelperOwnerCall,
        RelationReason::ReExportChainFollowed,
        RelationReason::AssertionTargetAffinity,
    ] {
        assert!(
            relation_establishes_reach(reaching, false),
            "{reaching:?} reaches a module-level owner"
        );
    }
    for not_reaching in [
        RelationReason::AssertionTargetAffinity,
        RelationReason::SameTestFile,
        RelationReason::SameModule,
        RelationReason::OwnerNamedTest,
        RelationReason::ImportPathAffinity,
        RelationReason::FixtureOwnerAffinity,
        RelationReason::WeakTokenSubstring,
        RelationReason::SeamCalleeCall,
    ] {
        assert!(
            !relation_establishes_reach(not_reaching, true),
            "{not_reaching:?} must not reach a function owner"
        );
    }
    // Proximity and callee-only relations never reach a module-level
    // owner either: no function body runs.
    for not_reaching in [
        RelationReason::SameTestFile,
        RelationReason::SameModule,
        RelationReason::OwnerNamedTest,
        RelationReason::ImportPathAffinity,
        RelationReason::FixtureOwnerAffinity,
        RelationReason::WeakTokenSubstring,
        RelationReason::SeamCalleeCall,
    ] {
        assert!(
            !relation_establishes_reach(not_reaching, false),
            "{not_reaching:?} must not reach a module-level owner"
        );
    }
}

fn unreferenced_fixture(source: &str, owner: &FunctionSummary, lexical: bool) -> bool {
    let index = RustIndex::from_owned(OwnedRustIndex {
        files: BTreeMap::from([(
            PathBuf::from("src/lib.rs"),
            FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: source.into(),
                used_lexical_fallback: lexical,
                ..FileFacts::default()
            },
        )]),
        functions: vec![owner.clone()],
        ..Default::default()
    });
    owner_unreferenced_in_workspace(owner, &index)
}

#[test]
fn unreferenced_marker_admits_only_a_parsed_unnamed_plain_owner() {
    let lone =
        "pub fn as_eb(x: u64) -> u64 {\n    x / 8\n}\n#[test]\nfn other() { assert_eq!(1, 1); }\n";
    let owner = function("as_eb");
    assert!(
        unreferenced_fixture(lone, &owner, false),
        "plain unnamed owner"
    );
    assert!(
        !unreferenced_fixture(lone, &owner, true),
        "lexical fallback has no attributes"
    );

    // A qualified call the naming scan may not count still names it.
    let qualified = format!("{lone}fn caller() -> u64 {{ Self::as_eb(1) }}\n");
    assert!(
        !unreferenced_fixture(&qualified, &owner, false),
        "Self::as_eb"
    );

    // Inert attributes and doc comments keep the marker.
    let mut inline = owner.clone();
    inline.attrs = vec!["#[inline(always)]".into(), "/// Returns exabytes.".into()].into();
    assert!(unreferenced_fixture(lone, &inline, false), "inline + doc");

    // Attributes that export the owner to an unseen caller drop it.
    for attr in [
        "#[no_mangle]",
        "#[export_name = \"x\"]",
        "#[wasm_bindgen]",
        "#[ctor::ctor]",
        "#[proc_macro]",
    ] {
        let mut exported = owner.clone();
        exported.attrs = vec![attr.into()].into();
        assert!(!unreferenced_fixture(lone, &exported, false), "{attr}");
    }
    let mut impl_exported = owner.clone();
    impl_exported.impl_attrs = vec!["#[wasm_bindgen]".into()];
    assert!(
        !unreferenced_fixture(lone, &impl_exported, false),
        "impl attr"
    );

    // A foreign ABI on the signature.
    let ffi = "pub extern \"C\" fn as_eb(x: u64) -> u64 {\n    x / 8\n}\n";
    assert!(!unreferenced_fixture(ffi, &owner, false), "extern C");

    // `main` is run by the build, never named.
    let main = "fn main() {\n    run();\n}\n";
    assert!(
        !unreferenced_fixture(main, &function("main"), false),
        "main"
    );
}

fn function(name: &str) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 3,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    }
}

fn test(name: &str) -> TestSummary {
    TestSummary {
        name: name.to_string(),
        file: PathBuf::from("tests/pricing.rs"),
        start_line: 1,
        end_line: 3,
        body: String::new().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

/// The per-probe algorithm #19543 replaced, kept as the reference for
/// [`production_caller_walk_matches_the_per_probe_reference`].
fn tested_through_production_caller_reference(owner: &FunctionSummary, index: &RustIndex) -> bool {
    if owner.name.is_empty() {
        return false;
    }
    let production = || {
        index
            .functions()
            .iter()
            .filter(|function| function.source_role == FunctionSourceRole::Production)
    };
    let mut definitions: HashMap<&str, usize> = HashMap::new();
    for function in production() {
        *definitions.entry(function.name.as_str()).or_default() += 1;
    }
    let test_calls = |name: &str| {
        index
            .tests()
            .iter()
            .any(|test| test.calls.iter().any(|call| call.name == name))
    };
    let tested = |name: &str| {
        test_calls(name)
            || index.functions().iter().any(|function| {
                function.source_role != FunctionSourceRole::Production
                    && !function.name.is_empty()
                    && function.calls.iter().any(|call| call.name == name)
                    && test_calls(&function.name)
            })
    };
    let owner_package = package_prefix(&owner.file);
    let mut seen: BTreeSet<&str> = BTreeSet::from([owner.name.as_str()]);
    let mut frontier: Vec<&str> = vec![owner.name.as_str()];
    for _ in 0..PRODUCTION_CALLER_HOPS {
        let mut next: Vec<&str> = Vec::new();
        for function in production() {
            let name = function.name.as_str();
            if function.id == owner.id
                || name.is_empty()
                || seen.contains(name)
                || package_prefix(&function.file) != owner_package
                || definitions.get(name).copied().unwrap_or(0) > MAX_LINK_DEFINITIONS
            {
                continue;
            }
            if function
                .calls
                .iter()
                .any(|call| frontier.contains(&call.name.as_str()))
            {
                seen.insert(name);
                next.push(name);
            }
        }
        if next.iter().any(|name| tested(name)) {
            return true;
        }
        if next.is_empty() {
            return false;
        }
        frontier = next;
    }
    false
}

/// #19543: the walk over per-index tables answers exactly what the per-probe
/// algorithm did, for every function of generated two-package call graphs
/// with repeated names (some past `MAX_LINK_DEFINITIONS`), chains longer
/// than the hop bound, test-side helpers and cross-package callers.
#[test]
fn production_caller_walk_matches_the_per_probe_reference() -> Result<(), String> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut draw = |bound: u64| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) % bound
    };
    let (mut through, mut not_through) = (0usize, 0usize);
    for _ in 0..60 {
        let mut files: Vec<(String, String)> = Vec::new();
        for package in ["a", "b"] {
            let mut lib = String::new();
            for module in 0..5 {
                lib.push_str(&format!("pub mod m{module} {{\n"));
                for _ in 0..(1 + draw(4)) {
                    let name = draw(12);
                    let calls: Vec<String> =
                        (0..draw(3)).map(|_| format!("f{}()", draw(12))).collect();
                    let body = if calls.is_empty() {
                        "1".to_string()
                    } else {
                        calls.join(" + ")
                    };
                    lib.push_str(&format!("    pub fn f{name}() -> u32 {{ {body} }}\n"));
                }
                lib.push_str("}\n");
            }
            lib.push_str(&format!(
                "#[cfg(test)]\nmod tests {{\n    fn h0() -> u32 {{ f{}() }}\n    fn h1() -> u32 {{ f{}() }}\n    #[test]\n    fn t() {{ assert!(h0() + f{}() > 0); }}\n}}\n",
                draw(12),
                draw(12),
                draw(12),
            ));
            files.push((format!("crates/{package}/src/lib.rs"), lib));
        }
        files.push((
            "crates/a/tests/t.rs".to_string(),
            format!("#[test]\nfn t() {{ assert!(f{}() > 0); }}\n", draw(12)),
        ));
        let borrowed: Vec<(&str, &str)> = files
            .iter()
            .map(|(path, source)| (path.as_str(), source.as_str()))
            .collect();
        let index = parsed_index(&borrowed)?;
        for owner in index.functions().iter() {
            let expected = tested_through_production_caller_reference(owner, &index);
            assert_eq!(
                owner_tested_through_production_caller(owner, &index),
                expected,
                "owner {} in\n{files:#?}",
                owner.id
            );
            if expected {
                through += 1;
            } else {
                not_through += 1;
            }
        }
    }
    // Generator controls: both answers occur often enough to compare.
    assert!(through > 50, "{through} tested-through answers");
    assert!(not_through > 50, "{not_through} other answers");
    Ok(())
}
