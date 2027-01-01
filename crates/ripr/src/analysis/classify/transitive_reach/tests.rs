#![cfg(not(ripr_lib_test_skip = "analysis::classify::transitive_reach"))]
use super::*;
use crate::analysis::facts::FunctionSourceRole;
use crate::analysis::facts::{CallFact, FileFacts, FunctionSummary, RustIndex, TestFact};
use crate::domain::SymbolId;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn make_fn(name: &str, calls: Vec<&str>) -> FunctionSummary {
    make_fn_with_body(name, calls, String::new())
}

fn make_fn_with_body(name: &str, calls: Vec<&str>, body: String) -> FunctionSummary {
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 10,
        body: body.into(),
        calls: calls
            .into_iter()
            .map(|c| CallFact {
                line: 2,
                name: c.to_string(),
                text: format!("{c}()").into(),
            })
            .collect(),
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

fn make_test(name: &str, calls: Vec<&str>) -> TestFact {
    make_test_at(name, "tests/it.rs", 1, calls)
}

fn make_test_at(name: &str, file: &str, start_line: usize, calls: Vec<&str>) -> TestFact {
    TestFact {
        name: name.to_string(),
        file: PathBuf::from(file),
        start_line,
        end_line: start_line + 4,
        body: String::new().into(),
        calls: calls
            .into_iter()
            .map(|c| CallFact {
                line: 2,
                name: c.to_string(),
                text: format!("{c}()").into(),
            })
            .collect(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

fn index_with(fns: Vec<FunctionSummary>, tests: Vec<TestFact>) -> RustIndex {
    index_with_source(fns, tests, String::new())
}

fn file_facts(path: PathBuf, source: String, functions: Vec<FunctionSummary>) -> FileFacts {
    FileFacts {
        path: path.clone(),
        functions,
        tests: Vec::new(),
        returns: Vec::new(),
        literals: Vec::new(),
        probe_shapes: Vec::new(),
        used_lexical_fallback: false,
        module_declarations: Vec::new(),
        unresolved_property_macros: Vec::new(),
        verus_guard_facts: Vec::new(),
        role_provenance: Default::default(),
        source: source.into(),
        item_scopes: None,
        macro_candidates: None,
        external_docs: None,
        constant_syntax: None,
    }
}

fn index_with_source(fns: Vec<FunctionSummary>, tests: Vec<TestFact>, source: String) -> RustIndex {
    let functions = fns.clone();
    let mut files: BTreeMap<std::path::PathBuf, FileFacts> = BTreeMap::new();
    let path = PathBuf::from("src/lib.rs");
    files.insert(path.clone(), file_facts(path, source, fns));
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files,
        tests,
        functions,
        workspace_authority: None,
        ..Default::default()
    })
}

fn index_with_extra_source(
    fns: Vec<FunctionSummary>,
    tests: Vec<TestFact>,
    lib_source: String,
    extra_path: PathBuf,
    extra_source: String,
) -> RustIndex {
    let functions = fns.clone();
    let mut files: BTreeMap<std::path::PathBuf, FileFacts> = BTreeMap::new();
    let lib = PathBuf::from("src/lib.rs");
    files.insert(lib.clone(), file_facts(lib, lib_source, fns));
    files.insert(
        extra_path.clone(),
        file_facts(extra_path, extra_source, Vec::new()),
    );
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files,
        tests,
        functions,
        workspace_authority: None,
        ..Default::default()
    })
}

/// #13577: the dispatch reading of an owner is computed once for every probe
/// of that owner, stays apart from another owner's, and goes with the walks
/// at a window clear.
#[test]
fn owner_dispatch_is_shared_per_owner_and_cleared_with_the_walks() {
    let index = index_with(
        vec![
            make_fn("inner", vec![]),
            make_fn("outer", vec!["inner"]),
            make_fn("eq", vec!["compared"]),
            make_fn("compared", vec![]),
        ],
        vec![make_test("uses_outer", vec!["outer"])],
    );
    let reach = TransitiveReachIndex::new(&index);
    let first = reach.owner_reach("inner").dispatch;
    assert!(Arc::ptr_eq(&first, &reach.owner_reach("inner").dispatch));
    assert!(!first.implicit_dispatch);
    let compared = reach.owner_reach("compared").dispatch;
    assert!(compared.implicit_dispatch);
    reach.clear_reaching_memo();
    let after_clear = reach.owner_reach("inner").dispatch;
    assert!(!Arc::ptr_eq(&first, &after_clear));
    assert_eq!(first.implicit_dispatch, after_clear.implicit_dispatch);
}

/// #16022: the per-owner memo must hand back exactly the set the graph
/// walk computes, share one allocation across repeat and concurrent
/// lookups, keep owners apart, and recompute after a window clear.
#[test]
fn memoized_names_reaching_matches_the_graph_walk() {
    let index = index_with(
        vec![
            make_fn("leaf", vec![]),
            make_fn("mid", vec!["leaf"]),
            make_fn("top", vec!["mid"]),
            make_fn("side", vec!["leaf"]),
            make_fn("lonely", vec![]),
        ],
        vec![make_test("covers_top", vec!["top"])],
    );
    let reach = TransitiveReachIndex::new(&index);
    fn sorted<'s>(names: &HashSet<&'s str>) -> BTreeSet<&'s str> {
        names.iter().copied().collect()
    }

    let leaf = reach.names_reaching("leaf");
    assert_eq!(sorted(&leaf), sorted(&reach.graph().names_reaching("leaf")));
    assert!(
        leaf.contains("mid") && leaf.contains("top") && leaf.contains("side"),
        "fixture must give `leaf` transitive callers, found {leaf:?}"
    );
    assert!(!leaf.contains("lonely"), "{leaf:?}");

    // A repeat lookup is the stored set, not a second walk.
    assert!(Arc::ptr_eq(&leaf, &reach.names_reaching("leaf")));
    assert!(Arc::ptr_eq(&leaf, &reach.owner_callers("leaf").reaching));

    // Owners do not share an entry.
    let mid = reach.names_reaching("mid");
    assert_eq!(sorted(&mid), sorted(&reach.graph().names_reaching("mid")));
    assert_ne!(sorted(&mid), sorted(&leaf));
    assert!(!mid.contains("side"), "{mid:?}");

    // Racing workers all get the one stored set, equal to the walk.
    let racing: Vec<Arc<HashSet<&str>>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| reach.names_reaching("top")))
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().ok())
            .collect()
    });
    assert_eq!(racing.len(), 4);
    let stored = reach.names_reaching("top");
    assert_eq!(
        sorted(&stored),
        sorted(&reach.graph().names_reaching("top"))
    );
    assert!(racing.iter().all(|set| Arc::ptr_eq(set, &stored)));

    // A window clear drops the entries; the next lookup recomputes an
    // equal set in a new allocation.
    reach.clear_reaching_memo();
    let again = reach.names_reaching("leaf");
    assert!(!Arc::ptr_eq(&leaf, &again));
    assert_eq!(sorted(&again), sorted(&leaf));
}

#[test]
fn limited_journey_private_helper_detail_requires_exact_declarations() -> Result<(), String> {
    for (visibility, expected) in [
        ("", Some("private helper")),
        ("pub(crate)", Some("restricted-visibility helper")),
        ("pub", None),
    ] {
        let source = format!("pub fn outer() {{ inner(); }}\n{visibility} fn inner() {{}}\n");
        let facts = crate::analysis::syntax::ra::summarize_file_with_parser(
            Path::new("src/lib.rs"),
            &source,
        )?;
        let index = index_with_source(facts.functions, Vec::new(), source);
        let reach = TransitiveReachIndex::new(&index);
        let owner = SymbolId("src/lib.rs::inner".to_string());
        let detail = reach.private_helper_boundary(&owner, "inner", "outer");
        assert_eq!(detail.is_some(), expected.is_some(), "{detail:?}");
        if let Some(expected) = expected {
            assert!(
                detail.as_deref().is_some_and(|text| text.contains(expected)
                    && text.contains("public entry point `outer`")
                    && text.contains("candidate path only")),
                "{detail:?}"
            );
        }
        assert_eq!(
            reach.private_helper_boundary(
                &SymbolId("src/lib.rs::absent".to_string()),
                "inner",
                "outer"
            ),
            None
        );
        assert_eq!(
            reach.private_helper_boundary(&owner, "inner", "absent"),
            None
        );
        assert_eq!(
            reach.private_helper_boundary(&owner, "absent", "outer"),
            None
        );
    }
    Ok(())
}

#[test]
fn limited_journey_private_helper_detail_refuses_same_name_indexed_entries() -> Result<(), String> {
    for duplicate_entry in [false, true] {
        let mut files = BTreeMap::new();
        for (path, source) in [
            ("src/lib.rs", "pub fn outer() { inner(); }\nfn inner() {}\n"),
            ("src/sibling.rs", "pub fn outer() {}\n"),
        ] {
            if path == "src/sibling.rs" && !duplicate_entry {
                continue;
            }
            let path = PathBuf::from(path);
            let facts = crate::analysis::syntax::ra::summarize_file_with_parser(&path, source)?;
            files.insert(path, facts);
        }
        let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            files,
            ..Default::default()
        });
        let reach = TransitiveReachIndex::new(&index);
        let mut entries = reach
            .production_functions()
            .filter(|function| function.name == "outer")
            .map(|function| {
                assert_eq!(
                    declaration_visibility(&index, function).as_deref(),
                    Some("pub")
                );
                function.id.0.as_str()
            })
            .collect::<Vec<_>>();
        entries.sort_unstable();
        let expected_entries = if duplicate_entry {
            vec!["src/lib.rs::outer", "src/sibling.rs::outer"]
        } else {
            vec!["src/lib.rs::outer"]
        };
        assert_eq!(entries, expected_entries);
        let owner = SymbolId("src/lib.rs::inner".to_string());
        assert_eq!(
            reach
                .private_helper_boundary(&owner, "inner", "outer")
                .as_deref(),
            if duplicate_entry {
                None
            } else {
                Some(
                    "private helper `inner` behind public entry point `outer`; candidate path only",
                )
            },
            "duplicate indexed entry: {duplicate_entry}"
        );
    }
    Ok(())
}

/// Every finding of one owner names the edge its helper chain stops at. The
/// chain is resolved once per owner, and says what a fresh index says.
#[test]
fn the_failing_edge_of_an_owner_is_resolved_once_for_all_its_findings() {
    // `inner` <- `middle` <- `top`; `lonely` has no caller, and two functions
    // named `twin` leave the chain without a first edge.
    let mut other_twin = make_fn("twin", vec![]);
    other_twin.id = SymbolId("src/lib.rs::other::twin".to_string());
    other_twin.start_line = 20;
    let index = index_with(
        vec![
            make_fn("inner", vec![]),
            make_fn("middle", vec!["inner"]),
            make_fn("top", vec!["middle"]),
            make_fn("lonely", vec![]),
            make_fn("twin", vec![]),
            other_twin,
        ],
        vec![make_test("test_top", vec!["top"])],
    );
    let owners = ["inner", "lonely", "twin", "absent"];
    let entries = ["top", "elsewhere"];
    let ask = |reach: &TransitiveReachIndex<'_>, owner: &str, entry: &str| {
        reach.first_failing_edge(&SymbolId(format!("src/lib.rs::{owner}")), entry)
    };
    let reach = TransitiveReachIndex::new(&index);
    for _ in 0..3 {
        for owner in owners {
            for entry in entries {
                let fresh = ask(&TransitiveReachIndex::new(&index), owner, entry);
                assert_eq!(ask(&reach, owner, entry), fresh, "{owner} toward {entry}");
            }
        }
    }
    let resolved = &reach.settled_chains_resolved;
    assert_eq!(
        resolved.load(std::sync::atomic::Ordering::Relaxed),
        owners.len()
    );
    // Fixture premise: some answers name an edge and some do not.
    let twin = ask(&reach, "twin", "elsewhere");
    assert!(
        twin.as_deref()
            .is_some_and(|edge| edge.contains("stops at `twin`")),
        "{twin:?}"
    );
    assert_eq!(ask(&reach, "inner", "top"), None);
    assert_eq!(ask(&reach, "absent", "top"), None);
}

// #13754: every probe of one changed function asks for the same owner's
// witness, so the searches answer from a per-owner memo. A memoized
// answer must equal a fresh index's answer for a bounded witness, a
// witness past the bound and an owner with none, and the second ask must
// be served from the memo rather than adding an entry.
#[test]
fn repeated_witness_queries_answer_from_the_memo_and_match_a_fresh_index() {
    // test -> f7 -> f6 -> ... -> f0: `f0` is past the five-hop bound,
    // `f5` is within it, and `lonely` has no caller at all.
    let mut functions: Vec<FunctionSummary> = (1..=7)
        .map(|hop| make_fn(&format!("f{hop}"), vec![format!("f{}", hop - 1).as_str()]))
        .collect();
    functions.push(make_fn("f0", vec![]));
    functions.push(make_fn("lonely", vec![]));
    let index = index_with(functions, vec![make_test("test_top", vec!["f7"])]);
    let fresh = |owner: &str| {
        let reach = TransitiveReachIndex::new(&index);
        (
            reach.transitive_witness(owner),
            reach.deep_transitive_witness(owner),
        )
    };
    let reach = TransitiveReachIndex::new(&index);
    let owners = ["f5", "f0", "lonely"];
    for _ in 0..2 {
        for owner in owners {
            assert_eq!(
                (
                    reach.transitive_witness(owner),
                    reach.deep_transitive_witness(owner)
                ),
                fresh(owner),
                "{owner}"
            );
        }
    }
    // Fixture premise: one owner of each kind.
    assert!(fresh("f5").0.is_some(), "f5 must have a bounded witness");
    assert!(
        fresh("f0").0.is_none() && fresh("f0").1.is_some(),
        "f0 must be reached only past the bound"
    );
    assert_eq!(fresh("lonely"), (None, None), "lonely must have no witness");
    let entries = |memo: &Mutex<HashMap<String, Option<TransitiveWitness>>>| {
        memo.lock().unwrap_or_else(PoisonError::into_inner).len()
    };
    assert_eq!(entries(&reach.witnesses.bounded), owners.len());
    assert_eq!(entries(&reach.witnesses.deep), owners.len());
    // One search per (owner, kind): the second round ran none.
    assert_eq!(
        reach
            .witnesses
            .computed
            .load(std::sync::atomic::Ordering::Relaxed),
        2 * owners.len()
    );
}

// (a) Candidate path found -> witness captured naming the test + entry symbol.
// test calls `outer`, `outer` calls `inner` (the changed owner).
#[test]
fn given_test_calls_outer_which_calls_owner_then_witness_is_captured() {
    let outer = make_fn("outer", vec!["inner"]);
    let index = index_with(
        vec![outer],
        vec![make_test("test_uses_outer", vec!["outer"])],
    );

    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("test_uses_outer")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.test_file.clone()),
        Some(PathBuf::from("tests/it.rs"))
    );
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("outer")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(0));
}

