#![cfg(not(ripr_lib_test_skip = "analysis::language::rust"))]
use super::*;

/// An earlier unpaired quote must not hide a real `#[path]` literal.
#[test]
fn composed_names_survive_an_unpaired_quote_before_the_path_literal() {
    let source =
        b"// it\"s\n#[path = \"../fuzz/parse.rs\"]\nmod shadow;\nconst X: &str = \"other.rs\";\n";
    let mut composition = ComposedTargets::default();
    composition.note(Path::new("src/lib.rs"), source);
    let names = composition.binary_names;
    assert!(names.contains("parse.rs"), "{names:?}");
    assert!(!names.contains("*"), "{names:?}");
}

/// The seed scan reads the main index once per scope, and for every
/// owner (ASCII, Unicode, absent) it finds the macros the old per-owner
/// scan of every file found.
#[test]
fn seed_macros_index_main_files_once_and_match_the_full_scan() -> Result<(), String> {
    use crate::analysis::facts::{FileFacts, OwnedRustIndex};
    let sources = [
        (
            "src/a.rs",
            "macro_rules! call_owner { () => { owner() } }\npub fn owner() {}\n",
        ),
        (
            "src/b.rs",
            "macro_rules! unrelated { () => {} }\nfn owner_x() {}\n",
        ),
        ("src/c.rs", "/// “größe”\nmacro_rules! sized { () => {} }\n"),
        ("src/d.rs", "macro_rules! digit { () => { 1größe } }\n"),
        ("src/e.rs", "macro_rules! late { () => {} }\n// see owner\n"),
    ];
    let index = RustIndex::from_owned(OwnedRustIndex {
        files: sources
            .iter()
            .map(|(path, source)| {
                let path = PathBuf::from(path);
                let facts = FileFacts {
                    path: path.clone(),
                    source: (*source).to_string().into(),
                    ..FileFacts::default()
                };
                (path, facts)
            })
            .collect(),
        ..Default::default()
    });
    let mut scope = NarrowedScope {
        root: PathBuf::new(),
        all_files: Vec::new(),
        main_files: Vec::new(),
        withheld: Vec::new(),
        tokens: WithheldTokens::default(),
        closures: std::collections::BTreeMap::new(),
        reach_index: Vec::new(),
        widened_builds: 0,
        full_declined: false,
        full_reach: None,
        test_harnesses: Vec::new(),
        consumed: ConsumedRustSources::default(),
        widen: true,
        main_tokens: None,
        main_callers: None,
    };
    let before = MAIN_TOKEN_BUILDS.with(std::cell::Cell::get);
    for owner in ["owner", "größe", "owner_x", "missing", "sized"] {
        let full_scan = index
            .files()
            .values()
            .filter(|facts| {
                spells_any_slow(
                    facts.source.as_bytes(),
                    &byte_names(&BTreeSet::from([owner.to_string()])),
                )
            })
            .flat_map(|facts| macro_rules_names(facts.source.as_bytes()))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            scope.main_macros_spelling(owner, &index)?,
            full_scan,
            "{owner}"
        );
    }
    assert_eq!(
        scope.main_macros_spelling("owner", &index)?,
        BTreeSet::from(["call_owner".to_string(), "late".to_string()])
    );
    assert_eq!(MAIN_TOKEN_BUILDS.with(std::cell::Cell::get) - before, 1);
    Ok(())
}

fn main_token_scope() -> NarrowedScope {
    NarrowedScope {
        root: PathBuf::new(),
        all_files: Vec::new(),
        main_files: Vec::new(),
        withheld: Vec::new(),
        tokens: WithheldTokens::default(),
        closures: std::collections::BTreeMap::new(),
        reach_index: Vec::new(),
        widened_builds: 0,
        full_declined: false,
        full_reach: None,
        test_harnesses: Vec::new(),
        consumed: ConsumedRustSources::default(),
        widen: true,
        main_tokens: None,
        main_callers: None,
    }
}

