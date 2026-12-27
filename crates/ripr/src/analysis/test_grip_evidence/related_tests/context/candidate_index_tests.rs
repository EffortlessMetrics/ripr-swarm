#![cfg(not(ripr_lib_test_skip = "analysis::test_grip_evidence"))]
use super::*;

#[test]
fn retained_import_lines_preserve_unbounded_affinity_and_owner_matching() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};

    let path = PathBuf::from("src/lib.rs");
    let facts =
        RaRustSyntaxAdapter.summarize_file(&path, "#[test] fn sample() { assert_eq!(1, 1); }")?;
    let large_ordinary = "    let ordinary = 1;\n".repeat(4096);
    for body in [
        large_ordinary.as_str(),
        "use crate::owner;\ncrate::owner();\nordinary();",
        "  use owner;\nuseful();\nmodule::owner_extra();",
        "let text = \"crate::hidden\"; // module::comment\nordinary();",
        "use \"owner\";\n: \"discard\" :owner;\nuse\tother;",
        "r#\"raw::text\"#;\n/* block::owner */\n'\"'; module::owner;",
        ":\"discard\":owner;",
        "use café;\r\nmodule::café();\r\nordinary();",
        "use unfinished\n\"unterminated::owner\nmodule::visible();",
    ] {
        let mut tests = facts.tests.clone();
        let Some(test) = tests.first_mut() else {
            return Err("fixture must contain a parsed test".to_string());
        };
        test.body = body.into();
        let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
            tests,
            functions: facts.functions.clone(),
            ..Default::default()
        });
        index.insert_file_only(path.clone(), facts.clone());
        let full_lines = body
            .lines()
            .map(strip_comments_and_strings)
            .collect::<Vec<_>>();
        let mut context = CompactGripContext::new(&index);
        let Some(compact) = context.tests.first_mut() else {
            return Err("context must retain the test".to_string());
        };
        let retained = compact.code_lines.clone();
        let useful_count = full_lines
            .iter()
            .filter(|line| line.contains("::") || line.trim_start().starts_with("use "))
            .count();
        assert_eq!(
            retained.len(),
            useful_count,
            "irrelevant lines retained: {body}"
        );
        assert_eq!(
            import_affinity_tokens(&retained),
            import_affinity_tokens(&full_lines)
        );
        for owner in [
            "",
            "owner",
            "owner_extra",
            "hidden",
            "comment",
            "other",
            "café",
            "visible",
        ] {
            compact.code_lines = retained.clone();
            let filtered = test_imports_owner_compact(compact, owner);
            compact.code_lines = full_lines.clone();
            assert_eq!(
                filtered,
                test_imports_owner_compact(compact, owner),
                "{owner}: {body}"
            );
        }
    }
    Ok(())
}

/// Builds an index of `per_file` tests in each of several files: a crate
/// root, module files, a `mod.rs` and an integration-test file, with
/// same-file helpers that reach an owner and qualified imports.
fn many_test_index(per_file: usize) -> Result<RustIndex, String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let files = [
        ("src/lib.rs", "root"),
        ("src/alpha.rs", "alpha"),
        ("src/beta.rs", "beta"),
        ("src/gamma/mod.rs", "gamma"),
        ("tests/delta.rs", "delta"),
    ];
    let mut tests = Vec::new();
    let mut functions = Vec::new();
    let mut parsed = Vec::new();
    for (path, stem) in files {
        let mut source = format!(
            "pub fn owner_{stem}(x: i32) -> i32 {{ x + 1 }}\n\
                 fn check_owner_{stem}(x: i32) -> i32 {{ owner_{stem}(x) }}\n"
        );
        for test in 0..per_file {
            let shared = test % 7;
            source.push_str(&format!(
                "#[test]\nfn t_{stem}_{test}() {{\n    \
                     use crate::alpha::owner_alpha;\n    \
                     let value = check_owner_{stem}({test});\n    \
                     assert_eq!(value, crate::beta::owner_beta({test}));\n    \
                     assert!(shared_{shared}(value) > token_{shared});\n}}\n"
            ));
        }
        let path = PathBuf::from(path);
        let facts = RaRustSyntaxAdapter.summarize_file(&path, &source)?;
        if facts.tests.len() != per_file {
            return Err(format!(
                "{}: parsed {} tests, expected {per_file}",
                path.display(),
                facts.tests.len()
            ));
        }
        tests.extend(facts.tests.iter().cloned());
        functions.extend(facts.functions.iter().cloned());
        parsed.push((path, facts));
    }
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests,
        functions,
        ..Default::default()
    });
    for (path, facts) in parsed {
        index.insert_file_only(path, facts);
    }
    Ok(index)
}