// (a'') Same-named functions: jiter's parser calls `decode` on a generic
// decoder; two impls define `decode` and only one of them calls the
// changed `decode_to_tape`. The walk must follow every `decode`, not the
// one indexed first.
#[test]
fn given_same_named_functions_then_the_walk_follows_each_of_them() {
    let range_decode = make_fn("decode", vec!["decode_chunk"]);
    let string_decode = make_fn("decode", vec!["decode_to_tape"]);
    let parse = make_fn("parse_str", vec!["decode"]);
    let index = index_with(
        vec![range_decode, string_decode, parse],
        vec![make_test("test_partial_escape", vec!["parse_str"])],
    );

    let witness = find_transitive_witness("decode_to_tape", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("parse_str")
    );

    // Control: neither `decode` reaches the owner.
    let only_range = index_with(
        vec![
            make_fn("decode", vec!["decode_chunk"]),
            make_fn("decode", vec!["decode_bytes"]),
            make_fn("parse_str", vec!["decode"]),
        ],
        vec![make_test("test_partial_escape", vec!["parse_str"])],
    );
    assert!(find_transitive_witness("decode_to_tape", &only_range).is_none());
}

// (b) No path -> witness must be None.
// test calls `unrelated`, no path to owner `inner`.
#[test]
fn given_no_path_to_owner_then_witness_is_none() {
    let unrelated = make_fn("unrelated", vec!["helper"]);
    let helper = make_fn("helper", vec![]);
    let index = index_with(
        vec![unrelated, helper],
        vec![make_test("test_unrelated", vec!["unrelated"])],
    );

    assert!(find_transitive_witness("inner", &index).is_none());
}

// (a') Two witnessing tests -> the first by (file, line, name) is named and
// the count of others is reported. `tests/a.rs` sorts before `tests/b.rs`.
#[test]
fn given_two_witnesses_then_first_by_file_line_is_selected() {
    let outer = make_fn("outer", vec!["inner"]);
    let index = index_with(
        vec![outer],
        vec![
            make_test_at("test_b", "tests/b.rs", 1, vec!["outer"]),
            make_test_at("test_a", "tests/a.rs", 1, vec!["outer"]),
        ],
    );

    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_file.clone()),
        Some(PathBuf::from("tests/a.rs"))
    );
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("test_a")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));
}

// (a''') The entry closest to the owner names the witness before file
// order (#14970): `tests/a.rs` enters through `far` (3 hops) and
// `tests/b.rs` through `near` (1 hop), so `test_b` is named. Inside one
// test the nearer of two entries is the entry symbol.
#[test]
fn given_witnesses_at_different_depths_then_the_closest_entry_is_named() {
    let fns = || {
        vec![
            make_fn("far", vec!["mid"]),
            make_fn("mid", vec!["near"]),
            make_fn("near", vec!["inner"]),
        ]
    };
    let index = index_with(
        fns(),
        vec![
            make_test_at("test_a", "tests/a.rs", 1, vec!["far"]),
            make_test_at("test_b", "tests/b.rs", 1, vec!["near"]),
        ],
    );
    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.entry_symbol.as_str())),
        Some(("test_b", "near"))
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));

    // Equal depth still falls back to file order.
    let tied = index_with(
        fns(),
        vec![
            make_test_at("test_b", "tests/b.rs", 1, vec!["mid"]),
            make_test_at("test_a", "tests/a.rs", 1, vec!["mid"]),
        ],
    );
    assert_eq!(
        find_transitive_witness("inner", &tied)
            .as_ref()
            .map(|w| w.test_name.clone()),
        Some("test_a".to_string())
    );

    // One test calling both: the nearer entry is named even though
    // `far` sorts first by name.
    let both = index_with(
        fns(),
        vec![make_test_at("test_a", "tests/a.rs", 1, vec!["far", "near"])],
    );
    assert_eq!(
        find_transitive_witness("inner", &both)
            .as_ref()
            .map(|w| w.entry_symbol.clone()),
        Some("near".to_string())
    );
}

// (a'''') textwrap (#14970): the free `break_words` is 1 hop from
// `break_apart`, but `Options::new(5).break_words(false)` calls a
// same-named builder setter. That method-syntax call does not outrank a
// farther free call; a bare `break_words(..)` call still wins on depth.
#[test]
fn given_method_syntax_call_to_a_free_entry_then_it_does_not_win_on_depth() {
    let free = |name: &str, calls: Vec<&str>| {
        let mut function = make_fn(name, calls);
        function.item.container = FunctionContainer::Free;
        function
    };
    let fns = || {
        vec![
            free("wrap", vec!["break_words"]),
            free("break_words", vec!["break_apart"]),
        ]
    };
    let mut setter = make_test_at("non_breaking_space", "tests/a.rs", 1, vec![]);
    setter.calls = vec![CallFact {
        line: 2,
        name: "break_words".to_string(),
        text: "let options = Options::new(5).break_words(false);".into(),
    }]
    .into_iter()
    .collect();
    let index = index_with(
        fns(),
        vec![
            setter.clone(),
            make_test_at("wraps_long_word", "tests/b.rs", 1, vec!["wrap"]),
        ],
    );
    let witness = find_transitive_witness("break_apart", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.entry_symbol.as_str())),
        Some(("wraps_long_word", "wrap"))
    );

    // A bare call to the free entry keeps its depth advantage.
    let bare = index_with(
        fns(),
        vec![
            make_test_at("calls_free", "tests/a.rs", 1, vec!["break_words"]),
            make_test_at("wraps_long_word", "tests/b.rs", 1, vec!["wrap"]),
        ],
    );
    assert_eq!(
        find_transitive_witness("break_apart", &bare)
            .as_ref()
            .map(|w| w.test_name.clone()),
        Some("calls_free".to_string())
    );

    // Alone, the setter call is still a (weaker) witness, not dropped.
    let alone = index_with(fns(), vec![setter.clone()]);
    assert_eq!(
        find_transitive_witness("break_apart", &alone)
            .as_ref()
            .map(|w| w.test_name.clone()),
        Some("non_breaking_space".to_string())
    );

    // A trait default method, or a container the parser did not
    // establish, may be the method being called: it is not downgraded,
    // so the method call keeps its depth advantage.
    for container in [
        FunctionContainer::Trait {
            trait_name: "Breaker".to_string(),
        },
        FunctionContainer::Unknown,
    ] {
        let mut method = make_fn("break_words", vec!["break_apart"]);
        method.item.container = container;
        let index = index_with(
            vec![free("wrap", vec!["break_words"]), method],
            vec![
                setter.clone(),
                make_test_at("wraps_long_word", "tests/b.rs", 1, vec!["wrap"]),
            ],
        );
        assert_eq!(
            find_transitive_witness("break_apart", &index)
                .as_ref()
                .map(|w| w.test_name.clone()),
            Some("non_breaking_space".to_string())
        );
    }
}

// (a''''') An admission rule ranks only admitted witnesses (#14970): the
// nearer `tests/b.rs` witness is refused, so the farther admitted
// `tests/a.rs` one is named instead of nothing. Without a rule the
// nearer one still wins. Past the bound the same holds.
#[test]
fn given_an_admission_rule_then_a_refused_nearer_witness_does_not_hide_an_admitted_one() {
    let fns = || {
        vec![
            make_fn("far", vec!["mid"]),
            make_fn("mid", vec!["inner"]),
            make_fn("near", vec!["inner"]),
        ]
    };
    let index = index_with(
        fns(),
        vec![
            make_test_at("test_a", "tests/a.rs", 1, vec!["far"]),
            make_test_at("test_b", "tests/b.rs", 1, vec!["near"]),
        ],
    );
    let reach = TransitiveReachIndex::new(&index);
    let refuse_b = |file: &Path, _entry: &str| file != Path::new("tests/b.rs");
    assert_eq!(
        reach.transitive_witness("inner").map(|w| w.test_name),
        Some("test_b".to_string())
    );
    let admitted = reach.transitive_witness_admitted("inner", &refuse_b);
    assert_eq!(
        admitted
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.entry_symbol.as_str())),
        Some(("test_a", "far"))
    );
    assert_eq!(admitted.map(|w| w.other_test_count), Some(0));
    assert!(
        reach
            .transitive_witness_admitted("inner", &|_: &Path, _: &str| false)
            .is_none()
    );

    // Past the five-hop bound: d6 -> d5 -> ... -> d1 -> inner.
    let mut chain: Vec<FunctionSummary> = (1..=6)
        .map(|n| {
            let callee = if n == 1 {
                "inner".to_string()
            } else {
                format!("d{}", n - 1)
            };
            make_fn(&format!("d{n}"), vec![callee.as_str()])
        })
        .collect();
    chain.push(make_fn("e6", vec!["d5"]));
    let deep = index_with(
        chain,
        vec![
            make_test_at("deep_a", "tests/a.rs", 1, vec!["d6"]),
            make_test_at("deep_b", "tests/b.rs", 1, vec!["e6"]),
        ],
    );
    let reach = TransitiveReachIndex::new(&deep);
    assert_eq!(
        reach
            .deep_transitive_witness_admitted("inner", &|file: &Path, _: &str| {
                file != Path::new("tests/a.rs")
            })
            .map(|w| w.test_name),
        Some("deep_b".to_string())
    );
}

#[test]
fn method_syntax_detection_reads_whole_names_outside_strings() {
    for (text, expected) in [
        ("opts.break_words(false)", true),
        ("Options::new(5).break_words (false)", true),
        ("x.collect::<Vec<_>>().break_words::<u8>()", true),
        ("break_words(words, 3)", false),
        ("core::break_words(words, 3)", false),
        ("a.break_words(x); break_words(y)", false),
        ("a.break_words_fast(x)", false),
        ("a.unbreak_words(x)", false),
        ("\"a.break_words(x)\"", false),
        ("let break_words = 1;", false),
        ("for i in 0..break_words(x) {}", false),
        ("&v[1..break_words(n)]", false),
        ("opt?.break_words(1)", true),
    ] {
        assert_eq!(
            called_with_method_syntax(text, "break_words"),
            expected,
            "{text}"
        );
    }
}

fn make_method(self_type: &str, name: &str, calls: Vec<&str>) -> FunctionSummary {
    let mut function = make_fn(name, calls);
    function.id = SymbolId(format!("src/lib.rs::impl {self_type}::{name}"));
    function
}

/// Adds the declaration-line call fact the parser records under the
/// function's own name (`fn build(&mut self) {`).
fn with_declaration(mut function: FunctionSummary) -> FunctionSummary {
    function.calls.insert(
        0,
        CallFact {
            line: 1,
            name: function.name.clone(),
            text: format!("fn {}(&mut self) {{", function.name).into(),
        },
    );
    function
}

fn with_call_text(mut function: FunctionSummary, name: &str, text: &str) -> FunctionSummary {
    for call in &mut function.calls {
        if call.name == name {
            call.text = text.to_string().into();
        }
    }
    function
}

fn with_body(mut test: TestFact, body: &str) -> TestFact {
    test.body = body.into();
    test
}

// (#5481) A unit test calling an unrelated type's same-named method must
// not win on file order over the integration test whose body names the
// type that reaches the owner. Only the ranking moves: both tests stay
// candidates, so the count of others is unchanged.
#[test]
fn given_same_named_method_on_other_type_then_corroborated_witness_is_named() {
    let site_build = make_method("Site", "build", vec!["full_build"]);
    // Call facts include the function's own name; that must not count
    // as a path onward.
    let cache_build = with_declaration(make_method("Cache", "build", vec![]));
    let index = index_with(
        vec![site_build, cache_build],
        vec![
            with_body(
                make_test_at("cache_builds", "src/render.rs", 24, vec!["new", "build"]),
                "let mut c = Cache::new(); c.build(); assert!(c.is_built());",
            ),
            with_body(
                make_test_at("atom_written", "tests/site.rs", 6, vec!["build"]),
                "let site = Site { langs: Vec::new() }; assert!(site.build().is_empty());",
            ),
        ],
    );

    let witness = find_transitive_witness("full_build", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("atom_written")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.test_file.clone()),
        Some(PathBuf::from("tests/site.rs"))
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));

    // Control: with no body naming `Site`, neither test is corroborated
    // and file order decides, as before.
    let uncorroborated = index_with(
        vec![
            make_method("Site", "build", vec!["full_build"]),
            make_method("Cache", "build", vec![]),
        ],
        vec![
            make_test_at("cache_builds", "src/render.rs", 24, vec!["build"]),
            make_test_at("atom_written", "tests/site.rs", 6, vec!["build"]),
        ],
    );
    assert_eq!(
        find_transitive_witness("full_build", &uncorroborated)
            .as_ref()
            .map(|w| w.test_name.as_str()),
        Some("cache_builds")
    );
}

// The per-test receiver memo is shared by every owner queried on one
// index. `full_build` is reached through `Site::build` and `render_cache`
// through `Cache::build`, so the same test answers differently for each
// owner; a memo keyed on the method alone would carry the first owner's
// answer into the second query and name `atom_written` for both.
#[test]
fn receiver_memo_answers_each_owner_as_a_fresh_index_does() {
    let index = index_with(
        vec![
            make_method("Site", "build", vec!["full_build"]),
            make_method("Cache", "build", vec!["render_cache"]),
        ],
        vec![
            with_body(
                make_test_at("cache_builds", "src/render.rs", 24, vec!["new", "build"]),
                "let mut c = Cache::new(); c.build(); assert!(c.is_built());",
            ),
            with_body(
                make_test_at("atom_written", "tests/site.rs", 6, vec!["build"]),
                "let site = Site { langs: Vec::new() }; assert!(site.build().is_empty());",
            ),
        ],
    );
    let witness_name = |reach: &TransitiveReachIndex<'_>, owner: &str| {
        reach.transitive_witness(owner).map(|w| w.test_name)
    };

    let shared = TransitiveReachIndex::new(&index);
    for (owner, expected) in [
        ("full_build", "atom_written"),
        ("render_cache", "cache_builds"),
    ] {
        assert_eq!(witness_name(&shared, owner).as_deref(), Some(expected));
        assert_eq!(
            witness_name(&shared, owner),
            witness_name(&TransitiveReachIndex::new(&index), owner)
        );
    }
}

// (#5481 review) A test that names the reaching type away from the call
// is not corroborated: `cache.build()` does not resolve to `Site`. With
// neither test corroborated, file order decides.
#[test]
fn given_type_named_away_from_the_call_then_the_test_is_not_corroborated() {
    let index = index_with(
        vec![
            make_method("Site", "build", vec!["full_build"]),
            with_declaration(make_method("Cache", "build", vec![])),
        ],
        vec![
            with_body(
                make_test_at(
                    "site_from_fixture",
                    "src/a.rs",
                    3,
                    vec!["make_site", "build"],
                ),
                "let site = make_site(); assert!(site.build().is_empty());",
            ),
            with_body(
                make_test_at(
                    "cache_with_unused_site",
                    "src/b.rs",
                    3,
                    vec!["new", "build"],
                ),
                "let _unused = Site { langs: Vec::new() }; let mut cache = Cache::new(); cache.build();",
            ),
        ],
    );

    let witness = find_transitive_witness("full_build", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("site_from_fixture")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));
}

// (#5481 review) A type named only as a constructor argument is not the
// receiver's type: `Cache::new(Site::default())` binds a `Cache`. The
// cache test sorts first, so it would win if it counted as corroborated.
#[test]
fn given_type_only_in_constructor_argument_then_the_receiver_is_not_that_type() {
    let index = index_with(
        vec![
            make_method("Site", "build", vec!["full_build"]),
            with_declaration(make_method("Cache", "build", vec![])),
        ],
        vec![
            with_body(
                make_test_at(
                    "cache_wraps_site",
                    "src/0_cache.rs",
                    3,
                    vec!["new", "build"],
                ),
                "let cache = Cache::new(Site::default()); cache.build();",
            ),
            with_body(
                make_test_at("site_builds", "tests/site.rs", 3, vec!["new", "build"]),
                "let site: Site = Site::new(); assert!(site.build().is_empty());",
            ),
        ],
    );

    let witness = find_transitive_witness("full_build", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("site_builds")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));
}

