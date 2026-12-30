#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

/// The rebase prefix must be composed from the same stable identity
/// text the symbol id uses, never from `file.display()`: identity is
/// canonical `/`-separated text (#3469 family) while `file` keeps the
/// producing host's separators, and a filename `%` makes the two
/// forms diverge on every host — so this pins the contract on Linux
/// CI too, where the Windows separator mismatch itself cannot run
/// (#3638 review).
#[test]
fn rebase_prefix_uses_the_stable_identity_form_not_display() {
    let mut parents = BTreeMap::new();
    parents.insert(
        PathBuf::from("src/frag_50%.rs"),
        ResolvedIncludeParent {
            parent: PathBuf::from("src/lib.rs"),
            requires_test: false,
        },
    );
    let mut function = crate::analysis::rust_index::FunctionFact {
        id: crate::domain::SymbolId("src/frag_50%25.rs::impl W::f".to_string()),
        name: "f".to_string(),
        file: PathBuf::from("src/frag_50%.rs"),
        start_line: 1,
        end_line: 2,
        body: "fn f() {}".into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        returns: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        source_role: crate::analysis::facts::FunctionSourceRole::Production,
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        impl_attrs: Vec::new(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        item: Default::default(),
        impl_context: Default::default(),
    };
    super::rebase_function_identity(&mut function, &parents);
    assert_eq!(function.id.0, "src/lib.rs::impl W::f");
}

#[test]
fn include_macro_prefilter_rejects_common_identifier_mentions() {
    assert!(!might_contain_include_macro("include_str!(\"data\")"));
    assert!(!might_contain_include_macro("let included = true;"));
    assert!(!might_contain_include_macro("preinclude!(\"fragment.rs\")"));
}

#[test]
fn include_macro_prefilter_accepts_token_separating_trivia() {
    assert!(might_contain_include_macro("include!(\"fragment.rs\")"));
    assert!(might_contain_include_macro(
        "include \n ! (\"fragment.rs\")"
    ));
    assert!(might_contain_include_macro(
        "include /* outer /* nested */ comment */ ! (\"fragment.rs\")"
    ));
    assert!(might_contain_include_macro(
        "include // why this fragment\n ! (\"fragment.rs\")"
    ));
}

#[test]
fn traversal_above_repository_root_is_rejected() {
    assert_eq!(
        repository_relative_target(Path::new("src/lib.rs"), Path::new("../shared.rs")),
        Some(PathBuf::from("shared.rs"))
    );
    assert_eq!(
        repository_relative_target(Path::new("src/lib.rs"), Path::new("../../escaped.rs")),
        None
    );
}

#[test]
fn include_depth_over_bound_invalidates_the_chain() {
    let mut parents = BTreeMap::new();
    for depth in 0..=MAX_INCLUDE_DEPTH {
        parents.insert(
            PathBuf::from(format!("src/fragment-{depth}.rs")),
            ResolvedIncludeParent {
                parent: if depth == MAX_INCLUDE_DEPTH {
                    PathBuf::from("src/lib.rs")
                } else {
                    PathBuf::from(format!("src/fragment-{}.rs", depth + 1))
                },
                requires_test: false,
            },
        );
    }

    let limited = cycle_or_depth_limited_children(&parents);

    assert!(limited.contains(Path::new("src/fragment-0.rs")));
    assert!(limited.len() > MAX_INCLUDE_DEPTH);
}

#[test]
fn include_resource_limits_are_inclusive_and_bounded() {
    assert!(include_edge_count_within_limit(MAX_INCLUDE_EDGES));
    assert!(!include_edge_count_within_limit(MAX_INCLUDE_EDGES + 1));

    let at_limit = "x".repeat(MAX_INCLUDED_FILE_BYTES);
    let over_limit = "x".repeat(MAX_INCLUDED_FILE_BYTES + 1);
    assert!(included_file_within_size_limit(&at_limit));
    assert!(!included_file_within_size_limit(&over_limit));
}

/// One parent whose include invocations disagree on the cfg-test
/// requirement resolves to no single context: the child keeps its
/// standalone roles and the conflict is named (#3533).
#[test]
fn conflicting_include_requirements_fail_closed() -> Result<(), String> {
    // Producer level: the invocation's own attributes classify through
    // the shared cfg authority.
    let source = "include!(\"fragment.rs\");\n\n#[cfg(test)]\ninclude!(\"fragment.rs\");\n";
    let directives =
        crate::analysis::syntax::rust_include_directives(Path::new("src/lib.rs"), source, 16)?;
    assert_eq!(directives.len(), 2);
    assert!(!directives[0].requires_test);
    assert!(directives[1].requires_test);
    Ok(())
}

use crate::analysis::facts::{FileFacts, RustIndex};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

fn include_resolution_snapshot(index: &RustIndex) -> IncludeResolutionSnapshot {
    IncludeResolutionSnapshot {
        include_parents: index.include_parents.clone(),
        include_limitations: index.include_limitations.clone(),
        include_targets: index.include_targets.clone(),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct IncludeResolutionSnapshot {
    include_parents: BTreeMap<PathBuf, ResolvedIncludeParent>,
    include_limitations: Vec<RustIncludeLimitation>,
    include_targets: BTreeSet<PathBuf>,
}

fn manual_index(sources: &[(&str, &str)]) -> RustIndex {
    let mut index = RustIndex::default();
    for (relative, source) in sources {
        let path = PathBuf::from(relative);
        index.insert_file(
            path.clone(),
            FileFacts {
                path,
                source: Arc::from(*source),
                ..FileFacts::default()
            },
            true,
        );
    }
    index
}

fn write_fixture(root: &Path, sources: &[(&str, &str)]) -> std::io::Result<()> {
    for (relative, source) in sources {
        let path = root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, source)?;
    }
    Ok(())
}

/// Pre-#9214 serial loop: parse each candidate file only when reached and
/// stop reading later files once the edge budget is exhausted.
fn resolve_repository_local_includes_serial_reference(root: &Path, index: &mut RustIndex) {
    let mut limitations = Vec::new();
    let mut edges = Vec::new();
    let mut directive_count = 0;
    let mut edge_limit_exceeded = false;
    let canonical_root = std::fs::canonicalize(root).ok();

    'files: for (parent, facts) in &index.files {
        if facts.used_lexical_fallback || !might_contain_include_macro(&facts.source) {
            continue;
        }
        let directives = match rust_include_directives(parent, &facts.source, MAX_INCLUDE_EDGES) {
            Ok(directives) => directives,
            Err(reason_code) => {
                limitations.push(limitation(parent, 0, "include!", &reason_code));
                continue;
            }
        };
        for directive in directives {
            directive_count += 1;
            if !include_edge_count_within_limit(directive_count) {
                edge_limit_exceeded = true;
                break 'files;
            }
            if !directive.is_file_level {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_nested_module_context",
                ));
                continue;
            }
            let Some(literal) = directive.literal_path else {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_dynamic_expression",
                ));
                continue;
            };
            let Some(candidate) = repository_relative_target(parent, &literal) else {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_path_outside_repository",
                ));
                continue;
            };
            let full = root.join(&candidate);
            let canonical_target = match std::fs::canonicalize(&full) {
                Ok(path) => path,
                Err(_) => {
                    limitations.push(limitation(
                        parent,
                        directive.line,
                        &directive.expression,
                        "rust_include_target_missing",
                    ));
                    continue;
                }
            };
            if canonical_root
                .as_ref()
                .is_none_or(|root| !canonical_target.starts_with(root))
            {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_symlink_escape",
                ));
                continue;
            }
            let Some(target_facts) = index.files.get(&candidate) else {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_target_not_indexed",
                ));
                continue;
            };
            if !included_file_within_size_limit(&target_facts.source) {
                limitations.push(limitation(
                    parent,
                    directive.line,
                    &directive.expression,
                    "rust_include_file_too_large",
                ));
                continue;
            }
            edges.push((
                candidate,
                parent.clone(),
                directive.line,
                directive.expression,
                directive.requires_test,
            ));
        }
    }

    edges.sort();
    if edge_limit_exceeded {
        limitations.push(limitation(
            Path::new("."),
            0,
            "include!",
            "rust_include_edge_limit_exceeded",
        ));
        index.include_parents.clear();
        sort_limitations(&mut limitations);
        index.include_limitations = limitations;
        return;
    }

    let mut parents_by_child: BTreeMap<PathBuf, Vec<(PathBuf, usize, String, bool)>> =
        BTreeMap::new();
    index.include_targets = edges.iter().map(|(child, ..)| child.clone()).collect();
    for (child, parent, line, expression, requires_test) in edges {
        parents_by_child
            .entry(child)
            .or_default()
            .push((parent, line, expression, requires_test));
    }

    let mut parents = BTreeMap::new();
    for (child, owners) in parents_by_child {
        let distinct = owners
            .iter()
            .map(|(parent, _, _, _)| parent)
            .collect::<BTreeSet<_>>();
        let requirements = owners
            .iter()
            .map(|(_, _, _, requires_test)| *requires_test)
            .collect::<BTreeSet<_>>();
        if distinct.len() != 1 {
            for (parent, line, expression, _) in owners {
                limitations.push(limitation(
                    &parent,
                    line,
                    &expression,
                    "rust_include_ambiguous_parent",
                ));
            }
            continue;
        }
        if requirements.len() != 1 {
            for (parent, line, expression, _) in owners {
                limitations.push(limitation(
                    &parent,
                    line,
                    &expression,
                    "rust_include_conflicting_cfg_requirement",
                ));
            }
            continue;
        }
        if let Some((parent, _, _, requires_test)) = owners.into_iter().next() {
            parents.insert(
                child,
                ResolvedIncludeParent {
                    parent,
                    requires_test,
                },
            );
        }
    }

    let unsafe_children = cycle_or_depth_limited_children(&parents);
    for child in &unsafe_children {
        let parent = match parents.get(child) {
            Some(edge) => edge.parent.as_path(),
            None => Path::new("."),
        };
        limitations.push(limitation(
            parent,
            0,
            &format!("include!({})", child.display()),
            "rust_include_cycle_or_depth_limit",
        ));
    }
    parents.retain(|child, _| !unsafe_children.contains(child));

    index.include_parents = parents;
    sort_limitations(&mut limitations);
    index.include_limitations = limitations;
    rebase_function_identities(index);
}