/// Every posting map, every per-test field, and which tests share a
/// file scan, in a comparable form.
fn context_projection(context: &CompactGripContext<'_>) -> String {
    let tests = context
        .tests
        .iter()
        .enumerate()
        .map(|(position, test)| {
            let shares_scan_with = context
                .tests
                .iter()
                .position(|other| Arc::ptr_eq(&other.file_value_scan, &test.file_value_scan));
            format!(
                "{position} {} {} {:?} {} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                test.test.name,
                test.path_normalized,
                test.module_path,
                test.name_lower,
                test.call_names,
                test.assertion_tokens,
                test.helper_owner_call_names,
                test.free_spelling_helper_owner_call_names,
                test.target_affinity_owner_call_names,
                test.free_spelling_target_affinity_owner_call_names,
                test.ambiguous_target_affinity_owner_call_names,
                test.code_lines,
                shares_scan_with,
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{tests}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
        context.tests_by_call_name,
        context.tests_by_helper_owner_call_name,
        context.tests_by_free_helper_owner_call_name,
        context.tests_by_target_affinity_owner_call_name,
        context.tests_by_free_target_affinity_owner_call_name,
        context.tests_by_assertion_token,
        context.tests_by_file_stem,
        context.tests_by_crate_root_file,
        context.tests_by_import_token,
        context.function_name_counts,
    )
}

/// The per-test facts are computed in parallel chunks off the pool; the
/// in-line build on a pool worker is the reference. Both must produce
/// the same context, and the posting maps must match an independent
/// in-order rebuild from the retained per-test facts.
#[test]
fn parallel_context_build_matches_the_in_line_build() -> Result<(), String> {
    let per_file = CONTEXT_TEST_CHUNK / 2 + 37;
    let index = many_test_index(per_file)?;
    let total = per_file * 5;
    if index.tests().len() != total || total <= 2 * CONTEXT_TEST_CHUNK {
        return Err("fixture must span several context chunks".to_string());
    }

    LAST_CONTEXT_TESTS_FAN_OUT.with(|last| last.set(None));
    let parallel = CompactGripContext::new(&index);
    if LAST_CONTEXT_TESTS_FAN_OUT.with(std::cell::Cell::get) != Some(true) {
        return Err("an off-pool build must take the parallel branch".to_string());
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .map_err(|e| e.to_string())?;
    let (in_line, decision) = pool.install(|| {
        LAST_CONTEXT_TESTS_FAN_OUT.with(|last| last.set(None));
        let context = CompactGripContext::new(&index);
        (
            context_projection(&context),
            LAST_CONTEXT_TESTS_FAN_OUT.with(std::cell::Cell::get),
        )
    });
    if decision != Some(false) {
        return Err("a pool-worker build must take the in-line branch".to_string());
    }
    assert_eq!(context_projection(&parallel), in_line);

    // The fixture exercises the maps the in-order pass fills.
    assert_eq!(parallel.tests.len(), total);
    let empty = [
        (&parallel.tests_by_helper_owner_call_name, "helper owner"),
        (&parallel.tests_by_assertion_token, "assertion token"),
        (&parallel.tests_by_import_token, "import token"),
        (&parallel.tests_by_file_stem, "file stem"),
        (&parallel.tests_by_crate_root_file, "crate root"),
    ]
    .into_iter()
    .filter(|(map, _)| map.is_empty())
    .map(|(_, label)| label)
    .collect::<Vec<_>>();
    assert!(empty.is_empty(), "fixture must populate {empty:?} postings");
    assert!(
        parallel
            .tests_by_helper_owner_call_name
            .get("owner_gamma")
            .is_some_and(|tests| tests.len() == per_file),
        "every gamma test reaches its owner through the same-file helper"
    );

    // Independent oracle: rebuild postings in test order from the facts.
    let rebuild = |field: &dyn Fn(&CompactTest<'_>) -> Vec<String>| {
        let mut map: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (position, test) in parallel.tests.iter().enumerate() {
            for key in field(test) {
                map.entry(key).or_default().push(position);
            }
        }
        map
    };
    let keys = |set: &BTreeSet<String>| set.iter().cloned().collect::<Vec<_>>();
    assert_eq!(
        parallel.tests_by_call_name,
        rebuild(&|t| keys(&t.call_names))
    );
    assert_eq!(
        parallel.tests_by_assertion_token,
        rebuild(&|t| keys(&t.assertion_tokens))
    );
    assert_eq!(
        parallel.tests_by_helper_owner_call_name,
        rebuild(&|t| keys(&t.helper_owner_call_names))
    );
    assert_eq!(
        parallel.tests_by_target_affinity_owner_call_name,
        rebuild(&|t| keys(&t.target_affinity_owner_call_names))
    );
    assert_eq!(
        parallel.tests_by_import_token,
        rebuild(&|t| keys(&import_affinity_tokens(&t.code_lines)))
    );
    for (position, (test, indexed)) in parallel.tests.iter().zip(index.tests().iter()).enumerate() {
        assert!(
            std::ptr::eq(test.test, indexed),
            "test {position} must keep index order"
        );
    }
    Ok(())
}

/// Binds the build to `nested_parallelism_allowed` (#8756): a build off
/// the pool fans its per-test facts out, a build on a pool worker does not.
#[test]
fn context_test_facts_fan_out_off_the_pool_and_stay_in_line_on_a_worker() -> Result<(), String> {
    let index = many_test_index(3)?;
    let decision_of_build = || {
        LAST_CONTEXT_TESTS_FAN_OUT.with(|last| last.set(None));
        let context = CompactGripContext::new(&index);
        (
            context.tests.len(),
            LAST_CONTEXT_TESTS_FAN_OUT.with(std::cell::Cell::get),
        )
    };
    assert_eq!(
        decision_of_build(),
        (15, Some(true)),
        "a build outside the pool may fan out"
    );
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .map_err(|e| e.to_string())?;
    assert_eq!(
        pool.install(decision_of_build),
        (15, Some(false)),
        "a build on a pool worker must run in line"
    );
    Ok(())
}

#[test]
fn owned_deadline_stops_context_test_loops_without_completing_context() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisCancellationToken, with_token};
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    let started = Instant::now();
    let calls = Arc::new(AtomicUsize::new(0));
    let owned_calls = Arc::clone(&calls);
    let token = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_secs(1),
        Arc::new(move || {
            owned_calls.fetch_add(1, Ordering::SeqCst);
            started
        }),
    );
    let empty = RustIndex::default();
    with_token(&token, || CompactGripContext::try_new(&empty))?;
    let helper_stage_observations = calls.load(Ordering::SeqCst);
    if helper_stage_observations < 2 {
        return Err("context fixture did not observe helper-map stages".to_string());
    }
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(
        &path,
        r#"
fn value() -> i32 { 1 }
#[test] fn first() { assert_eq!(value(), 1); }
#[test] fn second() { assert_eq!(value(), 1); }
"#,
    )?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: facts.tests.clone(),
        functions: facts.functions.clone(),
        ..Default::default()
    });
    index.insert_file_only(path, facts);
    if index.tests().len() != 2 {
        return Err("context fixture must admit exactly two parsed tests".to_string());
    }
    let ordinary = CompactGripContext::new(&index);
    let complete = with_token(&token, || CompactGripContext::try_new(&index))?;
    if complete.tests.len() != 2
        || complete.tests_by_call_name != ordinary.tests_by_call_name
        || complete.tests_by_assertion_token != ordinary.tests_by_assertion_token
    {
        return Err("unexpired context changed its complete indexes".to_string());
    }
    let observations = Arc::new(AtomicUsize::new(0));
    let owned_observations = Arc::clone(&observations);
    let deadline = AnalysisCancellationToken::with_budget(
        started,
        Duration::from_secs(1),
        Arc::new(move || {
            if owned_observations.fetch_add(1, Ordering::SeqCst) >= helper_stage_observations {
                started + Duration::from_secs(1)
            } else {
                started
            }
        }),
    );
    let result = with_token(&deadline, || CompactGripContext::try_new(&index));
    if !result.is_err_and(|error| error.contains("DeadlineExceeded"))
        || deadline.abort_kind()
            != Some(crate::analysis::cancellation::AnalysisAbortKind::DeadlineExceeded)
        || observations.load(Ordering::SeqCst) != helper_stage_observations + 1
    {
        return Err(
            "context test loops completed instead of observing their first expired budget"
                .to_string(),
        );
    }
    Ok(())
}