// (#5481 review) `Site::build` calling `self.queue.build()` is a real call
// onward, not the declaration of `build`, so a test on `Site` stays
// corroborated when `Queue::build` is what reaches the owner.
#[test]
fn given_cross_type_same_named_call_then_the_caller_still_reaches() {
    let index = index_with(
        vec![
            with_call_text(
                with_declaration(make_method("Site", "build", vec!["build"])),
                "build",
                "self.queue.build()",
            ),
            make_method("Queue", "build", vec!["full_build"]),
            with_declaration(make_method("Cache", "build", vec![])),
        ],
        vec![
            with_body(
                make_test_at("cache_builds", "src/0_cache.rs", 3, vec!["new", "build"]),
                "let _q = Queue::new(); let mut cache = Cache::new(); cache.build();",
            ),
            with_body(
                make_test_at("site_builds", "src/site.rs", 3, vec!["new", "build"]),
                "let site = Site::new(); assert!(site.build().is_empty());",
            ),
        ],
    );

    let witness = find_transitive_witness("full_build", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("site_builds")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(1));
}

// The witness pointer names the test/entry symbol with candidate language
// only: it must say "may lead here" and must NOT claim the test reaches,
// covers, or exercises the change.
#[test]
fn witness_pointer_uses_may_language_and_no_coverage_claim() {
    let witness = TransitiveWitness {
        test_name: "test_uses_outer".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 12,
        entry_symbol: "outer".to_string(),
        other_test_count: 0,
        via_derive: None,
    };
    let pointer = transitive_reach_witness_pointer(&witness);
    assert!(pointer.contains("test_uses_outer"));
    assert!(pointer.contains("tests/it.rs:12"));
    assert!(pointer.contains("outer"));
    assert!(pointer.contains("may lead here"));
    assert!(!pointer.contains("reaches"));
    assert!(!pointer.contains("covers"));
    assert!(!pointer.contains("exercise"));
}

// The rendered location normalizes backslashes so Windows-blessed goldens
// match on Linux CI.
#[test]
fn witness_pointer_normalizes_backslashes_in_path() {
    let witness = TransitiveWitness {
        test_name: "t".to_string(),
        test_file: PathBuf::from("tests\\sub\\it.rs"),
        test_line: 3,
        entry_symbol: "outer".to_string(),
        other_test_count: 0,
        via_derive: None,
    };
    let pointer = transitive_reach_witness_pointer(&witness);
    assert!(pointer.contains("tests/sub/it.rs:3"));
    assert!(!pointer.contains('\\'));
}

// Plural form when more than one other test witnesses.
#[test]
fn witness_pointer_reports_plural_other_tests() {
    let witness = TransitiveWitness {
        test_name: "t".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 1,
        entry_symbol: "outer".to_string(),
        other_test_count: 2,
        via_derive: None,
    };
    assert!(transitive_reach_witness_pointer(&witness).contains("and 2 other tests"));
}

#[test]
fn transitive_reach_limitation_detail_names_edges_route_and_non_claim() {
    let witness = TransitiveWitness {
        test_name: "test_uses_outer".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 12,
        entry_symbol: "outer".to_string(),
        other_test_count: 0,
        via_derive: None,
    };

    let detail = transitive_reach_limitation_detail_lines(&witness, "inner", None);

    assert_eq!(
        detail[0],
        "limitation_last_established_edge: test `test_uses_outer` (tests/it.rs:12) -> entry `outer`"
    );
    assert_eq!(
        detail[1],
        "limitation_first_unresolved_edge: entry `outer` -> owner `inner` through a transitive Rust helper path"
    );
    assert_eq!(
        detail[2],
        "limitation_analyzer_route: analysis/rust-public-api-transitive-reach"
    );
    assert!(
        detail[3].starts_with("limitation_non_claim: named limitation only"),
        "{detail:?}"
    );
}

// (c-i) Path exists at exactly depth=5 -> witness captured (boundary is depth > 5 not >= 5).
// test -> fn_a(1) -> fn_b(2) -> fn_c(3) -> fn_d(4) -> fn_e(5)
// -> check fn_e.calls: includes inner.
#[test]
fn given_path_at_depth_5_then_witness_is_captured() {
    let fn_a = make_fn("fn_a", vec!["fn_b"]);
    let fn_b = make_fn("fn_b", vec!["fn_c"]);
    let fn_c = make_fn("fn_c", vec!["fn_d"]);
    let fn_d = make_fn("fn_d", vec!["fn_e"]);
    let fn_e = make_fn("fn_e", vec!["inner"]);
    let index = index_with(
        vec![fn_a, fn_b, fn_c, fn_d, fn_e],
        vec![make_test("test_depth5", vec!["fn_a"])],
    );
    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("fn_a")
    );
}

// (c-ii) Path at depth=6 -> past MAX_TRANSITIVE_DEPTH=5, the walk
// continues until a level a test calls into, and names the same limit
// (RIPR-SPEC-0114 example 5, #8047).
fn six_hop_chain() -> Vec<FunctionSummary> {
    vec![
        make_fn("fn_a", vec!["fn_b"]),
        make_fn("fn_b", vec!["fn_c"]),
        make_fn("fn_c", vec!["fn_d"]),
        make_fn("fn_d", vec!["fn_e"]),
        make_fn("fn_e", vec!["fn_f"]),
        make_fn("fn_f", vec!["inner"]),
    ]
}

#[test]
fn given_path_depth_6_then_the_walk_past_the_bound_names_a_witness() {
    let index = index_with(
        six_hop_chain(),
        vec![make_test("test_too_deep", vec!["fn_a"])],
    );
    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.entry_symbol.as_str())),
        Some(("test_too_deep", "fn_a"))
    );
    // A test whose calls reach nothing on the chain stays without one.
    let unrelated = index_with(
        six_hop_chain(),
        vec![make_test("test_elsewhere", vec!["fn_unrelated"])],
    );
    assert!(find_transitive_witness("inner", &unrelated).is_none());
}

/// `g1 -> inner`, `g2 -> g1`, ... `g{len} -> g{len-1}`.
fn hop_chain(len: usize) -> Vec<FunctionSummary> {
    let names: Vec<String> = (1..=len).map(|hop| format!("g{hop}")).collect();
    (0..len)
        .map(|at| {
            let callee = if at == 0 {
                "inner"
            } else {
                names[at - 1].as_str()
            };
            make_fn(&names[at], vec![callee])
        })
        .collect()
}

#[test]
fn the_walk_past_the_bound_skips_levels_no_test_enters() {
    // Eight hops, entered only at the top: levels 6 and 7 hold no
    // called name, so a walk that stopped one level past the bound
    // would miss it.
    let index = index_with(hop_chain(8), vec![make_test("test_top", vec!["g8"])]);
    assert_eq!(
        find_transitive_witness("inner", &index).map(|w| w.entry_symbol),
        Some("g8".to_string())
    );
    // A back edge (`g3` also calls `g9`, which calls `g3`) neither loops
    // nor invents a witness.
    let mut cyclic = hop_chain(9);
    cyclic[2].calls.push(CallFact {
        line: 2,
        name: "g9".to_string(),
        text: "g9()".to_string().into(),
    });
    let looped = index_with(cyclic, vec![make_test("test_none", vec!["unrelated"])]);
    assert!(find_transitive_witness("inner", &looped).is_none());
}

#[test]
fn a_test_declaration_on_a_deep_level_does_not_end_the_walk() {
    // A test named `g6` records its own `fn g6()` line as a call fact.
    // That level is not entered, so the walk goes on to `real`.
    let mut declared = make_test_at("g6", "tests/it.rs", 1, vec!["g6"]);
    declared.calls[0].text = "fn g6() {".to_string().into();
    let real = make_test_at("real", "tests/it.rs", 10, vec!["g7"]);
    let index = index_with(hop_chain(7), vec![declared, real]);
    assert_eq!(
        find_transitive_witness("inner", &index).map(|w| w.test_name),
        Some("real".to_string())
    );
}

#[test]
fn a_witness_within_the_bound_wins_over_a_deeper_one() {
    // `test_deep` sorts first by line, but the bounded walk already
    // names `test_near`, so the deeper walk never runs.
    let index = index_with(
        six_hop_chain(),
        vec![
            make_test_at("test_deep", "tests/it.rs", 1, vec!["fn_a"]),
            make_test_at("test_near", "tests/it.rs", 10, vec!["fn_e"]),
        ],
    );
    let witness = find_transitive_witness("inner", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.other_test_count)),
        Some(("test_near", 0))
    );
}

// (c-iii) Macro call in chain is skipped; no path found through a macro entry.
#[test]
fn given_macro_call_in_test_calls_then_witness_is_none() {
    // test calls only a macro -> no path found.
    let index = index_with(
        vec![make_fn("inner", vec![])],
        vec![make_test("test_macro_only", vec!["vec!"])],
    );
    assert!(find_transitive_witness("inner", &index).is_none());
}

// (c-iv) Callee not found in-crate -> walk stops there (fail closed).
#[test]
fn given_callee_not_in_crate_then_witness_is_none() {
    let outer = make_fn("outer", vec!["external_lib_helper"]);
    // external_lib_helper is NOT in production functions.
    let index = index_with(vec![outer], vec![make_test("test_ext", vec!["outer"])]);
    assert!(find_transitive_witness("inner", &index).is_none());
}

#[test]
fn given_empty_owner_then_witnesses_are_none() {
    let index = index_with_source(
        vec![make_fn("outer", vec!["inner"])],
        vec![make_test("test_uses_outer", vec!["outer"])],
        "macro_rules! call_inner { () => { inner() }; }".to_string(),
    );

    assert!(find_transitive_witness("", &index).is_none());
    assert!(find_macro_reach_witness("", &index).is_none());
}

// Looking receiver types up from a test's identifiers must answer as
// checking each type does, including a type a literal suffix names
// inside a longer run (`5u8`) and one that is not an identifier.
#[test]
fn receiver_type_lookup_agrees_with_checking_each_type() {
    let bodies = [
        "let s = Site::new();\n    s.render();",
        "Site { x: 1 }.render();",
        "let n = 5u8;\n    5u8.render();\n    (-0.5f64).render();",
        "<Site as Render>::render(&x);\n    Render::render(&Cache(1));",
        "// Site\n    let s = \"Site\";\n    s.render();",
        "let s: Cache = make();\n    s.render();\n    Other::render(&s);",
        "let s = \"Site::render(x)\";\n    s.len();",
    ];
    let tests: Vec<TestFact> = bodies
        .iter()
        .enumerate()
        .map(|(index, body)| {
            let mut test = make_test_at(&format!("t{index}"), "tests/it.rs", index * 10, vec![]);
            test.body = format!("fn t{index}() {{\n    {body}\n}}").into();
            // The last test's call text names `Site` only where its masked
            // body does not: in a string.
            let text = if index == bodies.len() - 1 {
                "Site::render(x)".to_string()
            } else {
                body.lines().last().unwrap_or_default().trim().to_string()
            };
            test.calls = vec![CallFact {
                line: index * 10 + 2,
                name: "render".to_string(),
                text: text.into(),
            }]
            .into();
            test
        })
        .collect();
    let index = index_with(Vec::new(), tests);
    let reach = TransitiveReachIndex::new(&index);
    let graph = reach.graph();
    let type_sets: [&[&str]; 5] = [
        &["Site"],
        &["Cache", "Other"],
        &["u8", "f64"],
        &["Missing", "[u8]", "Site"],
        &["Render"],
    ];
    let mut agreed_true = 0;
    for test_index in 0..graph.all_tests.len() {
        for types in type_sets {
            let receiver_types =
                ReceiverTypes::new(types.iter().map(ToString::to_string).collect());
            let expected = types
                .iter()
                .any(|impl_type| graph.test_calls_on_type(test_index, "render", impl_type));
            assert_eq!(
                graph.test_calls_on_any_type(test_index, "render", &receiver_types),
                expected,
                "test {test_index} types {types:?}"
            );
            agreed_true += usize::from(expected);
        }
    }
    assert!(
        agreed_true >= 5,
        "fixture must resolve some receivers: {agreed_true}"
    );
    // The cases the lookup could get wrong must really resolve.
    assert!(
        graph.test_calls_on_type(2, "render", "u8"),
        "`5u8.render()`"
    );
    assert!(
        graph.test_calls_on_type(2, "render", "f64"),
        "`(-0.5f64).render()`"
    );
    assert!(
        graph.test_calls_on_type(6, "render", "Site"),
        "call text only"
    );
}

// Only the earliest test by path, line and name gets its witness built;
// the other tests with a macro edge are counted. The index lists the
// tests out of that order.
#[test]
fn macro_witness_names_the_path_first_test_and_counts_the_rest() {
    let outer = make_fn_with_body(
        "outer",
        vec![],
        "pub fn outer() {\n    call_inner!()\n}".to_string(),
    );
    let source = "macro_rules! call_inner {\n    () => { inner() };\n}".to_string();
    let index = index_with_source(
        vec![outer],
        vec![
            make_test_at("z_last", "tests/b.rs", 1, vec!["outer"]),
            make_test_at("no_edge", "tests/a.rs", 1, vec!["unrelated"]),
            make_test_at("a_later", "tests/a.rs", 9, vec!["outer"]),
            make_test_at("b_first", "tests/a.rs", 3, vec!["outer"]),
        ],
        source,
    );

    let witness = find_macro_reach_witness("inner", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.test_name.as_str(), w.test_line, w.other_test_count)),
        Some(("b_first", 3, 2))
    );
}

// The reverse walk must accept exactly the start names the forward walk
// finds an edge from: at the depth limit, around the owner, and past
// macros whose mention is only in a comment or has two definitions.
#[test]
fn macro_reachers_agree_with_the_forward_walk() {
    let invoking = |name: &str, invoked: &str| {
        make_fn_with_body(
            name,
            vec![],
            format!("fn {name}() {{\n    {invoked}!();\n}}"),
        )
    };
    let fns = vec![
        make_fn("f1", vec!["f2"]),
        make_fn("f2", vec!["f3"]),
        make_fn("f3", vec!["f4"]),
        make_fn("f4", vec!["f5"]),
        make_fn("f5", vec!["f6"]),
        make_fn("f6", vec!["f7"]),
        invoking("f7", "call_inner"),
        make_fn("g1", vec!["inner"]),
        invoking("inner", "call_inner"),
        make_fn("g2", vec!["h"]),
        make_fn("h", vec!["inner", "quiet_caller"]),
        invoking("quiet_caller", "quiet"),
        invoking("twice_caller", "twice"),
        make_fn("tw", vec!["twice_caller"]),
    ];
    let source = "macro_rules! call_inner { () => { inner() }; }\n\
                      macro_rules! quiet { () => { /* inner */ }; }\n\
                      macro_rules! twice { () => { inner() }; }\n\
                      macro_rules! twice { () => { inner() }; }\n"
        .to_string();
    let index = index_with_source(fns, Vec::new(), source);
    let reach = TransitiveReachIndex::new(&index);
    let graph = reach.graph();
    let mut names: Vec<&str> = graph.by_name.keys().copied().collect();
    names.extend(["missing", "call_inner"]);
    // Callers never start at the owner: a test's call to it is skipped.
    names.retain(|name| *name != "inner");
    names.sort_unstable();
    let mut reverse = ReachSweep::new(graph, "inner");
    let mut reached = Vec::new();
    for name in names {
        let forward = ReachSweep::new(graph, "inner").has_macro_edge(name);
        assert_eq!(reverse.reaches_owner_macro(name), forward, "{name}");
        if forward {
            reached.push(name);
        }
    }
    assert_eq!(reached, ["f3", "f4", "f5", "f6", "f7"]);
}