/// More main files than two scan batches: files on both sides of each batch
/// boundary, and the last file, spell the owner beside their own macro.
fn many_file_main_index() -> RustIndex {
    use crate::analysis::facts::{FileFacts, OwnedRustIndex};
    let count = 2 * ADMISSION_BATCH_FILES + 3;
    let spelling = [
        0,
        ADMISSION_BATCH_FILES - 1,
        ADMISSION_BATCH_FILES,
        2 * ADMISSION_BATCH_FILES - 1,
        2 * ADMISSION_BATCH_FILES,
        count - 1,
    ];
    RustIndex::from_owned(OwnedRustIndex {
        files: (0..count)
            .map(|n| {
                let path = PathBuf::from(format!("src/f{n:03}.rs"));
                let source = if spelling.contains(&n) {
                    format!("macro_rules! m{n} {{ () => {{ owner() }} }}\n")
                } else if n % 7 == 0 {
                    format!("// “größe”\nmacro_rules! u{n} {{ () => {{ größe }} }}\n")
                } else {
                    format!("macro_rules! other{n} {{ () => {{}} }}\nfn owner_{n}() {{}}\n")
                };
                let facts = FileFacts {
                    path: path.clone(),
                    source: source.into(),
                    ..FileFacts::default()
                };
                (path, facts)
            })
            .collect(),
        ..Default::default()
    })
}

/// The batched scan keeps one file id sequence across batches: with more
/// files than two batches hold, every owner still gets the macros the
/// per-owner scan of every file finds, from one build.
#[test]
fn seed_macros_keep_file_ids_across_scan_batches() -> Result<(), String> {
    let index = many_file_main_index();
    let mut scope = main_token_scope();
    let before = MAIN_TOKEN_BUILDS.with(std::cell::Cell::get);
    for owner in ["owner", "größe", "owner_64", "missing"] {
        let full_scan = index
            .files()
            .values()
            .filter(|facts| {
                spells_any_slow(
                    facts.source.as_bytes(),
                    &byte_names(&BTreeSet::from([owner.to_string()])),
                )
            })
            .flat_map(|facts| macro_rules_names(facts.source.as_bytes()))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            scope.main_macros_spelling(owner, &index)?,
            full_scan,
            "{owner}"
        );
    }
    let last = 2 * ADMISSION_BATCH_FILES + 2;
    assert_eq!(
        scope.main_macros_spelling("owner", &index)?,
        [
            0,
            ADMISSION_BATCH_FILES - 1,
            ADMISSION_BATCH_FILES,
            2 * ADMISSION_BATCH_FILES - 1,
            2 * ADMISSION_BATCH_FILES,
            last,
        ]
        .into_iter()
        .map(|n| format!("m{n}"))
        .collect::<BTreeSet<_>>()
    );
    assert_eq!(MAIN_TOKEN_BUILDS.with(std::cell::Cell::get) - before, 1);
    Ok(())
}

/// A cancelled analysis stops the scan with the cancellation error and
/// keeps no partial postings, so a later run builds them whole.
#[test]
fn seed_macros_scan_stops_on_cancellation_and_keeps_no_partial_postings() -> Result<(), String> {
    use crate::analysis::cancellation::{AnalysisAbortKind, AnalysisCancellationToken, with_token};
    let index = many_file_main_index();
    let mut scope = main_token_scope();
    let token = AnalysisCancellationToken::new();
    token.cancel(AnalysisAbortKind::Cancelled);
    let cancelled = with_token(&token, || scope.main_macros_spelling("owner", &index));
    assert!(
        cancelled
            .as_ref()
            .is_err_and(|err| cancellation::is_cancellation_error(err)),
        "{cancelled:?}"
    );
    assert!(scope.main_tokens.is_none());
    assert_eq!(scope.main_macros_spelling("owner", &index)?.len(), 6);
    Ok(())
}