#[test]
fn function_name_counts_match_independent_full_scan() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let fact_a = RaRustSyntaxAdapter
        .summarize_file(&PathBuf::from("src/a.rs"), "fn dup() -> i32 { 1 }\n")?;
    let fact_b = RaRustSyntaxAdapter.summarize_file(
        &PathBuf::from("src/b.rs"),
        "fn r#dup() -> i32 { 2 }\nfn solo() -> i32 { 3 }\n",
    )?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests: [fact_a.tests.clone(), fact_b.tests.clone()].concat(),
        functions: [fact_a.functions.clone(), fact_b.functions.clone()].concat(),
        ..Default::default()
    });
    index.insert_file_only(PathBuf::from("src/a.rs"), fact_a);
    index.insert_file_only(PathBuf::from("src/b.rs"), fact_b);
    let context = CompactGripContext::new(&index);
    for function in index.functions().iter() {
        let expected = index
            .functions()
            .iter()
            .filter(|candidate| {
                candidate.name.trim_start_matches("r#") == function.name.trim_start_matches("r#")
            })
            .count();
        let actual = context.function_name_count(&function.name);
        if actual != expected {
            return Err(format!(
                "name count mismatch for {}: {actual} != {expected}",
                function.name
            ));
        }
    }
    if context.function_name_count("missing") != 0 {
        return Err("unknown name must count 0".to_string());
    }
    if context.function_name_count("") != 0 {
        return Err("empty name must count 0".to_string());
    }
    Ok(())
}