// #5376: existence visits only tests that call a reaching name or
// invoke an owner-mentioning macro. Noise tests that call something
// else are not candidates. The named witness is still the path-first
// of the edge tests, the rest are counted, and the forward walk runs
// once for the winning test's reaching callee, not for its noise
// callees.
#[test]
fn macro_edge_candidates_are_reaching_callers_and_direct_invokers() {
    let outer = make_fn_with_body(
        "outer",
        vec![],
        "pub fn outer() {\n    call_inner!()\n}".to_string(),
    );
    let source = "macro_rules! call_inner {\n    () => { inner() };\n}".to_string();
    let mut tests: Vec<TestFact> = (0..40)
        .map(|index| {
            make_test_at(
                &format!("noise_{index}"),
                "tests/noise.rs",
                index + 1,
                vec!["unrelated"],
            )
        })
        .collect();
    let mut via_callee = make_test_at("via_callee", "tests/a.rs", 1, vec!["outer"]);
    via_callee.calls.extend((0..20).map(|index| CallFact {
        line: 2,
        name: format!("unrelated_{index}"),
        text: format!("unrelated_{index}()").into(),
    }));
    tests.push(via_callee);
    tests.push(TestFact {
        body: "fn via_macro() {\n    call_inner!();\n}".into(),
        ..make_test_at("via_macro", "tests/b.rs", 1, vec![])
    });
    let index = index_with_source(vec![outer], tests, source);
    let reach = TransitiveReachIndex::new(&index);
    let graph = reach.graph();
    let mut sweep = ReachSweep::new(graph, "inner");
    let mut candidate_names: Vec<&str> = macro_edge_candidate_indexes(graph, &mut sweep, "inner")
        .into_iter()
        .filter_map(|index| graph.all_tests.get(index).map(|test| test.name.as_str()))
        .collect();
    candidate_names.sort_unstable();
    assert_eq!(candidate_names, ["via_callee", "via_macro"]);
    assert_eq!(graph.all_tests.len(), 42);

    let mut sweep = ReachSweep::new(graph, "inner");
    let witness = macro_reach_witness_with(graph, &mut sweep, "inner", &any_name);
    assert_eq!(
        witness.as_ref().map(|w| (
            w.test_name.as_str(),
            w.test_file.as_path(),
            w.other_test_count,
            w.entry_symbol.as_str()
        )),
        Some(("via_callee", Path::new("tests/a.rs"), 1, "outer"))
    );
    assert_eq!(
        sweep.bfs_count, 1,
        "forward walk only for the winning test's reaching callee"
    );
}

#[test]
fn interned_walk_agrees_with_the_walk_over_names() {
    let mut decode_a = make_fn("decode", vec!["left"]);
    decode_a.id = SymbolId("src/lib.rs::A::decode".to_string());
    let mut decode_b = make_fn("decode", vec!["right", "expand!"]);
    decode_b.id = SymbolId("src/lib.rs::B::decode".to_string());
    let fns = vec![
        make_fn("a1", vec!["a2", "missing"]),
        make_fn("a2", vec!["a3", "a1"]),
        make_fn("a3", vec!["a4"]),
        make_fn("a4", vec!["a5", "decode"]),
        make_fn("a5", vec!["a6"]),
        make_fn("a6", vec![]),
        decode_a,
        decode_b,
        make_fn("left", vec!["decode"]),
        make_fn("right", vec![]),
        make_fn("expand", vec!["a6"]),
    ];
    let index = index_with(fns, Vec::new());
    let reach = TransitiveReachIndex::new(&index);
    let ids = |functions: Vec<&FunctionSummary>| -> Vec<String> {
        functions.iter().map(|f| f.id.0.clone()).collect()
    };
    let mut starts: Vec<&str> = reach.graph().by_name.keys().copied().collect();
    starts.extend(["missing", "expand!"]);
    starts.sort_unstable();
    for start in starts {
        let calls = vec![CallFact {
            line: 1,
            name: start.to_string(),
            text: format!("{start}()").into(),
        }];
        for depth in 0..=7 {
            assert_eq!(
                ids(reach.functions_reached_from(&calls, depth)),
                ids(reach.functions_reached_from_by_name(&calls, depth)),
                "{start} at depth {depth}"
            );
        }
    }
    let call = |name: &str| CallFact {
        line: 1,
        name: name.to_string(),
        text: format!("{name}()").into(),
    };
    // The per-name walk visits the same functions in the same order; a name
    // the visitor settles is not visited by a later walk, and a name it does
    // not settle is.
    let from_a1 = vec![call("a1"), call("decode")];
    let mut settled = Vec::new();
    let mut visited: Vec<&FunctionSummary> = Vec::new();
    reach.for_each_unsettled_name_reached_from(&from_a1, 5, &mut settled, |named| {
        visited.extend_from_slice(named);
        named.iter().any(|function| function.name == "a2")
    });
    assert_eq!(ids(visited), ids(reach.functions_reached_from(&from_a1, 5)));
    let mut revisited: Vec<&FunctionSummary> = Vec::new();
    reach.for_each_unsettled_name_reached_from(&from_a1, 5, &mut settled, |named| {
        revisited.extend_from_slice(named);
        false
    });
    let unsettled: Vec<String> = ids(reach.functions_reached_from(&from_a1, 5))
        .into_iter()
        .filter(|id| !id.ends_with("::a2"))
        .collect();
    assert_eq!(ids(revisited), unsettled);
    // A start named twice is walked once.
    let repeated = vec![call("a1"), call("a1"), call("decode")];
    assert_eq!(
        ids(reach.functions_reached_from(&repeated, 2)),
        ids(reach.functions_reached_from_by_name(&repeated, 2)),
    );
    // Both `decode`s are followed, the macro call `expand!` names no
    // function, and the walk stops at the depth bound before `a6`.
    let a1 = vec![CallFact {
        line: 1,
        name: "a1".to_string(),
        text: "a1()".to_string().into(),
    }];
    assert_eq!(
        ids(reach.functions_reached_from(&a1, 5)),
        [
            "src/lib.rs::a1",
            "src/lib.rs::a2",
            "src/lib.rs::a3",
            "src/lib.rs::a4",
            "src/lib.rs::a5",
            "src/lib.rs::A::decode",
            "src/lib.rs::B::decode",
        ]
    );
}

#[test]
fn given_entry_path_stops_at_owner_macro_then_macro_witness_is_captured() {
    let outer = make_fn_with_body(
        "outer",
        vec![],
        "pub fn outer(a: i32, b: i32) -> i32 {\n    call_inner!(a, b)\n}".to_string(),
    );
    let source =
        "macro_rules! call_inner {\n    ($a:expr, $b:expr) => { inner($a, $b) };\n}".to_string();
    let index = index_with_source(
        vec![outer],
        vec![make_test("test_uses_outer", vec!["outer"])],
        source,
    );

    let witness = find_macro_reach_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("test_uses_outer")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("outer")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.macro_name.as_str()),
        Some("call_inner")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.macro_file.clone()),
        Some(PathBuf::from("src/lib.rs"))
    );
    assert_eq!(witness.as_ref().map(|w| w.macro_line), Some(2));
    assert_eq!(
        witness.as_ref().map(|w| w.macro_host.as_str()),
        Some("outer")
    );
}

#[test]
fn given_file_local_test_has_multiple_macro_candidates_then_first_is_stable() {
    let outer = make_fn_with_body(
        "outer",
        vec![],
        "pub fn outer() -> i32 {\n    call_inner!()\n}".to_string(),
    );
    let source = "macro_rules! call_inner {\n    () => { inner() };\n}\n\
             macro_rules! beta_inner {\n    () => { inner() };\n}"
        .to_string();
    let mut index = index_with_source(vec![outer], Vec::new(), source);
    let test = TestFact {
        body: "fn test_macro_entry() {\n    beta_inner!();\n}".into(),
        ..make_test_at("test_file_local", "tests/file_local.rs", 7, vec!["outer"])
    };
    let path = PathBuf::from("src/lib.rs");
    if let Some(mut file) = index.owned_file(&path) {
        file.tests.push(test);
        index.insert_file_only(path.clone(), file);
    }
    assert!(index.tests().is_empty());
    assert_eq!(index.files().at(&path).tests.len(), 1);

    let witness = find_macro_reach_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.test_name.as_str()),
        Some("test_file_local")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("beta_inner!")
    );
    assert_eq!(witness.as_ref().map(|w| w.other_test_count), Some(0));
}

#[test]
fn given_macro_walk_follows_helper_calls_before_macro() {
    let outer = make_fn("outer", vec!["vec!", "inner", "helper"]);
    let helper = make_fn_with_body(
        "helper",
        vec![],
        "fn helper() -> i32 {\n    call_inner!()\n}".to_string(),
    );
    let source =
        "macro_rules! call_inner {\n    () => { crate::internal::inner() };\n}".to_string();
    let index = index_with_source(
        vec![outer, helper],
        vec![make_test("test_uses_outer", vec!["outer"])],
        source,
    );

    let witness = find_macro_reach_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("outer")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.macro_host.as_str()),
        Some("helper")
    );
}

#[test]
fn given_macro_walk_exceeds_depth_or_missing_function_then_none() {
    let fn_a = make_fn("fn_a", vec!["fn_b", "missing_helper"]);
    let fn_b = make_fn("fn_b", vec!["fn_c"]);
    let fn_c = make_fn("fn_c", vec!["fn_d"]);
    let fn_d = make_fn("fn_d", vec!["fn_e"]);
    let fn_e = make_fn("fn_e", vec!["fn_f"]);
    let fn_f = make_fn_with_body(
        "fn_f",
        vec![],
        "fn fn_f() -> i32 {\n    call_inner!()\n}".to_string(),
    );
    let source = "macro_rules! call_inner {\n    () => { inner() };\n}".to_string();
    let index = index_with_source(
        vec![fn_a, fn_b, fn_c, fn_d, fn_e, fn_f],
        vec![make_test("test_too_deep", vec!["fn_a"])],
        source,
    );

    assert!(find_macro_reach_witness("inner", &index).is_none());
}

#[test]
fn given_macro_definition_does_not_name_owner_then_macro_witness_is_none() {
    let outer = make_fn_with_body(
        "outer",
        vec![],
        "pub fn outer(a: i32, b: i32) -> i32 {\n    call_other!(a, b)\n}".to_string(),
    );
    let source =
        "macro_rules! call_other {\n    ($a:expr, $b:expr) => { other($a, $b) };\n}".to_string();
    let index = index_with_source(
        vec![outer],
        vec![make_test("test_uses_outer", vec!["outer"])],
        source,
    );

    assert!(find_macro_reach_witness("inner", &index).is_none());
}

#[test]
fn given_test_calls_macro_and_owner_then_macro_witness_is_none() {
    let index = index_with_source(
        Vec::new(),
        vec![make_test("test_direct_or_macro", vec!["vec!", "inner"])],
        "macro_rules! call_inner { () => { inner() }; }".to_string(),
    );

    assert!(find_macro_reach_witness("inner", &index).is_none());
}

#[test]
fn given_test_invokes_owner_macro_directly_then_macro_witness_is_captured() {
    let source =
        "macro_rules! call_inner {\n    ($a:expr, $b:expr) => { inner($a, $b) };\n}".to_string();
    let test = TestFact {
        body: "fn test_macro_entry() {\n    call_inner!(10, 3);\n}".into(),
        ..make_test("test_macro_entry", vec![])
    };
    let index = index_with_source(Vec::new(), vec![test], source);

    let witness = find_macro_reach_witness("inner", &index);
    assert_eq!(
        witness.as_ref().map(|w| w.entry_symbol.as_str()),
        Some("call_inner!")
    );
    assert_eq!(
        witness.as_ref().map(|w| w.macro_host.as_str()),
        Some(MACRO_WITNESS_TEST_BODY_HOST)
    );
}

#[test]
fn macro_witness_pointer_uses_may_language_and_no_coverage_claim() {
    let witness = MacroReachWitness {
        test_name: "test_uses_outer".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 4,
        entry_symbol: "outer".to_string(),
        macro_name: "call_inner".to_string(),
        macro_file: PathBuf::from("src/lib.rs"),
        macro_line: 6,
        macro_host: "outer".to_string(),
        other_test_count: 1,
    };
    let pointer = macro_reach_witness_pointer(&witness);

    assert!(pointer.contains("test_uses_outer"));
    assert!(pointer.contains("tests/it.rs:4"));
    assert!(pointer.contains("outer"));
    assert!(pointer.contains("call_inner!"));
    assert!(pointer.contains("src/lib.rs:6"));
    assert!(pointer.contains("may lead here"));
    assert!(pointer.contains("and 1 other test"));
    assert!(!pointer.contains("reaches"));
    assert!(!pointer.contains("covers"));
    assert!(!pointer.contains("exercise"));
}

#[test]
fn macro_witness_pointer_reports_zero_and_plural_other_tests() {
    let mut witness = MacroReachWitness {
        test_name: "test_uses_outer".to_string(),
        test_file: PathBuf::from("tests\\it.rs"),
        test_line: 4,
        entry_symbol: "outer".to_string(),
        macro_name: "call_inner".to_string(),
        macro_file: PathBuf::from("src\\lib.rs"),
        macro_line: 6,
        macro_host: "outer".to_string(),
        other_test_count: 0,
    };
    let zero = macro_reach_witness_pointer(&witness);
    assert!(zero.contains("tests/it.rs:4"));
    assert!(zero.contains("src/lib.rs:6"));
    assert!(!zero.contains("other test"));

    witness.other_test_count = 2;
    assert!(macro_reach_witness_pointer(&witness).contains("and 2 other tests"));
}

#[test]
fn macro_reach_limitation_detail_names_edges_route_and_non_claim() {
    let witness = MacroReachWitness {
        test_name: "test_uses_outer".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 12,
        entry_symbol: "outer".to_string(),
        macro_name: "call_inner".to_string(),
        macro_file: PathBuf::from("src/lib.rs"),
        macro_line: 10,
        macro_host: "outer".to_string(),
        other_test_count: 0,
    };

    let detail = macro_reach_limitation_detail_lines(&witness, "inner");

    assert_eq!(
        detail[0],
        "limitation_last_established_edge: test `test_uses_outer` (tests/it.rs:12) -> entry `outer` -> macro `call_inner!` at src/lib.rs:10"
    );
    assert_eq!(
        detail[1],
        "limitation_first_unresolved_edge: macro `call_inner!` expansion toward owner `inner`"
    );
    assert_eq!(
        detail[2],
        "limitation_analyzer_route: analysis/rust-macro-aware-reach"
    );
    assert!(
        detail[3].starts_with("limitation_non_claim: named limitation only"),
        "{detail:?}"
    );
}