fn function_with_calls(name: &str, calls: &[&str]) -> FunctionSummary {
    use crate::analysis::facts::{CallFact, FunctionSourceRole};
    use crate::domain::SymbolId;
    FunctionSummary {
        id: SymbolId(format!("src/lib.rs::{name}")),
        name: name.to_string(),
        file: PathBuf::from("src/lib.rs"),
        start_line: 1,
        end_line: 1,
        body: String::new().into(),
        calls: calls
            .iter()
            .map(|call| CallFact {
                line: 1,
                name: (*call).to_string(),
                text: (*call).into(),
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

/// Lookup unions match the pre-#9212 scan, including `!` call names.
#[test]
fn inverted_caller_map_matches_scan_including_macro_bangs() {
    use crate::analysis::facts::{CallFact, FileFacts, OwnedRustIndex, TestFact};
    let index = RustIndex::from_owned(OwnedRustIndex {
        files: [(
            PathBuf::from("src/lib.rs"),
            FileFacts {
                path: PathBuf::from("src/lib.rs"),
                source: String::new().into(),
                ..FileFacts::default()
            },
        )]
        .into_iter()
        .collect(),
        functions: vec![
            function_with_calls("owner", &[]),
            function_with_calls("relay", &["owner"]),
            function_with_calls("bang", &["owner!"]),
            function_with_calls("unrelated", &["other"]),
        ],
        tests: vec![TestFact {
            name: "relay_holds".to_string(),
            file: PathBuf::from("src/lib.rs"),
            start_line: 1,
            end_line: 1,
            body: String::new().into(),
            calls: vec![CallFact {
                line: 1,
                name: "relay".to_string(),
                text: "relay".into(),
            }]
            .into(),
            assertions: Vec::new(),
            literals: crate::analysis::facts::SharedFactSlice::empty(),
            attrs: crate::analysis::facts::SharedFactSlice::empty(),
            nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
            let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
            generated: None,
        }],
        ..Default::default()
    });
    let map = callers_by_callee(&index);
    for names in [
        HashSet::from(["owner".to_string()]),
        HashSet::from(["relay".to_string()]),
        HashSet::from(["owner".to_string(), "relay".to_string()]),
        HashSet::from(["missing".to_string()]),
        HashSet::from(["other".to_string()]),
        HashSet::new(),
    ] {
        assert_eq!(
            caller_names(&map, &names),
            caller_names_by_scan(&index, &names),
            "{names:?}"
        );
    }
    assert_eq!(
        caller_names(&map, &HashSet::from(["owner".to_string()])),
        BTreeSet::from(["bang".to_string(), "relay".to_string()])
    );
}

fn write_rel(root: &Path, rel: &str, source: &str) -> Result<PathBuf, String> {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("create parent: {err}"))?;
    }
    std::fs::write(&path, source).map_err(|err| format!("write {rel}: {err}"))?;
    Ok(PathBuf::from(rel))
}

/// Same sources as `dependent_scope_admits_callers_and_keeps_the_full_witness`:
/// the inverted map must admit the same withheld caller files.
#[test]
fn inverted_caller_map_keeps_the_existing_reach_closure() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-9212-reach-closure-{stamp}"));
    std::fs::create_dir_all(&root).map_err(|err| format!("create temp root: {err}"))?;
    write_rel(
        &root,
        "a/src/lib.rs",
        "pub fn quarble_gauge(flag: bool) -> bool {\n    if flag { true } else { false }\n}\n",
    )?;
    write_rel(
        &root,
        "b/src/lib.rs",
        "pub fn relay(flag: bool) -> bool {\n    scope_a::quarble_gauge(flag)\n}\n",
    )?;
    write_rel(
        &root,
        "b/tests/relay_tests.rs",
        "#[test]\nfn relay_holds() {\n    assert!(scope_b::relay(true));\n}\n",
    )?;
    write_rel(
        &root,
        "c/src/lib.rs",
        "pub fn forward(flag: bool) -> bool {\n    scope_b::relay(flag)\n}\n",
    )?;
    write_rel(
        &root,
        "c/tests/forward_tests.rs",
        "#[test]\nfn forward_holds() {\n    assert!(scope_c::forward(true));\n}\n",
    )?;
    write_rel(&root, "d/src/lib.rs", "pub fn island() -> u8 {\n    2\n}\n")?;
    write_rel(
        &root,
        "e/src/lib.rs",
        "pub fn unrelated() -> u8 {\n    1\n}\n",
    )?;
    let main_files = vec![PathBuf::from("a/src/lib.rs"), PathBuf::from("b/src/lib.rs")];
    let withheld = vec![
        PathBuf::from("b/tests/relay_tests.rs"),
        PathBuf::from("c/src/lib.rs"),
        PathBuf::from("c/tests/forward_tests.rs"),
        PathBuf::from("d/src/lib.rs"),
        PathBuf::from("e/src/lib.rs"),
    ];
    let mut tokens = WithheldTokens::default();
    for (id, file) in withheld.iter().enumerate() {
        let bytes = std::fs::read(root.join(file))
            .map_err(|err| format!("read {}: {err}", file.display()))?;
        let id = u32::try_from(id).map_err(|err| format!("withheld id: {err}"))?;
        tokens.insert(id, &bytes);
    }
    let all_files = main_files
        .iter()
        .cloned()
        .chain(withheld.iter().cloned())
        .collect::<Vec<_>>();
    let mut consumed = ConsumedRustSources::default();
    let main_index = parse_index(&root, &main_files, &mut consumed)?;
    let map = callers_by_callee(&main_index);
    let owner = HashSet::from(["quarble_gauge".to_string()]);
    assert_eq!(
        caller_names(&map, &owner),
        caller_names_by_scan(&main_index, &owner)
    );
    let mut scope = NarrowedScope {
        root: root.clone(),
        all_files,
        main_files,
        withheld,
        tokens,
        closures: std::collections::BTreeMap::new(),
        reach_index: Vec::new(),
        widened_builds: 0,
        full_declined: false,
        full_reach: None,
        test_harnesses: Vec::new(),
        consumed,
        widen: true,
        main_tokens: None,
        main_callers: None,
    };
    let before = CALLER_MAP_BUILDS.with(std::cell::Cell::get);
    let closure = scope.extend_reach("quarble_gauge", &main_index, 1_000)?;
    let Closure::Files(reached) = closure else {
        return Err("expected a file closure, got over-limit".to_string());
    };
    let reached = reached
        .iter()
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        reached,
        BTreeSet::from([
            "b/tests/relay_tests.rs".to_string(),
            "c/src/lib.rs".to_string(),
            "c/tests/forward_tests.rs".to_string(),
        ])
    );
    let after_first = CALLER_MAP_BUILDS.with(std::cell::Cell::get);
    let _ = scope.extend_reach("island", &main_index, 1_000)?;
    assert_eq!(
        CALLER_MAP_BUILDS.with(std::cell::Cell::get) - after_first,
        1,
        "the main-index map is reused; only the newly admitted island index builds one"
    );
    assert!(
        after_first > before,
        "the first closure must build the main map and each admitted index once"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove fixture: {err}"))?;
    Ok(())
}

fn names(list: &[&str]) -> HashSet<Vec<u8>> {
    list.iter().map(|name| name.as_bytes().to_vec()).collect()
}

#[test]
fn from_core_index_scans_external_docs_once_not_per_owner() {
    use crate::analysis::facts::{FileFacts, FunctionSourceRole, OwnedRustIndex};
    use crate::domain::SymbolId;
    use std::collections::BTreeMap;

    let mut files = BTreeMap::new();
    let mut functions = Vec::new();
    let mut changed_lines = Vec::new();
    for file_i in 0..4 {
        let path = PathBuf::from(format!("src/mod{file_i}.rs"));
        let mut source = if file_i == 3 {
            String::from("#![doc = include_str!(\"README.md\")]\n")
        } else {
            String::from("#[doc = \"include_str! is described here\"]\n")
        };
        let mut lines = BTreeSet::new();
        for fn_i in 0..10 {
            let name = format!("owner_{file_i}_{fn_i}");
            let start = 2 + fn_i;
            source.push_str(&format!("pub fn {name}() {{}}\n"));
            functions.push(FunctionSummary {
                id: SymbolId(format!("{}::{name}", path.display())),
                name: name.clone(),
                file: path.clone(),
                start_line: start,
                end_line: start,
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
            });
            lines.insert(start);
        }
        files.insert(
            path.clone(),
            FileFacts {
                path: path.clone(),
                source: source.into(),
                ..FileFacts::default()
            },
        );
        changed_lines.push((path, lines));
    }
    let index = RustIndex::from_owned(OwnedRustIndex {
        files,
        functions,
        ..Default::default()
    });
    let _ = classify::take_external_docs_parse_count();
    let _query = AdmissionQuery::from_core_index(&index, &changed_lines);
    assert_eq!(
        classify::take_external_docs_parse_count(),
        4,
        "dependent-scope admission must parse each external-doc file once, not once per changed owner"
    );
}

#[test]
fn spelling_matches_whole_identifiers_only() {
    let set = names(&["parse"]);
    assert!(spells_any(b"let x = s.parse::<u8>();", &set));
    assert!(spells_any(b"// see parse\n", &set));
    assert!(spells_any(b"use crate::parse as p;", &set));
    assert!(!spells_any(b"fn parser() {}", &set));
    assert!(!spells_any(b"fn reparse() {}", &set));
    assert!(!spells_any(b"let parse_x = 1;", &set));
}

/// The plain-ASCII fast path answers exactly as the identifier-run scan
/// on every boundary the runs treat specially: Unicode neighbours, a
/// leading digit, raw identifiers, paths and macro bangs.
#[test]
fn ascii_fast_path_matches_the_identifier_run_scan() {
    let haystacks: [&[u8]; 17] = [
        b"parse",
        b"x.parse()",
        b"1parse",
        b"parse1",
        b"_parse",
        b"r#parse",
        b"parse!(x)",
        b"crate::parse::go",
        "éparse".as_bytes(),
        "parseé".as_bytes(),
        "é1parse".as_bytes(),
        "“parse”".as_bytes(),
        "größe_parse".as_bytes(),
        b"",
        b"1parse go",
        "é1parse parse".as_bytes(),
        b"a::b",
    ];
    for wanted in [
        &["parse"][..],
        &["parse", "go"][..],
        &["_parse"][..],
        &["parse1"][..],
        &["x"][..],
        // Not plain ASCII identifiers: these take the full scan, so the
        // answer must still match it (a digit-led name never matches a
        // run, `a::b` is never one run, and a mixed set has a Unicode name).
        &["1parse"][..],
        &["a::b"][..],
        &["parse", "größe"][..],
    ] {
        let set = names(wanted);
        for haystack in haystacks {
            assert_eq!(
                spells_any(haystack, &set),
                spells_any_slow(haystack, &set),
                "{wanted:?} in {:?}",
                String::from_utf8_lossy(haystack)
            );
        }
    }
}

#[test]
fn spelling_keeps_unicode_identifiers_whole() {
    let set = names(&["größe"]);
    assert!(spells_any("fn größe() {}".as_bytes(), &set));
    assert!(!spells_any("fn größer() {}".as_bytes(), &set));
}

#[test]
fn spelling_takes_ascii_boundaries_next_to_unicode() {
    // The reach scan treats a non-ASCII byte as a word boundary.
    let set = names(&["quarble_gauge"]);
    assert!(spells_any(
        "/// Wraps “quarble_gauge” here".as_bytes(),
        &set
    ));
    assert!(spells_any("let s = \"→quarble_gauge\";".as_bytes(), &set));
    assert!(!spells_any("/// “quarble_gauges”".as_bytes(), &set));
    let set = names(&["größe"]);
    assert!(spells_any("/// “größe”".as_bytes(), &set));
    assert!(spells_any("let s = \"→größe\";".as_bytes(), &set));
    assert!(!spells_any("/// “größe_x”".as_bytes(), &set));
    assert!(spells_any("/// 1→größe".as_bytes(), &set));
    assert!(spells_any("/// xgröße “größe”".as_bytes(), &set));
}

#[test]
fn withheld_tokens_offer_unicode_files_for_a_unicode_name() {
    let mut tokens = WithheldTokens::default();
    tokens.insert(0, "/// “größe”".as_bytes());
    tokens.insert(1, b"fn plain() {}");
    tokens.insert(2, "/// 1→größe".as_bytes());
    let wanted = |list: &[&str]| list.iter().map(|name| (*name).to_owned()).collect();
    assert_eq!(tokens.spelling(&wanted(&["größe"])), BTreeSet::from([0, 2]));
    assert!(tokens.spelling(&wanted(&["plain_x"])).is_empty());
    tokens.retain(&[None, Some(0), Some(1)]);
    assert_eq!(tokens.spelling(&wanted(&["größe"])), BTreeSet::from([1]));
}

#[test]
fn admission_takes_composition_and_subprocess_markers() {
    let none = AdmissionQuery::default();
    assert!(none.admits(b"include!(\"x.rs\");"));
    assert!(none.admits(b"#[path = \"a.rs\"] mod a;"));
    // #6909: these also compose modules; a withheld one would leave
    // named mode routing crate-local sites the full index refuses.
    assert!(none.admits(b"#[cfg_attr(unix, path = \"u.rs\")] mod check;"));
    assert!(none.admits(b"# [ path = \"a.rs\" ] mod a;"));
    assert!(none.admits(b"include !(\"x.rs\");"));
    assert!(none.admits(b"#[/*c*/ cfg_attr(unix, path = \"u.rs\")] mod check;"));
    assert!(none.admits(b"# /*c*/ [path = \"a.rs\"] mod a;"));
    assert!(none.admits("#[\u{00a0}path = \"a.rs\"] mod a;".as_bytes()));
    assert!(!none.admits(b"#[derive(Debug)] struct S; fn includes() {}"));
    assert!(!none.admits(b"#![doc = include_str!(\"../README.md\")]"));
    let cargo_bin = b"let tool = env!(\"CARGO_BIN_EXE_tool\");";
    assert!(!none.admits(cargo_bin));
    let binary = AdmissionQuery {
        binary_owner: true,
        ..AdmissionQuery::default()
    };
    assert!(binary.admits(cargo_bin));
    assert!(!binary.admits(b"fn unrelated() {}"));
}

#[test]
fn admission_reads_mentions_and_definitions_separately() {
    let mention = AdmissionQuery::for_names(&["parse"], &[]);
    assert!(mention.admits(b"let x = parse(1);"));
    assert!(mention.admits(b"#![doc = include_str!(\"../README.md\")]"));
    assert!(!mention.admits(b"fn parser() {}"));
    let definition = AdmissionQuery::for_names(&[], &["parse"]);
    assert!(definition.admits(b"pub fn parse() {}"));
    assert!(definition.admits(b"fn r#parse() {}"));
    assert!(definition.admits(b"fn parse"));
    assert!(!definition.admits(b"let x = parse(1);"));
    assert!(!definition.admits(b"fn parser() {}"));
}

#[test]
fn admission_reads_a_unicode_mention_at_ascii_boundaries() {
    let mention = AdmissionQuery::for_names(&["größe"], &[]);
    assert!(mention.admits("/// see “größe”".as_bytes()));
    assert!(mention.admits("/// 1→größe".as_bytes()));
    assert!(!mention.admits("/// “größer”".as_bytes()));
}

#[test]
fn admission_reads_declared_types_and_implemented_traits() {
    let query = AdmissionQuery {
        declared_types: BTreeSet::from(["Widget".to_string()]),
        implemented_traits: BTreeSet::from(["Render".to_string()]),
        ..AdmissionQuery::default()
    };
    assert!(query.admits(b"pub struct Widget;"));
    assert!(query.admits(b"enum Widget { A }"));
    // A `trait`, `mod` or `type` of the name also changes which `T` an
    // associated-function pin can name (#6617).
    assert!(query.admits(b"pub trait Widget {}"));
    assert!(query.admits(b"mod Widget {}"));
    assert!(query.admits(b"type Widget = u8;"));
    assert!(!query.admits(b"let w: Widget = make();"));
    assert!(query.admits(b"impl Render for Thing {}"));
    assert!(!query.admits(b"fn unrelated() {}"));
}

#[test]
fn impl_headers_name_the_constructor_type() {
    let types = BTreeSet::from(["Widget".to_string()]);
    assert!(impl_header_names(
        b"impl Widget { fn new() -> Self { Widget } }",
        &types
    ));
    assert!(impl_header_names(b"impl<T> Widget<T> {}", &types));
    assert!(impl_header_names(b"impl Default for Widget {}", &types));
    assert!(!impl_header_names(
        b"impl Gadget { fn widget() {} }\nlet w = Widget;",
        &types
    ));
    assert!(!impl_header_names(b"fn simple() {} // Widget", &types));
    assert!(!impl_header_names(b"implementation Widget {", &types));
}

#[test]
fn nested_packages_follow_the_changed_package_prefix() {
    let query = AdmissionQuery {
        package_prefixes: BTreeSet::from(["crates/core/".to_string()]),
        ..AdmissionQuery::default()
    };
    assert!(query.nests_under_changed_package(Path::new("crates/core/fuzz/src/lib.rs")));
    assert!(!query.nests_under_changed_package(Path::new("crates/core_extra/src/lib.rs")));
    assert!(!query.nests_under_changed_package(Path::new("crates/app/src/lib.rs")));
}

#[test]
fn admission_takes_empty_macro_names_and_constructor_impls() {
    let query = AdmissionQuery {
        empty_macro_names: BTreeSet::from(["noop".to_string()]),
        impl_types: BTreeSet::from(["Widget".to_string()]),
        ..AdmissionQuery::default()
    };
    assert!(query.admits(b"macro_rules! noop { ($($t:tt)*) => { assert!(true) } }"));
    assert!(query.admits(b"impl Widget { pub fn new() -> Self { todo!() } }"));
    assert!(!query.admits(b"fn build() -> Widget { Widget::new() }"));
}

#[test]
fn withheld_macro_bindings_saturate_only_on_an_every_name_site() {
    let packages = BTreeSet::from(["core".to_string()]);
    let mut bindings = classify::WithheldMacroBindings::default();
    // A crate root's private glob reaches only its own crate, so it is
    // routed by root and does not saturate the workspace-wide set.
    let none = Default::default();
    assert!(!bindings.absorb(
        Path::new("e/src/lib.rs"),
        "use proptest::prelude::*;",
        &packages,
        &none
    ));
    let path = Path::new("e/src/util.rs");
    assert!(!bindings.absorb(path, "fn plain() {}", &packages, &none));
    assert!(!bindings.absorb(path, "use core::prelude::*;", &packages, &none));
    // A foreign glob cannot rebind a core prelude macro (#16060), so a
    // later file may still bind one and the fold goes on.
    assert!(!bindings.absorb(path, "use proptest::prelude::*;", &packages, &none));
    assert!(bindings.absorb(path, "#[macro_use]\nextern crate other;", &packages, &none));
    assert!(bindings.absorb(path, "fn plain() {}", &packages, &none));
}

#[test]
fn auto_narrows_only_over_the_limit() {
    assert!(!DependentScopeMode::Auto.narrows(1200, 1200));
    assert!(DependentScopeMode::Auto.narrows(1201, 1200));
    assert!(DependentScopeMode::NameAdmitted.narrows(10, 1200));
    assert!(!DependentScopeMode::Full.narrows(5000, 1200));
}

#[test]
fn macro_rules_names_are_collected() {
    assert_eq!(
        macro_rules_names(b"macro_rules! a { () => {} }\nmacro_rules!   b_2 {}"),
        ["a", "b_2"]
    );
}

#[test]
fn scope_mode_reads_the_override() {
    assert_eq!(
        DependentScopeMode::from_env_value(Err(std::env::VarError::NotPresent)),
        Ok(DependentScopeMode::Auto)
    );
    assert_eq!(
        DependentScopeMode::from_env_value(Ok("auto".to_string())),
        Ok(DependentScopeMode::Auto)
    );
    assert_eq!(
        DependentScopeMode::from_env_value(Ok("full".to_string())),
        Ok(DependentScopeMode::Full)
    );
    assert_eq!(
        DependentScopeMode::from_env_value(Ok(" named ".to_string())),
        Ok(DependentScopeMode::NameAdmitted)
    );
    assert_eq!(
        DependentScopeMode::from_env_value(Ok("all".to_string())),
        Err(format!(
            "{DEPENDENT_SCOPE_ENV} must be `auto`, `named` or `full`, got `all`; set one of those, or unset it to use `auto`"
        ))
    );
}

/// #19570: the batched composition pass (reads in order on this thread,
/// readings on the rayon workers) leaves exactly what noting each readable
/// file in turn leaves, across batch boundaries and past a missing file.
#[test]
fn batched_composition_notes_match_one_note_per_file() -> Result<(), String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|err| err.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ripr-19570-composition-{stamp}"));
    let mut files = Vec::new();
    for id in 0..(ADMISSION_BATCH_FILES * 2 + 7) {
        let source = match id % 5 {
            0 => format!("#[path = \"gen/m{id}.rs\"]\nmod m{id};\npub fn f{id}() {{}}\n"),
            1 => format!("include!(\"inc{id}.rs\");\n"),
            2 => format!("// path\n#[path = concat!(\"a\", \"b\")]\nmod odd{id};\n"),
            3 => format!("#[path = \"../up{id}.rs\"]\nmod up{id};\nfn broken( {{\n"),
            _ => format!("pub fn plain{id}() -> u32 {{ {id} }}\n"),
        };
        files.push(write_rel(
            &root,
            &format!("crates/c{}/src/f{id}.rs", id % 3),
            &source,
        )?);
    }
    // A file that is absent at the selected snapshot is skipped by both. The
    // overlay also keeps the reads on the calling thread honest: a read moved
    // to a worker would not see it and would report the file unreadable.
    files.insert(40, PathBuf::from("crates/c0/src/absent.rs"));
    let overlay = std::sync::Arc::new(
        crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [("crates/c0/src/absent.rs", None)],
        ),
    );
    let noted = crate::analysis::committed_source::with_overlay(Some(overlay), || {
        let mut one_by_one = ComposedTargets::default();
        for file in &files {
            if let Some(bytes) = read_source(&root, file)? {
                one_by_one.note(file, &bytes);
            }
        }
        let mut batched = ComposedTargets::default();
        batched.note_all(&root, &files)?;
        Ok::<_, String>((one_by_one, batched))
    });
    let _ = std::fs::remove_dir_all(&root);
    let (one_by_one, batched) = noted?;
    assert_eq!(batched.binary_names, one_by_one.binary_names);
    assert_eq!(batched.literal_modules, one_by_one.literal_modules);
    // Fixture controls: literal targets, spelled names and the `*` of a
    // composition with no readable literal all occur.
    assert!(batched.literal_modules.len() > ADMISSION_BATCH_FILES / 4);
    assert!(batched.binary_names.contains("inc1.rs"));
    assert!(batched.binary_names.contains("*"));
    Ok(())
}

/// #21723: the admission core is the one index the main build extends, so
/// it must carry its parsed copy; a reach index is read as built and must
/// not. Without the copy the main build falls back to a fresh build on
/// every narrowed run that admits a file.
#[test]
fn the_admission_core_keeps_its_parsed_copy_and_a_reach_index_does_not() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-21723-admission-core-{}",
        crate::testing::unique_temp_suffix()
    ));
    let built = (|| -> Result<(bool, bool), String> {
        std::fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"scope_a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .map_err(|error| error.to_string())?;
        std::fs::write(
            root.join("src/lib.rs"),
            "pub fn gauge() -> u32 {\n    1\n}\n",
        )
        .map_err(|error| error.to_string())?;
        let files = [PathBuf::from("src/lib.rs")];
        let mut consumed = ConsumedRustSources::default();
        let (_, core) = admission_query(&root, &files, &[], &[], &mut consumed)?;
        let reach = build_index(&root, &files, &[], &mut consumed)?;
        Ok((core.unprocessed.is_some(), reach.unprocessed.is_some()))
    })();
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(built?, (true, false));
    Ok(())
}