#[test]
fn seam_owner_memo_requires_span_identity_and_preserves_evidence_ancestry() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "fn price(n:i32)->bool { n > 10 } #[test] fn check(){ fn helper()->bool { 777 > 666 } assert!(price(11)); }";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        tests: facts.tests.clone(),
        ..Default::default()
    });
    index.insert_file_only(path.clone(), facts.clone());
    let context = CompactGripContext::new(&index);
    let seams = crate::analysis::seam_inventory::inventory_seams_from_index_checked(
        std::slice::from_ref(&path),
        &index,
    )?;
    let seam = seams
        .iter()
        .find(|s| s.expression() == "n > 10")
        .ok_or("missing production seam")?;
    assert_eq!(
        context.owner_for_seam(seam).map(|f| f.id.0.as_str()),
        Some("src/lib.rs::price")
    );
    // The ordinary line lookup deliberately remains unchanged.
    assert_ne!(
        context.owner_function(&path, 1).map(|f| f.id.0.as_str()),
        Some("src/lib.rs::price")
    );
    let mut wrong_id = serde_json::to_value(seam).map_err(|e| e.to_string())?;
    wrong_id["owner"] = serde_json::json!("src/lib.rs::helper");
    let wrong_id = serde_json::from_value(wrong_id).map_err(|e| e.to_string())?;
    assert!(context.owner_for_seam(&wrong_id).is_none());
    let mut nested = serde_json::to_value(seam).map_err(|e| e.to_string())?;
    nested["owner"] = serde_json::json!("src/lib.rs::helper");
    nested["byte_offset"] =
        serde_json::json!(source.find("777 > 666").ok_or("missing test predicate")?);
    let nested = serde_json::from_value(nested).map_err(|e| e.to_string())?;
    assert!(context.owner_for_seam(&nested).is_none());
    let mut ambiguous = facts.clone();
    let mut duplicate = ambiguous.functions[0].clone();
    duplicate.id.0 = "src/lib.rs::different_definition".into();
    ambiguous.functions.push(duplicate);
    let mut ambiguous_index = RustIndex::default();
    ambiguous_index.insert_file_only(path, ambiguous);
    assert!(
        CompactGripContext::new(&ambiguous_index)
            .owner_for_seam(seam)
            .is_none()
    );
    Ok(())
}