#[test]
fn direct_test_macro_limitation_detail_names_direct_macro_edge() {
    let witness = MacroReachWitness {
        test_name: "test_macro_entry".to_string(),
        test_file: PathBuf::from("tests/it.rs"),
        test_line: 4,
        entry_symbol: "call_inner!".to_string(),
        macro_name: "call_inner".to_string(),
        macro_file: PathBuf::from("tests/it.rs"),
        macro_line: 5,
        macro_host: MACRO_WITNESS_TEST_BODY_HOST.to_string(),
        other_test_count: 0,
    };

    let pointer = macro_reach_witness_pointer(&witness);
    let detail = macro_reach_limitation_detail_lines(&witness, "inner");

    assert!(pointer.contains("directly invokes macro `call_inner!`"));
    assert_eq!(
        detail[0],
        "limitation_last_established_edge: test `test_macro_entry` (tests/it.rs:4) -> direct macro `call_inner!` at tests/it.rs:5"
    );
}

#[test]
fn macro_invocation_parser_handles_delimiters_whitespace_and_invalid_bangs() {
    let invocations = macro_invocations_in_text(
        "call_inner ! (1);\narray_inner![a];\nblock_inner! { a }\nnot_macro! name\n!(missing)",
        10,
    );

    assert_eq!(
        invocations
            .iter()
            .map(|invocation| (invocation.name.as_str(), invocation.line))
            .collect::<Vec<_>>(),
        vec![("call_inner", 10), ("array_inner", 11), ("block_inner", 12),]
    );
}

#[test]
fn macro_definition_scanner_requires_boundaries_and_target_macro() {
    assert_eq!(line_macro_rules_name("macro_rules! {"), None);
    assert!(!contains_identifier("innerish", "inner"));
    assert!(!contains_identifier("outer innerish", "inner"));
    assert!(contains_identifier("outer inner", "inner"));
    assert!(!contains_identifier("inner", ""));
    assert!(!source_macro_definition_mentions_owner(
        "fn before() { inner(); }\nmacro_rules! call_inner { () => { other() }; }\nfn after() { inner(); }",
        "call_inner",
        "inner",
    ));
}

#[test]
fn identifier_runs_agree_with_contains_identifier_for_identifier_needles() {
    let texts = [
        "",
        "inner",
        "outer innerish",
        "($x:expr) => { inner($x) }",
        "r#inner + _inner + inner_ + inner2",
        "é_inner·inner\u{0}inner::Inner",
        "aaa aa a",
    ];
    let needles = [
        "inner", "Inner", "_inner", "inner2", "aa", "a", "x", "expr", "u", "0",
    ];
    for text in texts {
        for needle in needles {
            assert_eq!(
                identifier_runs(text).any(|run| run == needle),
                contains_identifier(text, needle),
                "{needle:?} in {text:?}"
            );
        }
    }
}

#[test]
fn macro_definition_scanner_fail_closes_on_duplicate_macro_names() {
    assert!(!source_macro_definition_mentions_owner(
        "macro_rules! call_inner { () => { other() }; }\n\
             macro_rules! call_inner { () => { inner() }; }",
        "call_inner",
        "inner",
    ));
}

#[test]
fn macro_definition_scanner_handles_non_brace_body_delimiters() {
    assert!(source_macro_definition_mentions_owner(
        "macro_rules! call_inner ( () => { inner() }; );\nfn after() { other(); }",
        "call_inner",
        "inner",
    ));
    assert!(source_macro_definition_mentions_owner(
        "macro_rules! call_inner [ () => { inner() }; ];\nfn after() { other(); }",
        "call_inner",
        "inner",
    ));
    assert!(!source_macro_definition_mentions_owner(
        "macro_rules! call_inner ( () => { other() }; );\nfn after() { inner(); }",
        "call_inner",
        "inner",
    ));
    assert!(!source_macro_definition_mentions_owner(
        "macro_rules! call_inner [ () => { other() }; ];\nfn after() { inner(); }",
        "call_inner",
        "inner",
    ));
}

#[test]
fn one_pass_macro_table_matches_the_per_name_scan() {
    let sources = [
        // A same-name definition nested in a counted body is skipped.
        "macro_rules! outer { () => { macro_rules! outer { () => { inner() } } } }",
        // Other macros' bodies are entered.
        "macro_rules! host { () => { macro_rules! guest { () => { inner() } } } }\n\
             macro_rules! guest { () => {} }",
        // A definition with no body is counted but stops nothing.
        "macro_rules! bare;\nmacro_rules! bare { () => { inner() } }",
        // A name that ends in the marker text, and an empty name.
        "macro_rules! xmacro_rules! { () => {} }\nmacro_rules! (oops)\n\
             macro_rules! after { [] => [ inner() ] }",
        // Unbalanced body, then a nested same name after a closed one.
        "macro_rules! a { () => { macro_rules! a ( ) } }\nmacro_rules! a { ",
        // A nested same name with no body, and a nested one whose `(`
        // range runs past the outer body's end.
        "macro_rules! b { macro_rules! b; }\nmacro_rules! b { inner() }",
        "macro_rules! c { macro_rules! c ( } ) }\nmacro_rules! c { inner() }",
        "",
    ];
    for source in sources {
        let mut bodies = Vec::new();
        let mut table: HashMap<&str, Vec<Option<&str>>> = HashMap::new();
        add_macro_definitions(source, &mut bodies, &mut table);
        let names: BTreeSet<&str> = macro_definition_markers(source)
            .iter()
            .map(|definition| definition.name)
            .chain(["inner", "missing"])
            .collect();
        for name in names {
            assert_eq!(
                table.get(name).cloned().unwrap_or_default(),
                macro_definitions_named(source, name),
                "{name} in {source:?}"
            );
        }
    }
    // The nested same-name case really is one entry, so a table that
    // counts every marker fails above.
    let mut table = HashMap::new();
    add_macro_definitions(sources[0], &mut Vec::new(), &mut table);
    assert_eq!(table.get("outer").map(Vec::len), Some(1));
}

/// The removed per-callee forward walk, kept as the reference the reverse
/// sweep must match.
fn forward_reaches(index: &RustIndex, start: &str, owner: &str) -> bool {
    let mut by_name: HashMap<&str, Vec<&FunctionSummary>> = HashMap::new();
    for function in index
        .files()
        .values()
        .flat_map(|file| file.functions.iter())
    {
        if !function.source_role.is_evidence_role() {
            by_name
                .entry(function.name.as_str())
                .or_default()
                .push(function);
        }
    }
    let mut queue: VecDeque<(&str, usize)> = VecDeque::from([(start, 1)]);
    let mut visited: HashSet<&str> = HashSet::from([start]);
    while let Some((name, depth)) = queue.pop_front() {
        if depth > MAX_TRANSITIVE_DEPTH {
            continue;
        }
        for function in by_name.get(name).into_iter().flatten() {
            for call in &function.calls {
                if is_macro_call(&call.name) {
                    continue;
                }
                if call.name == owner {
                    return true;
                }
                if visited.insert(call.name.as_str()) {
                    queue.push_back((call.name.as_str(), depth + 1));
                }
            }
        }
    }
    false
}

// The older name-only controls have no same-named container candidate;
// only the new kind distinction requires a parsed assertion source scope.
fn pins_other_without_container_candidate(
    reach: &OwnerReach<'_, '_>,
    owner: &FunctionSummary,
    text: &str,
) -> bool {
    let test = make_test("contract", Vec::new());
    let assertion = OracleFact {
        line: 1,
        text: text.to_string(),
        kind: crate::domain::OracleKind::ExactValue,
        strength: crate::domain::OracleStrength::Strong,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    };
    reach.assertion_pins_other_function(owner, &test, &assertion, text)
}

#[test]
fn an_assertion_on_another_indexed_function_pins_that_function_not_the_owner() {
    // #11552: `reduce` is indexed and has no path to `consume`, so an
    // assertion reading `reduce(..)` is that function's result. Calling
    // the owner or anything that reaches it, or calling no indexed
    // function at all, leaves the assertion unattributed.
    let index = index_with(
        vec![
            make_fn("consume", vec!["reduce"]),
            make_fn("consume_bridge", vec!["consume"]),
            make_fn("reduce", vec![]),
        ],
        Vec::new(),
    );
    let reach_index = TransitiveReachIndex::new(&index);
    let reach = reach_index.owner_reach("consume");
    let owner = make_fn("consume", Vec::new());
    assert!(pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(reduce(2500), Reduction::Over(Duration::from_millis(15)))"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(consume(1), true)"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert!(consume_bridge(1))"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(reduce(1), consume_bridge(1).into())"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert!(matches!(x, Reduction::Over(1)))"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(Duration::from_millis(5), x)"
    ));
}

#[test]
fn an_assertion_calling_through_a_macro_hop_to_the_owner_is_not_another_function() {
    // #11552: `outer` reaches `consume` only through `run!`, whose body
    // names it, so the name walk misses the edge. A function that invokes
    // that macro must still count as a possible way to the owner, as must
    // a caller of a macro with no readable body.
    let index = index_with_source(
        vec![
            make_fn("consume", vec![]),
            make_fn("outer", vec!["run!"]),
            make_fn("outer_of_opaque", vec!["opaque!"]),
            make_fn("leaf", vec![]),
        ],
        Vec::new(),
        "macro_rules! run { () => { consume() }; }\nmacro_rules! opaque;".to_string(),
    );
    let reach_index = TransitiveReachIndex::new(&index);
    let reach = reach_index.owner_reach("consume");
    let owner = make_fn("consume", Vec::new());
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(outer(), 1)"
    ));
    assert!(!pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(outer_of_opaque(), 1)"
    ));
    assert!(pins_other_without_container_candidate(
        &reach,
        &owner,
        "assert_eq!(leaf(), 1)"
    ));
}

#[test]
fn test_may_reach_owner_by_name_unknown_call_or_implicit_dispatch() {
    // #6297: `from_str` has no path to `seconds`, so a test calling only
    // it and a constructor cannot run the owner; a wrapper, an unindexed
    // lower-case call, or an owner behind `Display::fmt` (reached through
    // `format!` with no call fact, #20090: when the test can run it) may.
    let plain = index_with(
        vec![
            make_fn("seconds", vec![]),
            make_fn("seconds_bridge", vec!["seconds"]),
            make_fn("from_str", vec![]),
        ],
        Vec::new(),
    );
    let plain_reach = TransitiveReachIndex::new(&plain);
    let reach = plain_reach.owner_reach("seconds");
    assert!(!reach.test_has_known_implicit_dispatch(
        &make_fn("seconds", vec![]),
        &make_test("t", Vec::new())
    ));
    assert!(!reach.test_may_reach(&make_test("t", vec!["from_str", "Ok"])));
    assert!(!reach.test_may_reach(&make_test("t", Vec::new())));
    assert!(reach.test_may_reach(&make_test("t", vec!["seconds_bridge"])));
    assert!(reach.test_may_reach(&make_test("t", vec!["seconds"])));
    assert!(reach.test_may_reach(&make_test("t", vec!["to_string"])));
    // The test's own `fn` line is not a call.
    let mut own = make_test("from_str_fortnight", vec!["from_str"]);
    own.calls.push(CallFact {
        line: 1,
        name: "from_str_fortnight".to_string(),
        text: "fn from_str_fortnight() {".to_string().into(),
    });
    assert!(!reach.test_may_reach(&own));

    let display = index_with(
        vec![
            make_fn("seconds", vec![]),
            make_fn("fmt", vec!["seconds"]),
            make_fn("from_str", vec![]),
        ],
        Vec::new(),
    );
    let display_reach = TransitiveReachIndex::new(&display);
    assert!(
        !display_reach
            .owner_reach("seconds")
            .test_has_known_implicit_dispatch(
                &make_fn("seconds", vec![]),
                &make_test("t", Vec::new())
            )
    );
    assert!(
        display_reach
            .owner_reach("seconds")
            .test_may_reach(&make_test("t", Vec::new()))
    );
    // The changed arm sits inside `fmt` itself.
    assert!(
        display_reach
            .owner_reach("fmt")
            .test_may_reach(&make_test("t", Vec::new()))
    );
    assert!(
        !display_reach
            .owner_reach("from_str")
            .test_may_reach(&make_test("t", Vec::new()))
    );

    // A free or inherent `fmt`/`clone` is not implicitly dispatched.
    let mut free_fmt = make_fn("fmt", vec!["seconds"]);
    free_fmt.item.container = FunctionContainer::Free;
    let mut inherent_clone = make_fn("clone", vec!["seconds"]);
    inherent_clone.item.container = FunctionContainer::Inherent {
        self_ty: "Unit".to_string(),
    };
    let named_only = index_with(
        vec![make_fn("seconds", vec![]), free_fmt, inherent_clone],
        Vec::new(),
    );
    let named_reach = TransitiveReachIndex::new(&named_only);
    assert!(
        !named_reach
            .owner_reach("seconds")
            .test_has_known_implicit_dispatch(
                &make_fn("seconds", vec![]),
                &make_test("t", Vec::new())
            )
    );
    assert!(
        !named_reach
            .owner_reach("seconds")
            .test_may_reach(&make_test("t", Vec::new()))
    );
    let mut trait_fmt = make_fn("fmt", vec!["seconds"]);
    trait_fmt.item.container = FunctionContainer::TraitImpl {
        trait_path: "fmt::Display".to_string(),
        self_ty: "Unit".to_string(),
        impl_generics: None,
    };
    let trait_only = index_with(vec![make_fn("seconds", vec![]), trait_fmt], Vec::new());
    assert!(
        !TransitiveReachIndex::new(&trait_only)
            .owner_reach("seconds")
            .test_has_known_implicit_dispatch(
                &make_fn("seconds", vec![]),
                &make_test("t", Vec::new())
            )
    );
    // #20090: an owner behind `Display::fmt` runs only when the test can run
    // that `fmt`. A test that names no impl self type and calls nothing does
    // not; one that formats a `Unit` may.
    assert!(
        !TransitiveReachIndex::new(&trait_only)
            .owner_reach("seconds")
            .test_may_reach(&make_test("t", Vec::new()))
    );
    let mut formats_unit = make_test("t", Vec::new());
    formats_unit.body = "let u = Unit(3);\nlet _ = format!(\"{}\", u);"
        .to_string()
        .into();
    assert!(
        TransitiveReachIndex::new(&trait_only)
            .owner_reach("seconds")
            .test_may_reach(&formats_unit)
    );
}

#[test]
fn unindexed_call_reaches_only_a_trait_reachable_owner() {
    // #17469: std code (`iter`, `sum`, a derived `default`) never names an
    // inherent crate function, so an unindexed call may run the owner only
    // when a trait method leads to it.
    let mut eb = make_fn("eb", vec![]);
    eb.item.container = FunctionContainer::Inherent {
        self_ty: "Size".to_string(),
    };
    let inherent = index_with(vec![eb.clone()], Vec::new());
    let inherent_reach = TransitiveReachIndex::new(&inherent);
    let reach = inherent_reach.owner_reach("eb");
    assert!(!reach.test_may_reach(&make_test("t", vec!["iter", "default", "to_string"])));
    assert!(reach.test_may_reach(&make_test("t", vec!["eb"])));

    let mut sum = make_fn("sum", vec!["eb"]);
    sum.item.container = FunctionContainer::TraitImpl {
        trait_path: "iter::Sum<Size>".to_string(),
        self_ty: "Size".to_string(),
        impl_generics: None,
    };
    let via_trait = index_with(vec![eb, sum], Vec::new());
    assert!(
        TransitiveReachIndex::new(&via_trait)
            .owner_reach("eb")
            .test_may_reach(&make_test("t", vec!["iter"]))
    );
}