#[test]
fn parallel_include_resolution_matches_serial_reference() -> Result<(), Box<dyn std::error::Error>>
{
    let root = std::env::temp_dir().join(format!(
        "ripr-includes-parallel-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut files: Vec<(String, String)> = vec![
        ("src/frag_a.rs".into(), "pub fn a() {}\n".into()),
        ("src/frag_b.rs".into(), "pub fn b() {}\n".into()),
        ("src/frag_c.rs".into(), "pub fn c() {}\n".into()),
        (
            "src/lib.rs".into(),
            "include!(\"frag_a.rs\");\ninclude!(\"frag_b.rs\");\n".into(),
        ),
        ("src/other.rs".into(), "include!(\"frag_c.rs\");\n".into()),
        (
            "src/bad.rs".into(),
            "mod inner { include!(\"frag_a.rs\"); }\ninclude!(\"missing.rs\");\n".into(),
        ),
    ];
    let mut early = String::new();
    for _ in 0..MAX_INCLUDE_EDGES {
        early.push_str("include!(\"frag_a.rs\");\n");
    }
    files.push(("src/early.rs".into(), early));
    files.push(("src/late.rs".into(), "include!(\"frag_b.rs\");\n".into()));

    let borrowed: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, source)| (path.as_str(), source.as_str()))
        .collect();
    write_fixture(&root, &borrowed)?;

    let mut parallel = manual_index(&borrowed);
    resolve_repository_local_includes(&root, &mut parallel);
    let parallel_snapshot = include_resolution_snapshot(&parallel);

    let mut serial = manual_index(&borrowed);
    resolve_repository_local_includes_serial_reference(&root, &mut serial);
    let serial_snapshot = include_resolution_snapshot(&serial);

    assert_eq!(parallel_snapshot, serial_snapshot);
    assert!(
        parallel_snapshot
            .include_limitations
            .iter()
            .any(|limit| limit.reason_code == "rust_include_edge_limit_exceeded"),
        "{:?}",
        parallel_snapshot.include_limitations
    );
    fs::remove_dir_all(&root)?;
    Ok(())
}