#[test]
fn seam_owner_synthetic_fallback_cannot_override_measured_identity() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let source = "pub fn price(n:i32)->bool { n > 10 }\n#[test] fn check(){ assert!(price(11)); }";
    let path = PathBuf::from("src/lib.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::default();
    index.insert_file_only(path.clone(), facts);
    let context = CompactGripContext::new(&index);
    let seams = crate::analysis::seam_inventory::inventory_seams_from_index_checked(
        std::slice::from_ref(&path),
        &index,
    )?;
    let seam = seams
        .iter()
        .find(|s| s.expression() == "n > 10")
        .ok_or("missing predicate")?;
    let original = serde_json::to_value(seam).map_err(|e| e.to_string())?;
    // Offset 0 precedes `fn` (the source begins `pub `): it is deliberately
    // unmeasured for a synthetic profile, never an anchor in another fn.
    for (anchor, geometry, expected) in [
        (0, false, true),
        (source.len() + 20, false, true),
        (0, true, false),
        (usize::MAX, false, false),
        (
            source.find("assert!").ok_or("missing test anchor")?,
            false,
            false,
        ),
    ] {
        let mut value = original.clone();
        value["byte_offset"] = serde_json::json!(anchor);
        if !geometry {
            value["span"] = serde_json::Value::Null;
        }
        let input = serde_json::from_value(value).map_err(|e| e.to_string())?;
        assert_eq!(
            context.owner_for_seam(&input).is_some(),
            expected,
            "anchor={anchor} geometry={geometry}"
        );
    }
    let same_line = source.replace('\n', " ");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, &same_line)?;
    let mut ambiguous = RustIndex::default();
    ambiguous.insert_file_only(path, facts);
    let mut value = original;
    value["byte_offset"] = serde_json::json!(0);
    value["span"] = serde_json::Value::Null;
    let input = serde_json::from_value(value).map_err(|e| e.to_string())?;
    assert!(
        CompactGripContext::new(&ambiguous)
            .owner_for_seam(&input)
            .is_none()
    );
    Ok(())
}

#[test]
fn owner_and_fixture_memos_match_the_per_seam_scans() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    // Nested functions, two functions on one line, a fixture by name, a
    // body holding a `#[fixture]` item, and lines outside any function.
    let source = "\
fn outer() -> i32 {
    fn inner() -> i32 { 1 }
    inner()
}
fn a() {} fn b() {}