fn legacy_named_caller_accepts_call(
    owner_name: &str,
    reaching: &std::collections::HashSet<&str>,
    call: &CallFact,
    test: &TestFact,
) -> bool {
    let name = call.name.as_str();
    (name == owner_name || reaching.contains(name))
        && !super::is_macro_call(name)
        && !super::test_call_is_own_fn_declaration(test, call)
}

fn legacy_may_reach_accepts_call(
    owner_name: &str,
    reaching: &std::collections::HashSet<&str>,
    call: &CallFact,
    test: &TestFact,
    production_indexed: bool,
    trait_dispatch_reachable: bool,
    callee_is_indexed_test: bool,
) -> bool {
    let name = call.name.as_str();
    !super::is_macro_call(name)
        && !super::test_call_is_own_fn_declaration(test, call)
        && (name == owner_name
            || reaching.contains(name)
            || (!production_indexed
                && name.starts_with(|character: char| {
                    character.is_ascii_lowercase() || character == '_'
                })
                && (trait_dispatch_reachable || callee_is_indexed_test)))
}

fn legacy_named_owner_path_accepts_call(
    owner_name: &str,
    reaching: &std::collections::HashSet<&str>,
    call: &CallFact,
    test: &TestFact,
) -> bool {
    let name = call.name.as_str();
    !super::is_macro_call(name)
        && !super::test_call_is_own_fn_declaration(test, call)
        && (name == owner_name || reaching.contains(name))
}

#[test]
fn reach_kind_taxonomy_matches_legacy_call_predicates() {
    use super::reach_kind::{
        ReachKind, reach_kind_counts_for_may_reach, reach_kind_counts_for_named_caller_ranking,
        reach_kind_counts_for_named_owner_path, reach_kind_for_test_call,
    };

    let owner = "compute";
    let mut reaching = std::collections::HashSet::new();
    reaching.insert("wrapper");

    let test = make_test("t1", Vec::new());
    let cases = [
        CallFact {
            line: 1,
            name: owner.to_string(),
            text: "compute()".into(),
        },
        CallFact {
            line: 2,
            name: "wrapper".to_string(),
            text: "wrapper()".into(),
        },
        CallFact {
            line: 3,
            name: "from_str".to_string(),
            text: "from_str()".into(),
        },
        CallFact {
            line: 4,
            name: "parse".to_string(),
            text: "parse()".into(),
        },
        CallFact {
            line: 5,
            name: "assert_eq!".to_string(),
            text: "assert_eq!(1, 1)".into(),
        },
        CallFact {
            line: 6,
            name: "t1".to_string(),
            text: "fn t1() {".into(),
        },
        CallFact {
            line: 7,
            name: "Ok".to_string(),
            text: "Ok(())".into(),
        },
    ];

    for call in &cases {
        for trait_dispatch_reachable in [false, true] {
            for callee_is_indexed_test in [false, true] {
                let production_indexed = call.name != "parse" && call.name != "Ok";
                let kind = reach_kind_for_test_call(owner, &reaching, call, &test, |name| {
                    production_indexed && name != "parse"
                });
                assert_eq!(
                    reach_kind_counts_for_named_caller_ranking(kind),
                    legacy_named_caller_accepts_call(owner, &reaching, call, &test),
                    "named-caller parity for {}",
                    call.name
                );
                assert_eq!(
                    reach_kind_counts_for_may_reach(
                        kind,
                        trait_dispatch_reachable,
                        callee_is_indexed_test
                    ),
                    legacy_may_reach_accepts_call(
                        owner,
                        &reaching,
                        call,
                        &test,
                        production_indexed && call.name != "parse",
                        trait_dispatch_reachable,
                        callee_is_indexed_test
                    ),
                    "may-reach parity for {}",
                    call.name
                );
                assert_eq!(
                    reach_kind_counts_for_named_owner_path(kind),
                    legacy_named_owner_path_accepts_call(owner, &reaching, call, &test),
                    "named-path parity for {}",
                    call.name
                );
            }
        }
    }

    assert_eq!(
        reach_kind_for_test_call(owner, &reaching, &cases[0], &test, |_| true),
        ReachKind::DirectOwner
    );
    assert_eq!(
        reach_kind_for_test_call(owner, &reaching, &cases[3], &test, |_| false),
        ReachKind::UnindexedLowercaseOrUnderscore
    );
    assert!(!reach_kind_counts_for_named_caller_ranking(
        ReachKind::UnindexedLowercaseOrUnderscore
    ));
    assert!(reach_kind_counts_for_may_reach(
        ReachKind::UnindexedLowercaseOrUnderscore,
        true,
        false
    ));
}

#[test]
fn reach_kind_owner_callers_and_may_reach_disagree_on_unindexed_calls() {
    let plain = index_with(
        vec![
            make_fn("seconds", vec![]),
            make_fn("seconds_bridge", vec!["seconds"]),
            make_fn("from_str", vec![]),
        ],
        Vec::new(),
    );
    let plain_index = TransitiveReachIndex::new(&plain);
    let callers = plain_index.owner_callers("seconds");
    let reach = plain_index.owner_reach("seconds");
    let wrapper = make_test("wrapper_test", vec!["seconds_bridge"]);
    assert!(callers.test_calls_owner_or_caller(&wrapper));
    assert!(reach.test_may_reach(&wrapper));
    let direct = make_test("direct_test", vec!["seconds"]);
    assert!(callers.test_calls_owner_or_caller(&direct));
    assert!(reach.test_may_reach(&direct));
    let unindexed = make_test("unindexed_test", vec!["to_string"]);
    assert!(!callers.test_calls_owner_or_caller(&unindexed));
    assert!(reach.test_may_reach(&unindexed));
    let unrelated_indexed = make_test("other_test", vec!["from_str"]);
    assert!(!callers.test_calls_owner_or_caller(&unrelated_indexed));
    assert!(!reach.test_may_reach(&unrelated_indexed));

    let macro_test = make_test("macro_test", vec!["assert_eq!"]);
    assert!(!callers.test_calls_owner_or_caller(&macro_test));
    assert!(!reach.test_may_reach(&macro_test));

    let mut own = make_test("from_str_fortnight", vec!["from_str"]);
    own.calls.push(CallFact {
        line: 1,
        name: "from_str_fortnight".to_string(),
        text: "fn from_str_fortnight() {".into(),
    });
    assert!(!callers.test_calls_owner_or_caller(&own));
    assert!(!reach.test_may_reach(&own));

    let inherent = index_with(
        vec![{
            let mut eb = make_fn("eb", vec![]);
            eb.item.container = FunctionContainer::Inherent {
                self_ty: "Size".to_string(),
            };
            eb
        }],
        Vec::new(),
    );
    let inherent_index = TransitiveReachIndex::new(&inherent);
    let inherent_reach = inherent_index.owner_reach("eb");
    assert!(!inherent_reach.test_may_reach(&make_test("t", vec!["iter"])));
}

#[test]
fn known_implicit_dispatch_requires_this_tests_receiver() {
    let mut next = make_fn("next", vec!["record"]);
    next.item.container = FunctionContainer::TraitImpl {
        trait_path: "Iterator".to_string(),
        self_ty: "Counter".to_string(),
        impl_generics: None,
    };
    let owner = make_fn("record", vec![]);
    let index = index_with(vec![owner.clone(), next.clone()], Vec::new());
    let graph = TransitiveReachIndex::new(&index);
    let reach = graph.owner_reach("record");
    for (body, expected) in [
        ("let c = Counter { sink: 0 }; for _ in c {}", true),
        ("let c = Counter { sink: 0 }; for\n _ in c {}", true),
        ("let c = Counter { sink: 0 }; c.for_each(|_| {});", true),
        (
            "let c = Counter { sink: 0 }; while c.next().is_some() {}",
            true,
        ),
        ("let c = Counter { sink: 0 };", false),
        (
            "let c = Other { sink: Counter { sink: 0 } }; for _ in c {}",
            false,
        ),
        (
            "let c = Counter { sink: 0 }; let c = Other {}; for _ in c {}",
            false,
        ),
        ("for _ in c {} let c = Counter { sink: 0 };", false),
        (
            "let c = Other {}; let note = \"for _ in Counter {}\";",
            false,
        ),
    ] {
        let mut test = make_test("observer", Vec::new());
        test.body = body.into();
        assert_eq!(
            reach.test_has_known_implicit_dispatch(&owner, &test),
            expected,
            "{body}"
        );
        let direct = graph.owner_reach("next");
        assert_eq!(
            direct.test_has_known_implicit_dispatch(&next, &test),
            expected,
            "{body}"
        );
    }
    let mut test = make_test("observer", Vec::new());
    test.body = "let c = Counter {}; for _ in c {}".into();
    let ambiguous = index_with(
        vec![owner.clone(), next, make_fn("next", vec![])],
        Vec::new(),
    );
    assert!(
        !TransitiveReachIndex::new(&ambiguous)
            .owner_reach("record")
            .test_has_known_implicit_dispatch(&owner, &test)
    );
}

#[test]
fn reverse_reach_set_matches_the_forward_walk_from_every_name() {
    // A five-hop chain (in range), a six-hop chain (out of range), a
    // cycle, a macro edge, a duplicate name, and an edge into the owner
    // from beyond the owner itself.
    let fns = vec![
        make_fn("a1", vec!["a2"]),
        make_fn("a2", vec!["a3"]),
        make_fn("a3", vec!["a4"]),
        make_fn("a4", vec!["a5"]),
        make_fn("a5", vec!["owner"]),
        make_fn("b1", vec!["b2"]),
        make_fn("b2", vec!["a1"]),
        make_fn("c1", vec!["c2"]),
        make_fn("c2", vec!["c1", "a4"]),
        make_fn("m1", vec!["owner!", "vec!"]),
        make_fn("dup", vec!["nothing"]),
        make_fn("dup", vec!["a5"]),
        make_fn("owner", vec!["after"]),
        make_fn("after", vec!["owner"]),
    ];
    let index = index_with(fns, vec![make_test("t", vec!["b1"])]);
    let graph = ReachGraph::build(&index);
    let reaching = graph.names_reaching("owner");
    let names = [
        "a1", "a2", "a3", "a4", "a5", "b1", "b2", "c1", "c2", "m1", "dup", "after", "nothing",
    ];
    for name in names {
        assert_eq!(
            reaching.contains(name),
            forward_reaches(&index, name, "owner"),
            "{name}"
        );
    }
    // Discriminating: a1 is five hops out, b2 six, b1 seven.
    assert!(reaching.contains("a1"));
    assert!(!reaching.contains("b2"));
    assert!(!reaching.contains("m1"));
    assert!(reaching.contains("dup"));
}

#[test]
fn transitive_reach_limit_kind_names_integration_test_path() {
    assert_eq!(
        transitive_reach_limit_kind(Path::new("tests/version_req.rs")),
        StaticLimitKind::RustIntegrationPublicApiPathUnresolved
    );
    assert_eq!(
        transitive_reach_limit_kind(Path::new("src/lib.rs")),
        StaticLimitKind::RustTransitiveReachUnresolved
    );
}

#[test]
fn macro_reach_limit_kind_names_direct_test_body_macro_path() {
    assert_eq!(
        macro_reach_limit_kind(MACRO_WITNESS_TEST_BODY_HOST),
        StaticLimitKind::RustMacroWrappedTestCallUnresolved
    );
    assert_eq!(
        macro_reach_limit_kind("outer"),
        StaticLimitKind::RustMacroReachUnresolved
    );
}

#[test]
fn is_macro_call_detects_bang_in_name() {
    assert!(is_macro_call("vec!"));
    assert!(is_macro_call("format!"));
    assert!(is_macro_call("assert!"));
    assert!(!is_macro_call("outer"));
    assert!(!is_macro_call("inner"));
    assert!(!is_macro_call(""));
}

#[test]
fn wire_message_contains_honest_may_language_and_no_coverage_claim() {
    assert!(RUST_TRANSITIVE_REACH_MESSAGE.contains("may"));
    assert!(RUST_TRANSITIVE_REACH_MESSAGE.contains("not a coverage assessment"));
    assert!(!RUST_TRANSITIVE_REACH_MESSAGE.contains("reaches the change"));
    assert!(!RUST_TRANSITIVE_REACH_MESSAGE.contains("covers"));
    assert!(!RUST_TRANSITIVE_REACH_MESSAGE.contains("tested"));
}

/// A proc-macro crate `derive/src/lib.rs` whose `derive_error` expands
/// `#[derive(Error)]` and calls `expand`, which calls the owner `fmt_impl`;
/// a test file `tests/it.rs` with `test_source` whose test calls nothing
/// that reaches the owner.
fn derive_index(test_source: &str) -> RustIndex {
    derive_index_with(test_source, Vec::new(), Vec::new())
}

fn derive_index_with(
    test_source: &str,
    extra_tests: Vec<TestFact>,
    other_functions: Vec<FunctionSummary>,
) -> RustIndex {
    let proc_macro_source = "#[proc_macro_derive(Error, attributes(error))]\n\
                                 pub fn derive_error(input: TokenStream) -> TokenStream {\n\
                                     expand(input)\n\
                                 }\n"
    .to_string();
    let mut derive_error = make_fn("derive_error", vec!["expand"]);
    derive_error.file = PathBuf::from("derive/src/lib.rs");
    // Rust call facts also record the function's own declaration line.
    derive_error.calls.insert(
        0,
        CallFact {
            line: 2,
            name: "derive_error".to_string(),
            text: "pub fn derive_error(input: TokenStream) -> TokenStream {"
                .to_string()
                .into(),
        },
    );
    let mut expand = make_fn("expand", vec!["fmt_impl"]);
    expand.file = PathBuf::from("derive/src/lib.rs");
    let test = make_test_at(
        "test_display",
        "tests/it.rs",
        3,
        vec!["assert", "to_string"],
    );
    let file = |path: &str, functions: Vec<FunctionSummary>, source: String| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                functions,
                tests: Vec::new(),
                returns: Vec::new(),
                literals: Vec::new(),
                probe_shapes: Vec::new(),
                used_lexical_fallback: false,
                module_declarations: Vec::new(),
                unresolved_property_macros: Vec::new(),
                verus_guard_facts: Vec::new(),
                role_provenance: Default::default(),
                source: source.into(),
                item_scopes: None,
                macro_candidates: None,
                external_docs: None,
                constant_syntax: None,
            },
        )
    };
    let files: BTreeMap<PathBuf, FileFacts> = [
        file(
            "derive/src/lib.rs",
            vec![derive_error, expand],
            proc_macro_source,
        ),
        file("tests/it.rs", Vec::new(), test_source.to_string()),
        file("src/other.rs", other_functions, String::new()),
    ]
    .into_iter()
    .collect();
    RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files,
        tests: std::iter::once(test).chain(extra_tests).collect(),
        functions: Vec::new(),
        workspace_authority: None,
        ..Default::default()
    })
}