/// An index extended in place can carry the target set an earlier pass
/// found; the budget-overflow path must leave none, as a fresh build does.
#[test]
fn edge_budget_overflow_leaves_no_stale_include_targets() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-include-overflow-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut many = String::new();
    for _ in 0..=MAX_INCLUDE_EDGES {
        many.push_str("mod m { include!(\"frag.rs\"); }\n");
    }
    let sources = [
        ("src/lib.rs", many.as_str()),
        ("src/frag.rs", "pub fn f() {}\n"),
    ];
    write_fixture(&root, &sources).map_err(|error| error.to_string())?;
    let mut index = manual_index(&sources);
    index.include_targets.insert(PathBuf::from("src/frag.rs"));
    resolve_repository_local_includes(&root, &mut index);
    let _ = fs::remove_dir_all(&root);
    assert!(index.include_parents.is_empty());
    assert!(index.include_targets.is_empty());
    assert!(
        index
            .include_limitations
            .iter()
            .any(|limit| limit.reason_code == "rust_include_edge_limit_exceeded")
    );
    Ok(())
}

#[test]
fn added_file_rebase_check_reads_parsed_directives_not_mentions() {
    let path = Path::new("src/added.rs");
    let kept: BTreeSet<&Path> = [Path::new("src/lib.rs"), Path::new("src/x.rs")].into();
    // A mention in a comment, a string, a similarly named macro or a
    // macro definition body is not an `include!` invocation.
    for mention in [
        "// include!(\"x.rs\") is documented here\npub fn a() {}\n",
        "pub fn a() -> &'static str { \"include!(\\\"x.rs\\\")\" }\n",
        "pub fn a() { let _ = include_str!(\"x.rs\"); }\n",
        "macro_rules! m { () => { include!(\"x.rs\") } }\npub fn a() {}\n",
    ] {
        assert!(
            !added_file_may_rebase_includes(path, mention, &kept),
            "mention must not count: {mention}"
        );
    }
    // A real invocation counts at file level, nested, attributed, with
    // token-separating trivia, and when the parser refuses the file.
    for directive in [
        "include!(\"x.rs\");\n",
        "#[cfg(test)]\ninclude!(\"x.rs\");\n",
        "include /* why */ ! (\"x.rs\");\n",
        "include!(\"x.rs\"); fn broken( {\n",
    ] {
        assert!(
            added_file_may_rebase_includes(path, directive, &kept),
            "directive must count: {directive}"
        );
    }
    // An inert directive that spends the shared edge budget is refused
    // after the merge by `RetainedIncludeView`, not by this pre-check
    // (#12947).
    // An invocation that cannot become an edge only records a limitation.
    for inert in [
        "include!(\"missing.rs\");\n",
        "mod m { include!(\"x.rs\"); }\n",
        "include!(concat!(env!(\"OUT_DIR\"), \"/x.rs\"));\n",
        "include!(\"../../escaped.rs\");\n",
    ] {
        assert!(
            !added_file_may_rebase_includes(path, inert, &kept),
            "inert directive must not count: {inert}"
        );
    }
}