fn make_quote() -> i32 { 2 }
fn rates() {
    #[fixture]
    fn rate() -> i32 { 3 }
}
";
    let path = PathBuf::from("src/a.rs");
    let facts = RaRustSyntaxAdapter.summarize_file(&path, source)?;
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        functions: facts.functions.clone(),
        ..Default::default()
    });
    index.insert_file_only(path.clone(), facts);
    let context = CompactGripContext::new(&index);
    let line_count = source.lines().count() + 2;
    for round in 0..2 {
        for line in 0..=line_count {
            let expected = rust_index::find_owner_function(&index, &path, line)
                .map(|function| (&function.name, function.start_line));
            let actual = context
                .owner_function(&path, line)
                .map(|function| (&function.name, function.start_line));
            if actual != expected {
                return Err(format!(
                    "round {round} line {line}: {actual:?} != {expected:?}"
                ));
            }
        }
    }
    if context.owner_function(&path, 2).map(|f| f.name.as_str()) != Some("inner") {
        return Err("the innermost function must own a nested line".to_string());
    }
    if context
        .owner_function(Path::new("src/missing.rs"), 1)
        .is_some()
    {
        return Err("an unindexed file has no owner".to_string());
    }
    let Some(facts) = index.files().get(path.as_path()) else {
        return Err("fixture file must be indexed".to_string());
    };
    let expected = super::super::fixture_names_for_owner_file(facts);
    for _ in 0..2 {
        let actual = context.fixture_names_for_owner_file(path.as_path());
        if *actual != expected {
            return Err(format!("fixture names {actual:?} != {expected:?}"));
        }
    }
    if !expected.contains("make_quote") || !expected.contains("rates") {
        return Err(format!("both fixture shapes must be found: {expected:?}"));
    }
    if !context
        .fixture_names_for_owner_file(Path::new("src/missing.rs"))
        .is_empty()
    {
        return Err("an unindexed file has no fixtures".to_string());
    }
    Ok(())
}

#[test]
fn name_and_module_candidates_match_independent_full_scans() {
    let fixtures = [
        ("owner_start", Some("a/b/nested")),
        ("prefix_owner_middle_suffix", Some("a_b/nested")),
        ("suffix_owner", Some("a/b")),
        ("ownowner", Some("a_b")),
        ("éclair_owner", Some("a_b/nested/child")),
        ("owner_éclair", Some("a/b_else/sibling")),
        ("unrelated", Some("a/b_else")),
        ("", None),
    ];
    let mut index = NameModuleCandidateIndex::default();
    for (i, (name, module)) in fixtures.iter().enumerate() {
        index.insert(i, name, *module);
    }
    for query in [
        "owner", "own", "ow", "o", "é", "éclair", "", "no-match", "ownown",
    ] {
        let actual = if query.is_empty() {
            Vec::new()
        } else {
            index
                .name_candidates(query, fixtures.len())
                .into_iter()
                .filter(|&i| fixtures[i].0.contains(query))
                .collect::<Vec<_>>()
        };
        let expected = fixtures
            .iter()
            .enumerate()
            .filter_map(|(i, (name, _))| (!query.is_empty() && name.contains(query)).then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "name query {query:?}");
    }
    for owner in [
        "a/b/owner",
        "a_b/owner",
        "a/b",
        "a/owner",
        "flat",
        "/owner",
        "missing/owner",
    ] {
        let actual = index
            .module_candidates(owner)
            .into_iter()
            .filter(|&i| {
                fixtures[i]
                    .1
                    .is_some_and(|module| same_module(owner, module))
            })
            .collect::<Vec<_>>();
        // Inline legacy predicate: deliberately independent of the indexed
        // candidate generator and of `same_module`.
        let expected = fixtures
            .iter()
            .enumerate()
            .filter_map(|(i, (_, module))| {
                let parent = owner
                    .rsplit_once('/')
                    .map(|(parent, _)| parent)
                    .unwrap_or("");
                let related = !parent.is_empty()
                    && module.is_some_and(|module| {
                        module == parent
                            || module.starts_with(&format!("{parent}/"))
                            || module.starts_with(&format!("{}/", parent.replace('/', "_")))
                    });
                related.then_some(i)
            })
            .collect::<Vec<_>>();
        assert_eq!(actual, expected, "module query {owner:?}");
    }
}

#[test]
fn new_queries_inspect_only_indexed_candidates() {
    let mut index = NameModuleCandidateIndex::default();
    // Every noise name shares the query's `tar` trigram, so only the
    // rarest-trigram choice keeps the candidate list at one entry.
    for i in 0..4096 {
        index.insert(i, &format!("noise_tar_{i}"), Some("unrelated/tests"));
    }
    index.insert(4096, "prefix_target_suffix", Some("target/nested"));
    assert_eq!(index.name_candidates("target", 4097), [4096]);
    assert_eq!(index.module_candidates("target/owner"), [4096]);
    assert!(index.name_candidates("absent", 4097).is_empty());
    assert!(index.name_candidates("target_absent", 4097).is_empty());
}