// #6924: a test whose file applies `#[derive(Error)]` runs the proc-macro
// function that expands it, so the witness names the derive and its
// expanding function rather than reporting no test path.
#[test]
fn derive_applied_in_test_file_witnesses_its_proc_macro_function() {
    let index = derive_index(
        "use thiserror::Error;\n#[test]\nfn test_display() {\n    \
             #[derive(Error, Debug)]\n    #[error(\"x\")]\n    struct E;\n}\n",
    );

    let witness = find_transitive_witness("fmt_impl", &index);

    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.entry_symbol.as_str(), w.via_derive.as_deref())),
        Some(("derive_error", Some("Error")))
    );
    let pointer = witness
        .as_ref()
        .map(transitive_reach_witness_pointer)
        .unwrap_or_default();
    assert!(pointer.contains("applies `#[derive(Error)]`, expanded by `derive_error`"));
    assert!(pointer.contains("may lead here"));
}

// #14970: a test file applying two reaching derives offers its closest
// one. `Alpha` expands through `derive_alpha -> a1 -> a2 -> fmt_impl`
// (3 hops), `Zulu` through `derive_zulu -> fmt_impl` (1 hop). Name order
// alone would keep `Alpha`.
#[test]
fn a_file_applying_two_derives_offers_the_one_closest_to_the_owner() {
    let proc_macro_source = "#[proc_macro_derive(Alpha)]\n\
                                 pub fn derive_alpha(input: TokenStream) -> TokenStream {\n\
                                     a1(input)\n\
                                 }\n\
                                 #[proc_macro_derive(Zulu)]\n\
                                 pub fn derive_zulu(input: TokenStream) -> TokenStream {\n\
                                     fmt_impl(input)\n\
                                 }\n";
    let at = |name: &str, calls: Vec<&str>, line: usize| {
        let mut function = make_fn(name, calls);
        function.file = PathBuf::from("derive/src/lib.rs");
        function.start_line = line;
        function.end_line = line + 2;
        function
    };
    let derive_functions = vec![
        at("derive_alpha", vec!["a1"], 2),
        at("derive_zulu", vec!["fmt_impl"], 6),
        at("a1", vec!["a2"], 20),
        at("a2", vec!["fmt_impl"], 30),
    ];
    let file = |path: &str, functions: Vec<FunctionSummary>, source: String| {
        (
            PathBuf::from(path),
            FileFacts {
                path: PathBuf::from(path),
                functions,
                tests: Vec::new(),
                returns: Vec::new(),
                literals: Vec::new(),
                probe_shapes: Vec::new(),
                used_lexical_fallback: false,
                module_declarations: Vec::new(),
                unresolved_property_macros: Vec::new(),
                verus_guard_facts: Vec::new(),
                role_provenance: Default::default(),
                source: source.into(),
                item_scopes: None,
                macro_candidates: None,
                external_docs: None,
                constant_syntax: None,
            },
        )
    };
    let files: BTreeMap<PathBuf, FileFacts> = [
        file(
            "derive/src/lib.rs",
            derive_functions,
            proc_macro_source.to_string(),
        ),
        file(
            "tests/it.rs",
            Vec::new(),
            "#[test]\nfn test_display() {\n    #[derive(Alpha, Zulu)]\n    struct E;\n}\n"
                .to_string(),
        ),
    ]
    .into_iter()
    .collect();
    let index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        files,
        tests: vec![make_test_at(
            "test_display",
            "tests/it.rs",
            2,
            vec!["assert"],
        )],
        functions: Vec::new(),
        workspace_authority: None,
        ..Default::default()
    });

    let witness = find_transitive_witness("fmt_impl", &index);
    assert_eq!(
        witness
            .as_ref()
            .map(|w| (w.entry_symbol.as_str(), w.via_derive.as_deref())),
        Some(("derive_zulu", Some("Zulu")))
    );

    // A refused nearer derive does not hide an admitted farther one in
    // the same file.
    let reach = TransitiveReachIndex::new(&index);
    let admitted = reach
        .transitive_witness_admitted("fmt_impl", &|_: &Path, entry: &str| entry != "derive_zulu");
    assert_eq!(
        admitted
            .as_ref()
            .map(|w| (w.entry_symbol.as_str(), w.via_derive.as_deref())),
        Some(("derive_alpha", Some("Alpha")))
    );
}

// Any call witness outranks a derive witness, even from a test whose file
// sorts later: a call fact backs it, while a derive is file-wide.
#[test]
fn a_call_witness_outranks_a_derive_witness() {
    let index = derive_index_with(
        "#[derive(Error)]\nstruct E;\n",
        vec![make_test_at("test_expand", "tests/z.rs", 1, vec!["expand"])],
        Vec::new(),
    );

    let witness = find_transitive_witness("fmt_impl", &index);

    assert_eq!(
        witness.map(|w| (
            w.test_name,
            w.entry_symbol,
            w.via_derive,
            w.other_test_count
        )),
        Some(("test_expand".to_string(), "expand".to_string(), None, 1))
    );
}

// Negative: a same-named function in another file that reaches the owner
// does not lend reach to the annotated derive function, which does not,
// either by name or through the annotated function's own declaration
// fact.
#[test]
fn a_same_named_function_elsewhere_does_not_lend_the_derive_reach() {
    let mut other = make_fn("derive_error", vec!["other_owner"]);
    other.file = PathBuf::from("src/other.rs");
    let index = derive_index_with("#[derive(Error)]\nstruct E;\n", Vec::new(), vec![other]);

    assert!(find_transitive_witness("other_owner", &index).is_none());
}

// Path-qualified derives name the last segment, the macro's own name.
#[test]
fn path_qualified_derive_is_matched_by_its_last_segment() {
    let index = derive_index("#[derive(Debug, thiserror::Error)]\nstruct E;\n");

    let witness = find_transitive_witness("fmt_impl", &index);

    assert_eq!(
        witness.and_then(|w| w.via_derive),
        Some("Error".to_string())
    );
}

// Negative: a file that derives only other names, or applies the derive
// under `cfg_attr`, or names it in a comment or string, gets no witness.
#[test]
fn unapplied_or_conditional_derive_gives_no_witness() {
    for source in [
        "#[derive(Debug, Clone)]\nstruct E;\n",
        "#[cfg_attr(feature = \"std\", derive(Error))]\nstruct E;\n",
        "// #[derive(Error)]\nconst S: &str = \"#[derive(Error)]\";\n",
    ] {
        assert!(
            find_transitive_witness("fmt_impl", &derive_index(source)).is_none(),
            "{source}"
        );
    }
}

// #6932: a file-wide derive scan must bind each `#[derive(Name)]` to its
// item and ignore inactive shapes Devin's #6930 review named.
#[test]
fn derive_false_witness_shapes_give_no_witness() {
    for source in [
        "#[cfg(any())]\n#[derive(Error)]\nstruct Disabled;\n",
        "#[derive(Error)]\n#[cfg(any())]\nstruct AlsoDisabled;\n",
        "const INERT: &str = stringify!(#[derive(Error)]);\n",
        "fn inert() {\n    let _ = stringify!(#[derive(Error)]);\n}\n",
        "#[cfg(any())]\nmod disabled {\n    #[derive(Error)]\n    struct Inner;\n}\n",
        "macro_rules! unused {\n    () => { #[derive(Error)] struct E; };\n}\n\
             #[test]\nfn smoke() {}\n",
    ] {
        assert!(
            find_transitive_witness("fmt_impl", &derive_index(source)).is_none(),
            "{source}"
        );
    }
}

#[test]
fn derive_names_ignore_inactive_items_but_keep_active_ones() {
    let source = "#[derive(Error)]\nstruct Active;\n\
                      #[cfg(any())]\n#[derive(Error)]\nstruct Disabled;\n\
                      const INERT: &str = stringify!(#[derive(Error)]);\n";
    assert_eq!(derive_names(source), vec!["Error".to_string()]);
}

#[test]
fn derive_on_pub_items_still_counts_for_the_file() {
    for source in [
        "#[derive(Error)]\npub struct E;\n",
        "#[derive(Error)]\npub(crate) enum E { A }\n",
        "#[derive(Error)]\npub(super) union E { f: u8 }\n",
    ] {
        assert_eq!(derive_names(source), vec!["Error".to_string()], "{source}");
        assert_eq!(
            find_transitive_witness("fmt_impl", &derive_index(source)).and_then(|w| w.via_derive),
            Some("Error".to_string()),
            "{source}"
        );
    }
}

#[test]
fn derive_inside_a_test_body_still_counts_for_the_file() {
    let index = derive_index(
        "#[test]\nfn test_display() {\n    #[cfg(any())]\n    #[derive(Error)]\n    struct Disabled;\n    \
             #[derive(Error, Debug)]\n    #[error(\"x\")]\n    struct Active;\n}\n",
    );
    assert_eq!(
        find_transitive_witness("fmt_impl", &index).and_then(|w| w.via_derive),
        Some("Error".to_string())
    );
}

// Negative: the derive's function must reach the owner; an unrelated
// owner gets no witness even though the file applies the derive.
#[test]
fn derive_whose_function_does_not_reach_the_owner_gives_no_witness() {
    let index = derive_index("#[derive(Error)]\nstruct E;\n");

    assert!(find_transitive_witness("unrelated_owner", &index).is_none());
}

// A non-ASCII identifier between the attribute and its `fn` is skipped
// byte-wise instead of slicing inside the character.
#[test]
fn proc_macro_derive_entries_skip_a_non_ascii_identifier() {
    let source = "#[proc_macro_derive(Error)]\n#[cfg_attr(any(), naïve)]\n\
                      pub fn derive_error(input: TokenStream) -> TokenStream { input }\n";

    assert_eq!(
        proc_macro_derive_entries(source),
        vec![("Error".to_string(), "derive_error".to_string(), 1)]
    );
}

// End to end through the real syntax adapter: the proc-macro crate's
// facts, including each function's own declaration fact, and a test file
// that applies the derive inside its body.
#[test]
fn derive_witness_through_the_real_syntax_adapter() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let files = [
        (
            PathBuf::from("derive/src/lib.rs"),
            "use proc_macro::TokenStream;\n\
                 #[proc_macro_derive(Error, attributes(error))]\n\
                 pub fn derive_error(input: TokenStream) -> TokenStream {\n    expand(input)\n}\n\
                 fn expand(input: TokenStream) -> TokenStream {\n    fmt_impl(input)\n}\n\
                 fn fmt_impl(input: TokenStream) -> TokenStream {\n    input\n}\n",
        ),
        (
            PathBuf::from("tests/display.rs"),
            "use thiserror::Error;\n\
                 #[test]\nfn display() {\n    #[derive(Error, Debug)]\n    #[error(\"x\")]\n    struct E;\n    \
                 assert_eq!(E.to_string(), \"x\");\n}\n",
        ),
    ];
    let adapter = RaRustSyntaxAdapter;
    let mut index = RustIndex::default();
    for (path, source) in &files {
        let facts = adapter.summarize_file(path, source)?;
        let functions = facts.functions.clone();
        index.insert_file_only(path.clone(), facts);
        index.extend_functions(functions);
    }

    let witness = find_transitive_witness("fmt_impl", &index);

    assert_eq!(
        witness.map(|w| (w.test_name, w.entry_symbol, w.via_derive)),
        Some((
            "display".to_string(),
            "derive_error".to_string(),
            Some("Error".to_string())
        ))
    );
    Ok(())
}

#[test]
fn proc_macro_derive_entries_pair_each_derive_with_its_function() {
    let source = "#[proc_macro_derive(Error, attributes(backtrace, error))]\n\
                      #[allow(missing_docs)]\n\
                      pub fn derive_error(input: TokenStream) -> TokenStream { x }\n\
                      #[proc_macro_derive(Other)]\n\
                      fn derive_other(input: TokenStream) -> TokenStream { y }\n\
                      #[proc_macro_attribute]\n\
                      pub fn not_a_derive(a: TokenStream, b: TokenStream) -> TokenStream { z }\n";

    assert_eq!(
        proc_macro_derive_entries(source),
        vec![
            ("Error".to_string(), "derive_error".to_string(), 1),
            ("Other".to_string(), "derive_other".to_string(), 4),
        ]
    );
}

#[test]
fn generated_test_names_read_the_first_identifier_argument() {
    let name = |text: &str| first_identifier_argument(text, "case");
    assert_eq!(
        name("case!(two_is_even, 2);").as_deref(),
        Some("two_is_even")
    );
    assert_eq!(name("case! [ spaced , 2 ]").as_deref(), Some("spaced"));
    // A longer macro name ending in `case` is not this invocation.
    assert_eq!(
        name("my_case!(wrong, 1); case!(right, 2);").as_deref(),
        Some("right")
    );
    // The name may sit on the next line.
    assert_eq!(name("case!(\n    next_line,").as_deref(), Some("next_line"));
    // Keywords, raw identifiers, paths and literals give no name.
    assert_eq!(name("case! { fn generated() {} }"), None);
    assert_eq!(name("case!(r#type, 1);"), None);
    assert_eq!(name("case!(module::item, 1);"), None);
    assert_eq!(name("case!(3, 4);"), None);
}

#[test]
fn generated_test_sites_skip_comments_and_definition_bodies() {
    let source = "macro_rules! case {
    ($name:ident) => {
        #[test]
        fn $name() { owner(); }
    };
}
macro_rules! nested {
    () => { case!(inside_a_body); };
}
// case!(commented_out);
case!(real_one);
const NOTE: &str = \"case!(in_a_string)\";
";
    let sites = generated_test_sites(Path::new("src/lib.rs"), source);
    let found: Vec<(&str, usize, usize)> = sites
        .iter()
        .map(|site| {
            (
                site.test_name.as_str(),
                site.invocation_line,
                site.macro_line,
            )
        })
        .collect();
    assert_eq!(found, vec![("real_one", 11, 1)]);
}

#[test]
fn an_invocation_above_the_generator_definition_is_not_a_generated_test() {
    let source = "case!(too_early);
macro_rules! case {
    ($name:ident) => {
        #[test]
        fn $name() { owner(); }
    };
}
case!(after_definition);
";
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), source)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    assert_eq!(names, vec!["after_definition".to_string()]);
}

#[test]
fn a_generator_invoked_inside_a_function_is_not_a_generated_test() {
    let source = "macro_rules! case {
    ($name:ident) => {
        #[test]
        fn $name() { owner(); }
    };
}
fn helper() {
    case!(inner_item);
}
mod tests {
    case!(in_a_module);
}
";
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), source)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    assert_eq!(names, vec!["in_a_module".to_string()]);
}

#[test]
fn generated_test_sites_require_module_scope_test_build_and_one_arm() {
    let source = "macro_rules! case {
    ($name:ident) => {
        #[test]
        fn $name() { owner(); }
    };
}
macro_rules! two_arms {
    ($name:ident) => { #[test] fn $name() { owner(); } };
    () => {};
}
fn helper() { case!(same_line_inner); }
fn raw(r#mod: ()) {
    case!(raw_mod_parameter);
}
const RAW: &str = stringify!(case!(stringified));
other! [ case!(bracketed); ]
#[cfg(any())]
case!(cfg_disabled);
#[cfg(feature = \"x\")]
mod gated {
    case!(in_gated_module);
}
#[cfg(test)]
mod tests {
    #[cfg(test)]
    case!(cfg_test_kept);
    case!(plain_kept);
    two_arms!(ambiguous_arm);
}
";
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), source)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    assert_eq!(
        names,
        vec!["cfg_test_kept".to_string(), "plain_kept".to_string()]
    );
}