/// Reusing a same-run core for a workspace that adds a file which only
/// mentions `include!` extends the index in place, and a real `include!`
/// still takes the fresh build; both equal a fresh build over the target.
#[test]
fn added_file_mentioning_include_extends_in_place_and_real_include_rebuilds() -> Result<(), String>
{
    use crate::analysis::facts::{
        build_extensible_analysis_index_from_loaded_files, index_build_probe,
        reuse_cached_index_in_run,
    };
    let root = std::env::temp_dir().join(format!(
        "ripr-include-rebase-{}-{}",
        std::process::id(),
        NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed)
    ));
    let plain_core = [
        ("Cargo.toml", "[package]\nname='demo'\nversion='0.0.0'\n"),
        ("src/lib.rs", "pub fn base() -> u8 { 1 }\n"),
        ("src/frag.rs", "pub fn fragment() -> u8 { 2 }\n"),
    ];
    // A core that already rebased `frag.rs` through a real edge.
    let edge_core = [
        ("Cargo.toml", "[package]\nname='demo'\nversion='0.0.0'\n"),
        (
            "src/lib.rs",
            "include!(\"frag.rs\");\npub fn base() -> u8 { 1 }\n",
        ),
        ("src/frag.rs", "pub fn fragment() -> u8 { 2 }\n"),
    ];
    let load = |names: &[(&str, &str)]| -> Vec<(PathBuf, Vec<u8>)> {
        names
            .iter()
            .filter(|(path, _)| path.ends_with(".rs"))
            .map(|(path, source)| (PathBuf::from(path), source.as_bytes().to_vec()))
            .collect()
    };
    let snapshot = |index: &RustIndex| -> Result<String, String> {
        Ok(format!(
            "{:?}|{}|{}",
            include_resolution_snapshot(index),
            serde_json::to_string(&index.functions().iter().collect::<Vec<_>>())
                .map_err(|error| error.to_string())?,
            index
                .files()
                .keys()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(",")
        ))
    };
    for (core_sources, added_source, expect_rebuild) in [
        (
            plain_core,
            "// include!(\"frag.rs\")\npub fn added() -> &'static str { \"include!\" }\n",
            0usize,
        ),
        // An include whose target the merged index does not hold records
        // a limitation only; it is not an edge.
        (
            plain_core,
            "include!(\"nope.rs\");\npub fn added() -> u8 { 3 }\n",
            0usize,
        ),
        (
            plain_core,
            "include!(\"frag.rs\");\npub fn added() -> u8 { 3 }\n",
            1usize,
        ),
        // With a rebased edge in the core, an inert directive that leaves
        // the retained include view and the edge budget intact extends in
        // place too (#12947), as does a plain mention.
        (
            edge_core,
            "mod m { include!(\"nope.rs\"); }\npub fn added() -> u8 { 3 }\n",
            0usize,
        ),
        (
            edge_core,
            "// include!(\"nope.rs\")\npub fn added() -> u8 { 3 }\n",
            0usize,
        ),
    ] {
        write_fixture(&root, &core_sources).map_err(|error| error.to_string())?;
        let mut target_sources = core_sources.to_vec();
        target_sources.push(("src/added.rs", added_source));
        write_fixture(&root, &[("src/added.rs", added_source)])
            .map_err(|error| error.to_string())?;
        let core =
            build_extensible_analysis_index_from_loaded_files(&root, &load(&core_sources), &[])?;
        let target = load(&target_sources);
        let (reused, rebuilds) = index_build_probe::observe_rebase_fallbacks(|| {
            reuse_cached_index_in_run(core, &root, &target, &[])
        });
        let reused = reused?;
        assert_eq!(rebuilds, expect_rebuild, "{added_source}");
        let fresh = build_extensible_analysis_index_from_loaded_files(&root, &target, &[])?;
        assert_eq!(
            snapshot(&reused.index)?,
            snapshot(&fresh.index)?,
            "{added_source}"
        );
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

/// An include literal climbing past the repository root refuses rather than
/// folding a leading `..` away (#19173).
#[test]
fn repository_relative_target_refuses_an_escaping_literal() {
    let parent = Path::new("src/lib.rs");
    assert_eq!(
        repository_relative_target(parent, Path::new("../../x.rs")),
        None
    );
    assert_eq!(
        repository_relative_target(parent, Path::new("../x.rs")),
        Some(PathBuf::from("x.rs"))
    );
}