/// The index-wide tables read one file or function at a time, so the pooled
/// read must fold to the tables the in-line walk builds, entry for entry
/// (#13738).
#[test]
fn pooled_index_tables_match_the_in_line_tables() -> Result<(), String> {
    use crate::analysis::rust_index::{RaRustSyntaxAdapter, RustSyntaxAdapter};
    let mut files = vec![(
        PathBuf::from("src/pricing.rs"),
        (0..24)
            .map(|n| format!("pub fn quote_total_{n}(x: i32) -> i32 {{ x + {n} }}\n"))
            .collect::<String>(),
    )];
    for n in 0..24 {
        files.push((
            PathBuf::from(format!("src/caller_{n}.rs")),
            format!(
                "use crate::pricing;\n\
                 use crate::pricing::quote_total_{n} as aliased_{n};\n\
                 use crate::support_{n}::check_quote_total_{n} as checked_{n};\n\
                 pub fn price_through_module_{n}(x: i32) -> i32 {{ pricing::quote_total_{n}(x) }}\n\
                 pub fn price_through_alias_{n}(x: i32) -> i32 {{ aliased_{n}(x) }}\n\
                 #[test]\nfn t_{n}() {{ assert_eq!(checked_{n}(1), 1); }}\n"
            ),
        ));
        files.push((
            PathBuf::from(format!("src/tests/support_{n}.rs")),
            format!("pub fn check_quote_total_{n}(x: i32) -> i32 {{ quote_total_{n}(x) }}\n"),
        ));
    }
    let mut tests = Vec::new();
    let mut functions = Vec::new();
    let mut parsed = Vec::new();
    for (path, source) in files {
        let facts = RaRustSyntaxAdapter.summarize_file(&path, &source)?;
        tests.extend(facts.tests.iter().cloned());
        functions.extend(facts.functions.iter().cloned());
        parsed.push((path, facts));
    }
    let mut index = RustIndex::from_owned(crate::analysis::facts::OwnedRustIndex {
        tests,
        functions,
        ..Default::default()
    });
    for (path, facts) in parsed {
        index.insert_file_only(path, facts);
    }

    let tables = |fan_out: bool| {
        let shared = SharedIndexTables::build(&index, fan_out);
        let wrappers = helper_owner_calls_by_file_with_fanout(&index, &shared, true, fan_out);
        let strict = helper_owner_calls_by_file_with_fanout(&index, &shared, false, fan_out);
        let by_module_path = helper_owner_calls_by_module_path(&index, &strict.any_spelling);
        let affinity = TargetAffinityOwnerCalls::build(&index, &shared, fan_out);
        [
            (
                "module aliases",
                format!("{:?}", shared.module_import_aliases_by_file),
            ),
            (
                "function aliases",
                format!("{:?}", shared.direct_function_import_aliases_by_file),
            ),
            (
                "helper calls, wrappers",
                format!("{:?}", wrappers.any_spelling),
            ),
            (
                "free helper calls, wrappers",
                format!("{:?}", wrappers.free_spelling),
            ),
            ("helper calls", format!("{:?}", strict.any_spelling)),
            ("free helper calls", format!("{:?}", strict.free_spelling)),
            (
                "helper aliases",
                format!(
                    "{:?}",
                    direct_helper_import_aliases_by_file(&index, &by_module_path, fan_out)
                ),
            ),
            (
                "owner aliases",
                format!("{:?}", direct_owner_import_aliases_by_file(&index, fan_out)),
            ),
            ("affinity by package", format!("{:?}", affinity.by_package)),
            (
                "affinity by module",
                format!("{:?}", affinity.by_module_path),
            ),
            (
                "free affinity by package",
                format!("{:?}", affinity.free_by_package),
            ),
            (
                "free affinity by module",
                format!("{:?}", affinity.free_by_module_path),
            ),
        ]
    };
    let in_line = tables(false);
    for (table, text) in &in_line {
        assert_ne!(text, "{}", "the fixture must fill the {table} table");
    }
    assert_eq!(tables(true), in_line);
    Ok(())
}