#[test]
fn macro_arms_are_counted_at_the_body_top_level() {
    assert_eq!(macro_arm_count("{ ($a:expr) => { $a => 1 }; }"), 1);
    assert_eq!(
        macro_arm_count("{ () => {}; ($a:ident) => { fn $a() {} }; }"),
        2
    );
    assert!(only_test_cfg("#[cfg(test)] mod tests"));
    assert!(only_test_cfg("#[ cfg ( test ) ]\n"));
    assert!(!only_test_cfg("#[cfg(any())]"));
    assert!(!only_test_cfg("#[cfg_attr(test, cfg(any()))]"));
    assert!(only_test_cfg("fn configure()"));
    assert!(is_mod_header("#[cfg(test)]\nmod tests "));
    assert!(is_mod_header("pub(crate) mod inner"));
    assert!(!is_mod_header("fn helper(r#mod: ()) "));
    assert!(!is_mod_header("fn module_helper() "));
    assert!(!is_mod_header("impl mod_like for X "));
}

#[test]
fn generated_test_names_follow_the_transcriber() {
    let source = "macro_rules! fixed {
    ($input:expr) => { #[test] fn fixed_name() { owner($input); } };
}
macro_rules! second {
    ($input:expr, $name:ident) => { #[test] fn $name() { owner($input); } };
}
macro_rules! first {
    ($name:ident, $input:expr) => {
        #[test]
        #[should_panic(expected = \"x\")]
        fn $name() { owner($input); }
    };
}
fixed!(reported_but_absent);
second!(1, real_name);
first!(lead_name, 2);
";
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), source)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    // `fixed!` always emits `fixed_name`; `second!` takes its name from
    // a later fragment, so ripr names only the invocation.
    assert_eq!(
        names,
        vec![
            "fixed_name".to_string(),
            "second!".to_string(),
            "lead_name".to_string()
        ]
    );
    assert_eq!(
        generated_test_name("{ ($n:identity) => { #[test] fn $n() {} }; }"),
        Some(GeneratedTestName::Unknown)
    );
}

#[test]
fn generators_that_may_emit_no_active_test_are_rejected() {
    for body in [
        "{ ($n:ident) => { #[cfg(any())] #[test] fn $n() { owner(); } }; }",
        "{ ($n:ident) => { #[cfg_attr(test, ignore)] #[test] fn $n() { owner(); } }; }",
        "{ ($n:ident) => { #[test] #[ignore] fn $n() { owner(); } }; }",
        "{ ($($n:ident),*) => { $( #[test] fn $n() { owner(); } )* }; }",
        "{ ($n:ident) => { macro_rules! inner { () => { #[test] fn $n() { owner(); } }; } }; }",
        "{ ($n:ident) => { mod $n { #[test] fn t() { owner(); } } }; }",
    ] {
        assert_eq!(generated_test_name(body), None, "{body}");
    }
    assert_eq!(
        generated_test_name("{ ($n:ident) => { #[test] fn $n() { owner(); } }; }"),
        Some(GeneratedTestName::FirstArgument)
    );
}

#[test]
fn attributes_from_macro_arguments_or_inner_cfg_make_no_generated_test() {
    for body in [
        "{ ($m:meta, $n:ident) => { #[$m] #[test] fn $n() { owner(); } }; }",
        "{ ($n:ident $(, $m:meta)*) => { #[test] $(#[$m])* fn $n() { owner(); } }; }",
        "{ ($i:item) => { #[test] $i }; }",
        "{ ([$($p:tt)*] $n:ident) => { $($p)* #[test] fn $n() { owner(); } }; }",
        "{ ($a:tt $n:ident) => { # $a #[test] fn $n() { owner(); } }; }",
        "{ ($n:ident $($t:tt)*) => { #[test] fn $n() { $($t)* owner(); } }; }",
        "{ ($n:ident, $b:block) => { #[test] fn $n() $b }; }",
    ] {
        assert_eq!(generated_test_name(body), None, "{body}");
    }
    let inner_cfg = "mod tests {
    #![cfg(any())]
    macro_rules! case { ($n:ident) => { #[test] fn $n() { owner(); } }; }
    case!(removed);
}
";
    assert!(generated_test_sites(Path::new("src/lib.rs"), inner_cfg).is_empty());
    let spaced = inner_cfg.replace("#![", "# ![");
    assert!(generated_test_sites(Path::new("src/lib.rs"), &spaced).is_empty());
    let inner_test_cfg = inner_cfg.replace("any()", "test");
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), &inner_test_cfg)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    assert_eq!(names, vec!["removed".to_string()]);
}

#[test]
fn an_invocation_outside_the_definitions_block_is_not_a_generated_test() {
    let source = "mod hidden {
    macro_rules! case {
        ($name:ident) => { #[test] fn $name() { owner(); } };
    }
    case!(inside_scope);
}
case!(outside_scope);
";
    let names: Vec<String> = generated_test_sites(Path::new("src/lib.rs"), source)
        .into_iter()
        .map(|site| site.test_name)
        .collect();
    assert_eq!(names, vec!["inside_scope".to_string()]);
}

#[test]
fn a_test_attribute_only_in_a_string_makes_no_generator() {
    let source = "macro_rules! case {
    ($name:ident) => { const $name: &str = \"#[test]\"; };
}
case!(not_a_test);
#[test]
fn real() {}
";
    assert!(generated_test_sites(Path::new("src/lib.rs"), source).is_empty());
}

fn blanket_to_text_functions() -> Vec<FunctionSummary> {
    let mut blanket = make_fn_with_body("to_text", vec!["render"], "self.render()".into());
    blanket.id = SymbolId("src/lib.rs::impl <T: Render> ToText for &T::to_text".into());
    blanket.item.has_self_param = true;
    blanket.item.container = crate::analysis::facts::FunctionContainer::TraitImpl {
        trait_path: "ToText".into(),
        self_ty: "&T".into(),
        impl_generics: Some("<T: Render>".into()),
    };
    let mut owner = make_fn_with_body("render", vec![], String::new());
    owner.id = SymbolId("src/lib.rs::impl Render for f64::render".into());
    owner.item.has_self_param = true;
    let mut render_trait = make_fn("render", vec![]);
    render_trait.id = SymbolId("src/lib.rs::render".into());
    render_trait.item.container = crate::analysis::facts::FunctionContainer::Trait {
        trait_name: "Render".into(),
    };
    render_trait.item.has_self_param = true;
    let mut to_text_trait = make_fn("to_text", vec![]);
    to_text_trait.id = SymbolId("src/lib.rs::to_text".into());
    to_text_trait.item.container = crate::analysis::facts::FunctionContainer::Trait {
        trait_name: "ToText".into(),
    };
    to_text_trait.item.has_self_param = true;
    vec![blanket, owner, render_trait, to_text_trait]
}

fn blanket_to_text_index(source: &str, tests: TestFact) -> RustIndex {
    index_with_source(blanket_to_text_functions(), vec![tests], source.to_string())
}

fn render_owner(index: &RustIndex) -> Result<&FunctionSummary, String> {
    index
        .functions()
        .iter()
        .find(|function| function.name == "render")
        .ok_or_else(|| "premise: render owner in index".to_string())
}

fn to_text_entry(index: &RustIndex) -> Result<&FunctionSummary, String> {
    index
        .functions()
        .iter()
        .find(|function| function.name == "to_text")
        .ok_or_else(|| "premise: to_text entry in index".to_string())
}

fn first_test(index: &RustIndex) -> Result<&TestFact, String> {
    index
        .tests()
        .iter()
        .next()
        .ok_or_else(|| "premise: one indexed test".to_string())
}

#[test]
fn trait_impl_header_scan_does_not_panic_on_unicode_impl_substring() -> Result<(), String> {
    let masked = "fn less() -> bool { let implémentation = 1 < 2; implémentation }";
    let headers = trait_impl_headers_in_source(masked);
    if !headers.is_empty() {
        return Err(format!("expected no trait impl headers, got {headers:?}"));
    }
    Ok(())
}

#[test]
fn trait_impl_header_scan_skips_impl_suffix_identifiers_and_reads_multiline_for()
-> Result<(), String> {
    let masked = "fn impl_foo() {}\nimpl ToText\n    for f64 {}\n";
    let headers = trait_impl_headers_in_source(masked);
    if headers.len() != 1 {
        return Err(format!("expected one trait impl header, got {headers:?}"));
    }
    if headers[0] != "impl ToText for f64" {
        return Err(format!("unexpected header {:?}", headers[0]));
    }
    if !concrete_entry_trait_impl_in_index(
        &index_with_source(vec![], vec![], masked.to_string()),
        "ToText",
    ) {
        return Err("multiline concrete ToText impl should be a rival".to_string());
    }
    Ok(())
}

#[test]
fn a_concrete_entry_trait_impl_in_another_indexed_file_blocks_the_blanket() -> Result<(), String> {
    let lib = "pub trait Render { fn render(&self) -> String; }\n\
        pub trait ToText { fn to_text(&self) -> String { String::new() } }\n\
        impl<T: Render> ToText for &T { fn to_text(&self) -> String { self.render() } }\n\
        impl Render for f64 { fn render(&self) -> String { String::new() } }\n";
    let rival = "impl ToText for f64 {}\n";
    let tests = make_test_at(
        "t",
        "tests/it.rs",
        1,
        vec!["assert_eq!(1.0f64.to_text(), \"\")"],
    );
    let index = index_with_extra_source(
        blanket_to_text_functions(),
        vec![tests],
        lib.to_string(),
        PathBuf::from("src/rival.rs"),
        rival.to_string(),
    );
    let owner = render_owner(&index)?;
    let entry = to_text_entry(&index)?;
    if blanket_impl_entry_reaches_owner(entry, owner, index.functions().iter(), &index) {
        return Err(
            "method-less concrete rival in another file must refuse blanket reach".to_string(),
        );
    }
    Ok(())
}

#[test]
fn a_concrete_impl_of_the_entry_trait_is_a_rival_to_the_blanket() -> Result<(), String> {
    let source = "pub trait Render { fn render(&self) -> String; }\n\
        pub trait ToText { fn to_text(&self) -> String { String::new() } }\n\
        impl<T: Render> ToText for &T { fn to_text(&self) -> String { self.render() } }\n\
        impl ToText for f64 {}\n\
        impl Render for f64 { fn render(&self) -> String { String::new() } }\n";
    let tests = make_test_at(
        "t",
        "tests/it.rs",
        1,
        vec!["assert_eq!(1.0f64.to_text(), \"\")"],
    );
    let index = blanket_to_text_index(source, tests);
    let owner = render_owner(&index)?;
    let entry = to_text_entry(&index)?;
    if blanket_impl_entry_reaches_owner(entry, owner, index.functions().iter(), &index) {
        return Err("method-less concrete impl must refuse blanket reach".to_string());
    }
    Ok(())
}

#[test]
fn a_call_inside_an_uncalled_test_helper_is_not_blanket_reach() -> Result<(), String> {
    let source = "pub trait Render { fn render(&self) -> String; }\n\
        pub trait ToText { fn to_text(&self) -> String; }\n\
        impl<T: Render> ToText for &T { fn to_text(&self) -> String { self.render() } }\n\
        impl Render for f64 { fn render(&self) -> String { String::new() } }\n";
    let mut tests = make_test_at("t", "src/lib.rs", 1, vec![]);
    tests.body =
        "{\nfn helper() -> String { (-0.0f64).to_text() }\nassert_eq!(1 + 1, 2);\n}".into();
    tests.calls.push(CallFact {
        line: 1,
        name: "to_text".to_string(),
        text: "(-0.0f64).to_text()".into(),
    });
    let index = blanket_to_text_index(source, tests);
    let owner = render_owner(&index)?;
    let test = first_test(&index)?;
    if test_reaches_trait_owner_through_blanket_impl(test, owner, &index) {
        return Err("nested helper call must not establish blanket reach".to_string());
    }
    Ok(())
}

#[test]
fn a_direct_blanket_call_beside_a_nested_helper_still_establishes_reach() -> Result<(), String> {
    let source = "pub trait Render { fn render(&self) -> String; }\n\
        pub trait ToText { fn to_text(&self) -> String; }\n\
        impl<T: Render> ToText for &T { fn to_text(&self) -> String { self.render() } }\n\
        impl Render for f64 { fn render(&self) -> String { String::new() } }\n";
    let mut tests = make_test_at("t", "src/lib.rs", 1, vec![]);
    tests.body = "{\nfn helper() -> String { (-0.0f64).to_text() }\nassert_eq!((-0.0f64).to_text(), \"-0.0\");\n}"
        .into();
    tests.calls.push(CallFact {
        line: 2,
        name: "to_text".to_string(),
        text: "(-0.0f64).to_text()".into(),
    });
    let index = blanket_to_text_index(source, tests);
    let owner = render_owner(&index)?;
    let test = first_test(&index)?;
    if !test_reaches_trait_owner_through_blanket_impl(test, owner, &index) {
        return Err("executable blanket call beside nested helper must still reach".to_string());
    }
    Ok(())
}

#[test]
fn fmt_dispatch_types_follow_use_and_type_aliases() {
    // #20090: a test that names an alias of the impl type formats it too.
    let types = with_type_aliases(
        vec!["Version".to_string()],
        &[
            "mod a { use super::Version as V; }",
            "mod b { use crate::{Other, Version as W}; }",
            "pub type X<'a> = &'a crate::Version;",
            "type Y = X<'static>;",
            "type Z = Vec<Version>; use super::Versions as Q;",
        ],
    );
    assert_eq!(types, ["Version", "V", "W", "X", "Y"]);
}

#[test]
fn a_capitalized_name_outside_the_prelude_may_hold_a_dispatch_value() {
    // #20090 review: consts, statics, glob-imported variants and type paths.
    for body in [
        "assert_eq!(\"x\", format!(\"{}\", BIG));",
        "assert_eq!(\"x\", format!(\"{BIG}\"));",
        "assert_eq!(\"high\", format!(\"{}\", High));",
        "let c = Config::default(); let _ = format!(\"{}\", c);",
    ] {
        assert!(super::names_capitalized_item(body), "{body}");
    }
    for body in [
        "assert_eq!(\"5\", format!(\"{}\", 5));",
        "let v: Option<u8> = Some(5); assert_eq!(v, None);",
        "let s = String::from(\"x\"); assert!(s.len() > 0);",
    ] {
        assert!(!super::names_capitalized_item(body), "{body}");
    }
}

#[test]
fn every_const_or_static_item_name_may_hold_a_dispatch_value() {
    // #20090 review: a lowercase `static big_one: Version` is a value name
    // that the capitalized-name rule does not see.
    let types = super::with_value_item_names(
        vec!["Version".to_string()],
        &[
            "#[allow(non_upper_case_globals)] static big_one: Version = Version { major: 2 };",
            "const small: super::Version = Version { major: 1 }; static mut cell: u8 = 0;",
            "const fn make() -> u8 { 0 } const _: () = (); fn f(s: &'static str) {}",
            "let x = <T as Trait>::CONST; impl Trait for T { const LIMIT: u8 = 3; }",
        ],
    );
    assert_eq!(types, ["Version", "big_one", "small", "cell", "LIMIT"]);
}
