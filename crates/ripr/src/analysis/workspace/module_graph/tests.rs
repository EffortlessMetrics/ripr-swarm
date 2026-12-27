use super::*;

thread_local! {
    pub(super) static MANIFEST_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn scoped_check_parses_virtual_and_member_manifests_once_for_compiled_files() -> Result<(), String>
{
    let root = fixture(
        "manifest-parses",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers=['member']\nresolver='2'\n",
            ),
            ("member/Cargo.toml", MANIFEST),
            ("member/src/lib.rs", "pub mod one;\npub mod two;\n"),
            ("member/src/one.rs", "pub fn one(x: u32) -> u32 { x + 2 }\n"),
            ("member/src/two.rs", "pub fn two(x: u32) -> u32 { x + 2 }\n"),
        ],
    )?;
    eprintln!("Scoped check fixture at {}", root.display());
    let mut diff = String::new();
    for name in ["one", "two"] {
        let path = format!("member/src/{name}.rs");
        diff.push_str(&format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-pub fn {name}(x: u32) -> u32 {{ x + 1 }}\n+pub fn {name}(x: u32) -> u32 {{ x + 2 }}\n"
        ));
    }
    let patch = root.join("change.diff");
    std::fs::write(&patch, diff).map_err(|error| error.to_string())?;
    MANIFEST_PARSES.set(0);
    let output = crate::check_workspace(crate::CheckInput {
        root: root.clone(),
        base: Some("HEAD".to_owned()),
        diff_file: Some(patch),
        ..Default::default()
    })?;
    assert_eq!(output.summary.changed_rust_files, 2);
    assert_eq!(output.summary.probes, 2);
    assert_eq!(output.summary.no_static_path, 2);
    assert_eq!(
        MANIFEST_PARSES.get(),
        2,
        "one parse per manifest in the module walk"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn shared_prefix_len_matches_the_component_comparison() {
    let paths = [
        "crates/a/src/lib.rs",
        "crates/a/src/lib/mod.rs",
        "crates/a/src/libx.rs",
        "crates/ab/src/lib.rs",
        "crates/a",
        "crates/a/",
        "./crates/a/src/lib.rs",
        "crates/./a/src/lib.rs",
        "crates//a/src/lib.rs",
        "/abs/crates/a/src/lib.rs",
        "src/lib.rs",
        "src",
        "",
    ];
    for left in paths {
        for right in paths {
            let (left, right) = (Path::new(left), Path::new(right));
            let expected = left
                .components()
                .zip(right.components())
                .take_while(|(left, right)| left == right)
                .count();
            assert_eq!(
                shared_prefix_len(left, right),
                expected,
                "{left:?} vs {right:?}"
            );
        }
    }
}

#[test]
fn workspace_listing_reads_a_root_given_as_the_current_directory() -> Result<(), String> {
    // #6965: `ripr check` from the workspace directory passes an empty
    // root. The listing must still read it, with entries spelled
    // relative to it, or no orphan verdict can ever be proved.
    // `cargo test` runs in the package directory; the lock keeps a
    // test that changes it from racing this read.
    let _cwd = crate::testing::cwd_lock::hold_cwd();
    let listing = list_workspace(Path::new(""))
        .ok_or_else(|| "the current directory must be listed".to_string())?;
    assert!(
        listing
            .rust_files
            .iter()
            .any(|file| file == Path::new("src/lib.rs")),
        "entries keep the root-relative spelling"
    );
    assert!(
        listing
            .manifest_dirs
            .iter()
            .any(|dir| dir.as_os_str().is_empty())
    );
    Ok(())
}

fn fixture(name: &str, files: &[(&str, &str)]) -> Result<PathBuf, String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = std::env::temp_dir().join(format!("ripr-module-graph-{name}-{stamp}"));
    for (path, text) in files {
        let path = root.join(path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&path, text).map_err(|error| error.to_string())?;
    }
    Ok(root)
}

fn evidence_for(root: &Path, candidates: &[&str]) -> SourceRoleContext {
    let mut context = SourceRoleContext::empty();
    apply_module_graph_evidence(root, &mut context, candidates.iter().map(Path::new));
    context
}

const MANIFEST: &str = "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n";

#[test]
fn read_ahead_holds_at_most_its_pending_limit() -> Result<(), String> {
    let mut files = vec![("Cargo.toml".to_owned(), MANIFEST.to_owned())];
    let mut lib = String::new();
    for index in 0..12 {
        lib.push_str(&format!("mod m{index:02};\n"));
        files.push((format!("src/m{index:02}.rs"), String::new()));
    }
    files.push(("src/lib.rs".to_owned(), lib));
    let files = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect::<Vec<_>>();
    let root = fixture("read-ahead-limit", &files)?;
    let package = lexical(&normalize(&root));
    let path = |relative: &str| lexical(&normalize(&root.join(relative)));
    let mut unbounded = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert!(unbounded.find(&root, &[path("src/m00.rs")]).is_some());
    assert!(
        unbounded.read_ahead.len() > 2,
        "fixture control: the default limit reads more than two siblings ahead"
    );
    let mut bounded = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    bounded.pending_read_ahead_limit = 2;
    assert!(bounded.find(&root, &[path("src/m00.rs")]).is_some());
    assert!(
        bounded.read_ahead.len() <= 2,
        "{}",
        bounded.read_ahead.len()
    );
    assert_eq!(bounded.find(&root, &[path("src/missing.rs")]), None);
    assert!(bounded.read_ahead.is_empty());
    // The bound changes what is read early, not what the walk expands.
    assert_eq!(unbounded.find(&root, &[path("src/missing.rs")]), None);
    assert_eq!(
        bounded.scans.keys().collect::<Vec<_>>(),
        unbounded.scans.keys().collect::<Vec<_>>()
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_serves_a_stored_scan_instead_of_parsing_the_file() -> Result<(), String> {
    // The stored scan for `mod a;` is forged to declare `forged`, which
    // the text does not: the walk reaching `forged.rs` proves the bundle,
    // not a parse, supplied the edges. A second workspace with the same
    // files and no bundle is the control. The bundle is written before
    // the first scan because a process loads each directory's bundle once.
    let lib = "mod a;\n";
    let files = [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", lib),
        ("src/a.rs", ""),
        ("src/forged.rs", ""),
    ];
    let reaches_forged = |name: &str, seed: bool| -> Result<Option<Origin>, String> {
        let root = fixture(name, &files)?;
        if seed {
            let mut forged = rust_module_tree_scan(lib);
            forged.edges.push(RustModuleTreeEdge::Default {
                inline: Vec::new(),
                name: "forged".to_string(),
            });
            RepoModuleTreeScanCache::at(&root)
                .store(&BTreeMap::from([(module_tree_scan_key(lib), forged)]))?;
        }
        let package = lexical(&normalize(&root));
        let target = lexical(&normalize(&root.join("src/forged.rs")));
        let mut walk = PackageWalk::new(&root, &package)
            .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
        let origin = walk.find(&root, &[target]);
        std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
        Ok(origin)
    };
    assert_ne!(
        reaches_forged("stored-scan-control", false)?,
        Some(Origin::Production),
        "control: no module declares forged.rs"
    );
    assert_eq!(
        reaches_forged("stored-scan-seeded", true)?,
        Some(Origin::Production)
    );
    Ok(())
}

#[test]
fn evidence_pass_stores_the_scans_it_made_for_the_next_run() -> Result<(), String> {
    let lib = "mod a;\n";
    let root = fixture(
        "stores-scans",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", lib),
            ("src/a.rs", ""),
        ],
    )?;
    evidence_for(&root, &["src/a.rs"]);
    let stored = RepoModuleTreeScanCache::at(&root).load();
    assert_eq!(
        stored.get(&module_tree_scan_key(lib)),
        Some(&rust_module_tree_scan(lib))
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn read_ahead_leaves_completeness_to_the_files_the_walk_expands() -> Result<(), String> {
    // `zz.rs` is not UTF-8, so expanding it makes the walk incomplete.
    // Reading it ahead must not: the walk finds `a.rs` first.
    let root = fixture(
        "read-ahead",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", "mod a;\nmod zz;\n"),
            ("src/a.rs", ""),
        ],
    )?;
    std::fs::write(root.join("src/zz.rs"), [0xff_u8, 0xfe]).map_err(|error| error.to_string())?;
    let package = lexical(&normalize(&root));
    let path = |relative: &str| lexical(&normalize(&root.join(relative)));
    let mut walk = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        walk.find(&root, &[path("src/a.rs")]),
        Some(Origin::Production)
    );
    assert!(
        walk.read_ahead.contains_key(&path("src/zz.rs")),
        "fixture control: the unreadable sibling was read ahead"
    );
    assert!(!walk.scans.contains_key(&path("src/zz.rs")));
    assert!(walk.complete, "a file read ahead but never expanded");
    // Exhausting the walk expands `zz.rs`, and only then does it count.
    assert_eq!(walk.find(&root, &[path("src/missing.rs")]), None);
    assert!(walk.scans.contains_key(&path("src/zz.rs")));
    assert!(!walk.complete);
    assert!(!walk.proves_unreached());
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_follows_mod_rs_bin_roots_and_evidence_roots() -> Result<(), String> {
    let root = fixture(
        "anchors",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", "pub mod a;\n"),
            ("src/a/mod.rs", "pub mod b;\n"),
            ("src/a/b.rs", ""),
            ("src/bin/tool.rs", "mod cli;\nfn main() {}\n"),
            ("src/bin/cli.rs", ""),
            (
                "tests/it.rs",
                "#[path = \"../src/shared_by_tests.rs\"]\nmod shared;\n",
            ),
            ("src/shared_by_tests.rs", ""),
            ("src/orphan.rs", ""),
            ("src/a/orphan.rs", ""),
        ],
    )?;
    let context = evidence_for(
        &root,
        &[
            "src/a/b.rs",
            "src/bin/cli.rs",
            "src/shared_by_tests.rs",
            "src/orphan.rs",
            "src/a/orphan.rs",
        ],
    );
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([
            PathBuf::from("src/a/orphan.rs"),
            PathBuf::from("src/orphan.rs")
        ])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_expands_a_file_under_every_anchor_that_reaches_it() -> Result<(), String> {
    // `foo.rs` is both `mod foo;` (children under `src/foo/`) and a
    // `#[path]` module (children beside it): rustc compiles both.
    let root = fixture(
        "two-anchors",
        &[
            ("Cargo.toml", MANIFEST),
            (
                "src/lib.rs",
                "mod foo;\n#[path = \"foo.rs\"]\nmod foo_again;\n",
            ),
            ("src/foo.rs", "mod bar;\n"),
            ("src/foo/bar.rs", ""),
            ("src/bar.rs", ""),
        ],
    )?;
    let context = evidence_for(&root, &["src/foo/bar.rs", "src/bar.rs"]);
    assert!(context.module_graph_orphans.is_empty(), "{context:?}");
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn another_packages_path_edge_and_unknown_macros_block_the_orphan_verdict() -> Result<(), String> {
    // Crate `a` compiles `b/src/proto.rs` through `#[path]`; `b` never
    // declares it. `c` calls a dependency's item macro, which may
    // expand to `mod generated;`. Neither file is an orphan; `b`'s
    // undeclared `stray.rs` still is.
    let root = fixture(
        "cross-package",
        &[
            ("a/Cargo.toml", MANIFEST),
            (
                "a/src/lib.rs",
                "#[path = \"../../b/src/proto.rs\"]\nmod proto;\n",
            ),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/proto.rs", ""),
            ("b/src/stray.rs", ""),
            ("c/Cargo.toml", MANIFEST),
            ("c/src/lib.rs", "decl::declare_mod!(generated);\n"),
            ("c/src/generated.rs", ""),
        ],
    )?;
    let context = evidence_for(
        &root,
        &["b/src/proto.rs", "b/src/stray.rs", "c/src/generated.rs"],
    );
    // `c`'s macro could equally expand to a `#[path]` into `b`, so it
    // leaves every verdict in the workspace unknown.
    assert!(
        context.module_graph_orphans.is_empty(),
        "{:?}",
        context.module_graph_orphans
    );
    std::fs::remove_file(root.join("c/src/lib.rs")).map_err(|error| error.to_string())?;
    let context = evidence_for(
        &root,
        &["b/src/proto.rs", "b/src/stray.rs", "c/src/generated.rs"],
    );
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs")])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn a_non_utf8_file_in_another_package_leaves_the_orphan_verdict() -> Result<(), String> {
    // #20777: rustc refuses a source file that is not UTF-8, so `b`'s
    // broken test declares nothing and cannot compile `a`'s `stray.rs`.
    // Before the fix the escaping scan read it as unreadable and left every
    // verdict in the workspace unknown.
    let root = fixture(
        "non-utf8-elsewhere",
        &[
            ("a/Cargo.toml", MANIFEST),
            ("a/src/lib.rs", ""),
            ("a/src/stray.rs", ""),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/tests/t.rs", ""),
        ],
    )?;
    let control = evidence_for(&root, &["a/src/stray.rs"]);
    assert_eq!(
        control.module_graph_orphans,
        BTreeSet::from([PathBuf::from("a/src/stray.rs")]),
        "fixture control: nothing compiles `a/src/stray.rs`"
    );
    std::fs::write(root.join("b/tests/t.rs"), b"\xFF\xFE#[path]")
        .map_err(|error| error.to_string())?;
    assert!(
        matches!(
            read_source(&root, &lexical(&normalize(&root.join("b/tests/t.rs")))),
            SourceRead::NotUtf8
        ),
        "fixture control: `b/tests/t.rs` reads as not UTF-8"
    );
    let context = evidence_for(&root, &["a/src/stray.rs"]);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("a/src/stray.rs")]),
        "a non-UTF-8 file elsewhere declares nothing"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn a_head_file_deleted_from_the_worktree_is_scanned_from_head() -> Result<(), String> {
    // #20777: under a committed-source overlay, `b/src/lib.rs` exists at
    // `HEAD` but was deleted from the working tree. The listing reads it
    // from `HEAD` instead of refusing every orphan verdict, so its `HEAD`
    // text decides: a plain lib leaves `a/src/stray.rs` an orphan, and a
    // lib that mounts it through `#[path]` keeps it compiled.
    let root = fixture(
        "deleted-at-head",
        &[
            ("a/Cargo.toml", MANIFEST),
            ("a/src/lib.rs", ""),
            ("a/src/stray.rs", ""),
            ("b/Cargo.toml", MANIFEST),
        ],
    )?;
    let committed = |head_lib: &'static [u8]| {
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [("b/src/lib.rs", Some(head_lib))],
        );
        assert_eq!(
            overlay.committed_paths_missing_on_disk(),
            vec!["b/src/lib.rs".to_owned()],
            "fixture control: `b/src/lib.rs` exists only at `HEAD`"
        );
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            evidence_for(&root, &["a/src/stray.rs"])
        })
    };
    let plain = committed(b"pub fn f() {}\n");
    assert_eq!(
        plain.module_graph_orphans,
        BTreeSet::from([PathBuf::from("a/src/stray.rs")]),
        "the deleted `HEAD` lib declares nothing"
    );
    let mounting = committed(b"#[path = \"../../a/src/stray.rs\"]\nmod stray;\n");
    assert!(
        mounting.module_graph_orphans.is_empty(),
        "the deleted `HEAD` lib compiles `a/src/stray.rs`: {:?}",
        mounting.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_proves_nothing_without_a_readable_production_root() -> Result<(), String> {
    // No `src/lib.rs`, `src/main.rs` or declared root: the tree is
    // unknown, so a loose `src/` file keeps the layout rule.
    let root = fixture(
        "no-root",
        &[("Cargo.toml", MANIFEST), ("src/a.rs", ""), ("src/b.rs", "")],
    )?;
    let context = evidence_for(&root, &["src/a.rs"]);
    assert!(context.module_graph_orphans.is_empty());
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_proves_nothing_for_virtual_or_missing_manifests() -> Result<(), String> {
    let root = fixture(
        "virtual",
        &[
            ("Cargo.toml", "[workspace]\nmembers=[]\n"),
            ("src/lib.rs", ""),
            ("src/orphan.rs", ""),
            ("loose/src/lib.rs", ""),
            ("loose/src/orphan.rs", ""),
        ],
    )?;
    let context = evidence_for(&root, &["src/orphan.rs", "loose/src/orphan.rs"]);
    assert!(context.module_graph_orphans.is_empty());
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn another_packages_path_target_blocks_its_children_and_cfg_attr_paths() -> Result<(), String> {
    // Exact-head review on #4556: crate `a` compiles `b/src/proto/mod.rs`
    // through `#[path]`, so its child `inner.rs` is compiled too; and a
    // `cfg_attr` path cannot be resolved, so it blocks every verdict.
    // `b/src/stray.rs` sits outside the reached directory and stays an
    // orphan while only the plain `#[path]` exists.
    let root = fixture(
        "path-children",
        &[
            ("a/Cargo.toml", MANIFEST),
            (
                "a/src/lib.rs",
                "#[path = \"../../b/src/proto/mod.rs\"]\nmod proto;\n",
            ),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/proto/mod.rs", "pub mod inner;\n"),
            ("b/src/proto/inner.rs", ""),
            ("b/src/stray.rs", ""),
        ],
    )?;
    let context = evidence_for(&root, &["b/src/proto/inner.rs", "b/src/stray.rs"]);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs")])
    );
    std::fs::write(
        root.join("a/src/lib.rs"),
        "#[cfg_attr(unix, path = \"../../b/src/stray.rs\")]\nmod plat;\n",
    )
    .map_err(|error| error.to_string())?;
    let context = evidence_for(&root, &["b/src/stray.rs"]);
    assert!(
        context.module_graph_orphans.is_empty(),
        "an unresolved `cfg_attr` path must block the verdict: {:?}",
        context.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn package_nested_in_a_tests_directory_is_asked_too() -> Result<(), String> {
    // Exact-head review on #4556: the layout owner of
    // `tests/harness/helpers.rs` is the root package, but the nearest
    // manifest's `[lib]` compiles it.
    let root = fixture(
        "nested-harness",
        &[
            (
                "Cargo.toml",
                "[package]\nname='root'\nversion='0.1.0'\nedition='2021'\n[workspace]\nmembers=['tests/harness']\n",
            ),
            ("src/lib.rs", ""),
            (
                "tests/harness/Cargo.toml",
                "[package]\nname='harness'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n",
            ),
            ("tests/harness/lib.rs", "pub mod helpers;\n"),
            ("tests/harness/helpers.rs", ""),
            ("tests/harness/stray.rs", ""),
        ],
    )?;
    let context = evidence_for(
        &root,
        &["tests/harness/helpers.rs", "tests/harness/stray.rs"],
    );
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("tests/harness/stray.rs")])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn escaping_edges_from_target_dirs_test_targets_and_includes_block_verdicts() -> Result<(), String>
{
    // Re-review on #4556. Each case compiles a file its owning package
    // never declares; a true orphan beside it stays an orphan.
    let root = fixture(
        "escape-shapes",
        &[
            ("Cargo.toml", "[workspace]\nmembers=['a','b','c']\n"),
            ("a/Cargo.toml", MANIFEST),
            // A source module named `target` (no manifest beside it).
            ("a/src/lib.rs", "mod target;\n"),
            (
                "a/src/target/mod.rs",
                "#[path = \"../../../b/src/x.rs\"]\nmod x;\n",
            ),
            (
                "c/Cargo.toml",
                "[package]\nname='c'\nversion='0.1.0'\nedition='2021'\n[[test]]\nname='helper'\npath='../b/src/helper.rs'\n",
            ),
            ("c/src/lib.rs", ""),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/x.rs", ""),
            ("b/src/helper.rs", ""),
            ("b/src/stray.rs", ""),
        ],
    )?;
    let context = evidence_for(&root, &["b/src/x.rs", "b/src/helper.rs", "b/src/stray.rs"]);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs")])
    );
    // `include!` pastes text into the including module, so a `mod`
    // declared by the included file resolves against the includer.
    std::fs::write(root.join("b/src/lib.rs"), "include!(\"../gen/frag.rs\");\n")
        .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("b/gen")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("b/gen/frag.rs"), "mod stray;\n")
        .map_err(|error| error.to_string())?;
    let context = evidence_for(&root, &["b/src/stray.rs"]);
    assert!(
        context.module_graph_orphans.is_empty(),
        "{:?}",
        context.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[cfg(unix)]
#[test]
fn walk_matches_modules_reached_through_a_symlinked_directory() -> Result<(), String> {
    // Exact-head review on #4556: `a/src/shared` links to
    // `common/src/shared`, so `a` compiles `common/src/shared/x.rs`
    // under another spelling.
    let root = fixture(
        "symlinked",
        &[
            ("Cargo.toml", "[workspace]\nmembers=['a','common']\n"),
            ("a/Cargo.toml", MANIFEST),
            ("a/src/lib.rs", "mod shared;\n"),
            ("common/Cargo.toml", MANIFEST),
            ("common/src/lib.rs", ""),
            ("common/src/shared/mod.rs", "pub mod x;\n"),
            ("common/src/shared/x.rs", ""),
        ],
    )?;
    let unlinked = evidence_for(&root, &["common/src/shared/x.rs"]);
    assert!(
        unlinked
            .module_graph_orphans
            .contains(Path::new("common/src/shared/x.rs")),
        "fixture control: without the link no target compiles the file"
    );
    std::os::unix::fs::symlink(root.join("common/src/shared"), root.join("a/src/shared"))
        .map_err(|error| error.to_string())?;
    let context = evidence_for(&root, &["common/src/shared/x.rs"]);
    assert!(
        context.module_graph_orphans.is_empty(),
        "{:?}",
        context.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn name_only_target_layouts_are_judged_in_the_committed_view() -> Result<(), String> {
    // #16051 review: a name-only `[[test]]` with both default layouts in
    // the working tree is ambiguous there, but `HEAD` holds only
    // `tests/smoke.rs`, so a committed-history walk keeps that root.
    let root = fixture(
        "committed-layouts",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", ""),
            ("tests/smoke.rs", ""),
            ("tests/smoke/main.rs", ""),
        ],
    )?;
    let entries: toml::Value =
        toml::from_str("test = [{ name = \"smoke\" }]").map_err(|error| error.to_string())?;
    let tests = root.join("tests");
    assert!(
        named_default_roots(&root, entries.get("test"), &tests).is_empty(),
        "both layouts in one snapshot are ambiguous"
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [
            ("tests/smoke.rs", Some(b"".as_slice())),
            ("tests/smoke/main.rs", None),
        ],
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            named_default_roots(&root, entries.get("test"), &tests)
        });
    assert_eq!(
        committed,
        vec![tests.join("smoke.rs")],
        "a worktree-only alternate layout keeps the committed root"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn escaping_scan_reads_committed_files_missing_from_disk() -> Result<(), String> {
    // Re-review on #4556: at `HEAD`, `a/src/gen.rs` reaches `b`'s
    // undeclared file through `#[path]`; the working tree deleted it.
    let root = fixture(
        "committed-missing",
        &[
            ("Cargo.toml", "[workspace]\nmembers=['a','b']\n"),
            ("a/Cargo.toml", MANIFEST),
            ("a/src/lib.rs", "mod gen;\n"),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/reached.rs", ""),
        ],
    )?;
    let worktree = evidence_for(&root, &["b/src/reached.rs"]);
    assert!(
        worktree
            .module_graph_orphans
            .contains(Path::new("b/src/reached.rs")),
        "fixture control: the working tree has no edge to the file"
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [(
            "a/src/gen.rs",
            Some(b"#[path = \"../../b/src/reached.rs\"]\nmod reached;\n".as_slice()),
        )],
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            evidence_for(&root, &["b/src/reached.rs"])
        });
    assert!(
        committed.module_graph_orphans.is_empty(),
        "{:?}",
        committed.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn declarers_in_skipped_dirs_ancestors_and_head_only_manifests_are_asked() -> Result<(), String> {
    // Third review on #4556. `fixtures/x` compiles `b/src/shared.rs`
    // from its `[lib]`; the root package compiles `inner/mod.rs` across
    // `inner/Cargo.toml`. `stray.rs` and `b/src/stray.rs` stay orphans.
    let root = fixture(
        "declarer-shapes",
        &[
            (
                "Cargo.toml",
                "[package]\nname='root'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='lib.rs'\n[workspace]\nmembers=['b','fixtures/x','inner']\n",
            ),
            ("lib.rs", "mod inner;\n"),
            ("stray.rs", ""),
            (
                "inner/Cargo.toml",
                "[package]\nname='inner'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='own.rs'\n",
            ),
            ("inner/own.rs", ""),
            ("inner/mod.rs", ""),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/shared.rs", ""),
            ("b/src/stray.rs", ""),
            (
                "fixtures/x/Cargo.toml",
                "[package]\nname='x'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../../b/src/shared.rs'\n",
            ),
        ],
    )?;
    let candidates = [
        "inner/mod.rs",
        "stray.rs",
        "b/src/shared.rs",
        "b/src/stray.rs",
    ];
    let context = evidence_for(&root, &candidates);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs"), PathBuf::from("stray.rs")])
    );
    // A manifest that exists only at `HEAD` is listed from `HEAD` (#20777)
    // and read through the committed-source view: a plain one compiles
    // neither orphan, and one whose `[lib]` names `b/src/stray.rs` compiles
    // it.
    let committed = |manifest: &'static [u8]| {
        let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
            &root,
            [("c/Cargo.toml", Some(manifest))],
        );
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            evidence_for(&root, &candidates)
        })
    };
    let plain = committed(b"[package]\nname='c'\nversion='0.1.0'\nedition='2021'\n");
    assert_eq!(
        plain.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs"), PathBuf::from("stray.rs")])
    );
    let declaring = committed(
        b"[package]\nname='c'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='../b/src/stray.rs'\n",
    );
    assert!(
        !declaring
            .module_graph_orphans
            .contains(Path::new("b/src/stray.rs")),
        "the `HEAD` manifest compiles `b/src/stray.rs`: {:?}",
        declaring.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn legacy_project_manifest_is_not_workspace_only() -> Result<(), String> {
    // Delta review on #4556: Cargo still builds `[project]` below
    // edition 2024, so a nested `legacy/Cargo.toml` using it is unknown,
    // not a manifest that compiles nothing.
    let root = fixture(
        "legacy-project",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", ""),
            (
                "legacy/Cargo.toml",
                "[project]\nname='legacy'\nversion='0.1.0'\n",
            ),
            ("legacy/src/lib.rs", "mod stray;\n"),
            ("legacy/src/stray.rs", ""),
        ],
    )?;
    let context = evidence_for(&root, &["legacy/src/stray.rs"]);
    assert!(
        context.module_graph_orphans.is_empty(),
        "{:?}",
        context.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn walk_reads_the_committed_manifest_under_the_overlay() -> Result<(), String> {
    // Devin review on #4556: a committed-history run reads `HEAD` source,
    // so the root inventory must come from the `HEAD` manifest too. On
    // disk the lib root moved to `src/new.rs`; at `HEAD` it is
    // `src/old.rs`, which therefore is compiled and must not be an orphan.
    let root = fixture(
        "dirty-manifest",
        &[
            (
                "Cargo.toml",
                "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='src/new.rs'\n",
            ),
            ("src/new.rs", ""),
            ("src/old.rs", ""),
        ],
    )?;
    let worktree = evidence_for(&root, &["src/old.rs"]);
    assert!(
        worktree
            .module_graph_orphans
            .contains(Path::new("src/old.rs")),
        "fixture control: the working-tree manifest leaves `src/old.rs` unreached"
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [
            (
                "Cargo.toml",
                Some(
                    b"[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n[lib]\npath='src/old.rs'\n"
                        .as_slice(),
                ),
            ),
            ("src/new.rs", None),
        ],
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            evidence_for(&root, &["src/old.rs"])
        });
    assert!(
        committed.module_graph_orphans.is_empty(),
        "the `HEAD` manifest compiles `src/old.rs`: {:?}",
        committed.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn read_ahead_scans_module_files_under_the_overlay() -> Result<(), String> {
    // Module files are read ahead on the rayon workers, which must see
    // the committed-source overlay the calling thread installed. On disk
    // the lib root declares nothing; at `HEAD` it declares `mod old;`.
    let root = fixture(
        "dirty-module",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", ""),
            ("src/old.rs", ""),
        ],
    )?;
    let worktree = evidence_for(&root, &["src/old.rs"]);
    assert!(
        worktree
            .module_graph_orphans
            .contains(Path::new("src/old.rs")),
        "fixture control: the working-tree root leaves `src/old.rs` unreached"
    );
    let overlay = crate::analysis::committed_source::CommittedSourceOverlay::from_entries(
        &root,
        [("src/lib.rs", Some(b"mod old;\n".as_slice()))],
    );
    let committed =
        crate::analysis::committed_source::with_overlay(Some(std::sync::Arc::new(overlay)), || {
            evidence_for(&root, &["src/old.rs"])
        });
    assert!(
        committed.module_graph_orphans.is_empty(),
        "the `HEAD` root declares `src/old.rs`: {:?}",
        committed.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn unresolved_path_routes_name_the_declaration_for_files_only_it_reaches() -> Result<(), String> {
    let root = fixture(
        "unresolved-routes",
        &[
            ("Cargo.toml", MANIFEST),
            (
                "src/lib.rs",
                "pub mod reached;\n\
                     #[cfg_attr(unix, path = \"platform/unix_impl.rs\")]\n\
                     mod sys;\n\
                     #[path = concat!(\"dyn\", \"amic.rs\")]\n\
                     mod dynamic;\n\
                     #[cfg_attr(unix, path = \"a_impl.rs\")] mod a; \
                     #[cfg_attr(unix, path = \"b_impl.rs\")] mod b;\n",
            ),
            ("src/reached.rs", ""),
            ("src/platform/unix_impl.rs", "mod inner;\n"),
            ("src/platform/inner.rs", ""),
            // A `#[path]` file is a directory owner: `mod inner;` never
            // loads its stem-directory twin (#15877).
            ("src/platform/unix_impl/inner.rs", ""),
            // Default resolution when the `cfg_attr` does not apply.
            ("src/sys.rs", ""),
            // A plain `#[path]` always applies, so `mod dynamic;` never
            // loads `dynamic.rs`.
            ("src/dynamic.rs", ""),
            ("src/stray.rs", ""),
            // Two declarations on one line are two routes.
            ("src/a_impl.rs", ""),
            ("src/b_impl.rs", ""),
        ],
    )?;
    let context = evidence_for(
        &root,
        &[
            "src/platform/unix_impl.rs",
            "src/platform/inner.rs",
            "src/platform/unix_impl/inner.rs",
            "src/sys.rs",
            "src/reached.rs",
            "src/dynamic.rs",
            "src/stray.rs",
            "src/b_impl.rs",
        ],
    );
    let declaration = (PathBuf::from("src/lib.rs"), 3);
    assert_eq!(
        context.module_graph_unresolved_routes,
        BTreeMap::from([
            (PathBuf::from("src/platform/inner.rs"), declaration.clone()),
            (
                PathBuf::from("src/platform/unix_impl.rs"),
                declaration.clone()
            ),
            (PathBuf::from("src/sys.rs"), declaration),
            (
                PathBuf::from("src/b_impl.rs"),
                (PathBuf::from("src/lib.rs"), 6)
            ),
        ]),
        "only the spelled target, its child and the default resolution are routes"
    );
    // The unresolved declarations keep every verdict unknown.
    assert!(
        context.module_graph_orphans.is_empty(),
        "{:?}",
        context.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn unresolved_route_yields_to_a_resolved_path_from_another_package() -> Result<(), String> {
    // Package `b` compiles `a/src/x.rs` through a resolved `#[path]`, so
    // the file has a context even though `a` only names it in a
    // `cfg_attr`. `a/src/y.rs` has no such route and stays named.
    let root = fixture(
        "unresolved-routes-sibling",
        &[
            (
                "Cargo.toml",
                "[workspace]\nmembers = ['a', 'b']\nresolver = '2'\n",
            ),
            (
                "a/Cargo.toml",
                "[package]\nname='a'\nversion='0.1.0'\nedition='2021'\n",
            ),
            (
                "a/src/lib.rs",
                "#[cfg_attr(windows, path = \"x.rs\")]\nmod sys;\n\
                     #[cfg_attr(windows, path = \"y.rs\")]\nmod other;\n",
            ),
            ("a/src/x.rs", ""),
            ("a/src/y.rs", ""),
            (
                "b/Cargo.toml",
                "[package]\nname='b'\nversion='0.1.0'\nedition='2021'\n",
            ),
            (
                "b/src/lib.rs",
                "#[path = \"../../a/src/x.rs\"]\npub mod x;\n",
            ),
        ],
    )?;
    let context = evidence_for(&root, &["a/src/x.rs", "a/src/y.rs"]);
    assert_eq!(
        context.module_graph_unresolved_routes,
        BTreeMap::from([(
            PathBuf::from("a/src/y.rs"),
            (PathBuf::from("a/src/lib.rs"), 4)
        )]),
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

const WIDE_PRODUCTION_MODULES: usize = 24;

fn wide_package_files(extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let mut files = vec![
        ("Cargo.toml".to_owned(), MANIFEST.to_owned()),
        ("tests/it.rs".to_owned(), String::new()),
        ("benches/hot.rs".to_owned(), String::new()),
        ("examples/demo.rs".to_owned(), String::new()),
        ("src/orphan.rs".to_owned(), String::new()),
    ];
    let mut lib = String::new();
    for index in 0..WIDE_PRODUCTION_MODULES {
        lib.push_str(&format!("mod m{index:02};\n"));
        files.push((format!("src/m{index:02}.rs"), String::new()));
    }
    files.push(("src/lib.rs".to_owned(), lib));
    for (path, text) in extra {
        files.push(((*path).to_owned(), (*text).to_owned()));
    }
    files
}

fn wide_package_refs(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect()
}

fn module_graph_verdict_bytes(context: &SourceRoleContext) -> String {
    format!(
        "{:?}\n{:?}\n{:?}",
        context.module_graph_orphans,
        context.declared_production_sources,
        context.module_graph_unresolved_routes
    )
}

#[test]
fn evidence_target_does_not_scan_the_production_module_tree() -> Result<(), String> {
    let files = wide_package_files(&[]);
    let root = fixture("evidence-first-scans", &wide_package_refs(&files))?;
    let package = lexical(&normalize(&root));
    let path = |relative: &str| lexical(&normalize(&root.join(relative)));
    let mut walk = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        walk.find(&root, &[path("tests/it.rs")]),
        Some(Origin::Evidence)
    );
    let scanned = walk.scans.len() + walk.read_ahead.len();
    assert!(
        scanned < 6,
        "a tests/*.rs hit must not expand ~{WIDE_PRODUCTION_MODULES} production modules: {scanned} scans"
    );
    assert!(
        !walk.scans.contains_key(&path("src/lib.rs")),
        "production root must stay unexpanded after an evidence-only hit"
    );

    let mut benches = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        benches.find(&root, &[path("benches/hot.rs")]),
        Some(Origin::Evidence)
    );
    let scanned = benches.scans.len() + benches.read_ahead.len();
    assert!(
        scanned < 6,
        "a benches/*.rs hit must not expand the production tree: {scanned} scans"
    );

    let mut examples = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        examples.find(&root, &[path("examples/demo.rs")]),
        Some(Origin::Evidence)
    );
    let scanned = examples.scans.len() + examples.read_ahead.len();
    assert!(
        scanned < 6,
        "an examples/*.rs hit must not expand the production tree: {scanned} scans"
    );

    let mut production = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        production.find(&root, &[path("src/m00.rs")]),
        Some(Origin::Production)
    );
    assert!(
        production.scans.contains_key(&path("src/lib.rs")),
        "a production hit still walks from the crate root"
    );
    assert!(
        !production.scans.contains_key(&path("tests/it.rs")),
        "a production hit must not drain evidence"
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn evidence_first_walk_keeps_orphan_and_origin_verdicts_byte_identical() -> Result<(), String> {
    let files = wide_package_files(&[]);
    let root = fixture("evidence-first-verdicts", &wide_package_refs(&files))?;
    let package = lexical(&normalize(&root));
    let path = |relative: &str| lexical(&normalize(&root.join(relative)));

    let mut production_first = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        production_first.find(&root, &[path("src/missing.rs")]),
        None,
        "exhaust production then evidence so origins are the pre-reorder baseline"
    );
    let mut evidence_first = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        evidence_first.find(&root, &[path("tests/it.rs")]),
        production_first.reached.get(&path("tests/it.rs")).copied()
    );
    assert_eq!(
        evidence_first.find(&root, &[path("src/m00.rs")]),
        production_first.reached.get(&path("src/m00.rs")).copied()
    );
    assert_eq!(
        evidence_first.find(&root, &[path("src/orphan.rs")]),
        production_first
            .reached
            .get(&path("src/orphan.rs"))
            .copied()
    );
    assert_eq!(
        evidence_first.proves_unreached(),
        production_first.proves_unreached()
    );

    let evidence_first_order = evidence_for(
        &root,
        &[
            "tests/it.rs",
            "benches/hot.rs",
            "examples/demo.rs",
            "src/orphan.rs",
            "src/m00.rs",
        ],
    );
    let production_first_order = evidence_for(
        &root,
        &[
            "src/m00.rs",
            "tests/it.rs",
            "benches/hot.rs",
            "examples/demo.rs",
            "src/orphan.rs",
        ],
    );
    assert_eq!(
        module_graph_verdict_bytes(&evidence_first_order),
        module_graph_verdict_bytes(&production_first_order)
    );
    assert_eq!(
        evidence_first_order.module_graph_orphans,
        BTreeSet::from([PathBuf::from("src/orphan.rs")])
    );
    assert!(
        !evidence_first_order
            .module_graph_orphans
            .contains(Path::new("tests/it.rs"))
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn evidence_path_escape_falls_back_to_the_production_walk() -> Result<(), String> {
    let files = wide_package_files(&[
        (
            "tests/it.rs",
            "#[path = \"../src/m00.rs\"]\nmod m00;\n#[path = \"support/helper.rs\"]\nmod helper;\n",
        ),
        ("tests/support/helper.rs", "mod child;\n"),
        ("tests/support/child.rs", ""),
    ]);
    let root = fixture("evidence-first-escape", &wide_package_refs(&files))?;
    let package = lexical(&normalize(&root));
    let path = |relative: &str| lexical(&normalize(&root.join(relative)));
    let mut walk = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        walk.find(&root, &[path("tests/it.rs")]),
        Some(Origin::Evidence)
    );
    assert!(
        walk.scans.contains_key(&path("src/lib.rs")),
        "a #[path] in the evidence tree must fall back to production"
    );
    assert_eq!(
        walk.reached.get(&path("src/m00.rs")).copied(),
        Some(Origin::Production),
        "production must win when both phases reach the file"
    );

    let mut baseline = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(baseline.find(&root, &[path("src/missing.rs")]), None);
    assert_eq!(
        walk.reached.get(&path("tests/it.rs")).copied(),
        baseline.reached.get(&path("tests/it.rs")).copied()
    );
    assert_eq!(
        walk.reached.get(&path("src/m00.rs")).copied(),
        baseline.reached.get(&path("src/m00.rs")).copied()
    );
    let mut leftover = PackageWalk::new(&root, &package)
        .map_err(|reason| format!("fixture has no package: {reason:?}"))?;
    assert_eq!(
        leftover.find(&root, &[path("tests/it.rs")]),
        Some(Origin::Evidence)
    );
    assert_eq!(
        leftover.find(&root, &[path("tests/support/child.rs")]),
        Some(Origin::Evidence),
        "fallback must keep the #[path] child's directory anchor"
    );
    assert_eq!(
        leftover
            .reached
            .get(&path("tests/support/child.rs"))
            .copied(),
        baseline
            .reached
            .get(&path("tests/support/child.rs"))
            .copied()
    );

    let evidence_first_order = evidence_for(
        &root,
        &[
            "tests/it.rs",
            "tests/support/child.rs",
            "src/orphan.rs",
            "src/m00.rs",
        ],
    );
    let production_first_order = evidence_for(
        &root,
        &[
            "src/m00.rs",
            "tests/it.rs",
            "tests/support/child.rs",
            "src/orphan.rs",
        ],
    );
    assert_eq!(
        module_graph_verdict_bytes(&evidence_first_order),
        module_graph_verdict_bytes(&production_first_order)
    );
    assert_eq!(
        evidence_first_order.module_graph_orphans,
        BTreeSet::from([PathBuf::from("src/orphan.rs")])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn ambiguous_name_only_test_dual_layout_is_not_an_evidence_root() -> Result<(), String> {
    let manifest = "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\nautotests=false\n\n[[test]]\nname='registered'\n";
    let root = fixture(
        "dual-layout-test",
        &[
            ("Cargo.toml", manifest),
            ("src/lib.rs", "pub fn f() {}\n"),
            ("tests/registered.rs", "#[test] fn from_file() {}\n"),
            ("tests/registered/main.rs", "#[test] fn from_dir() {}\n"),
        ],
    )?;
    let context = evidence_for(&root, &["tests/registered.rs", "tests/registered/main.rs"]);
    assert!(
        context
            .module_graph_orphans
            .contains(Path::new("tests/registered.rs")),
        "ambiguous file layout must not be rooted: {:?}",
        context.module_graph_orphans
    );
    assert!(
        context
            .module_graph_orphans
            .contains(Path::new("tests/registered/main.rs")),
        "ambiguous directory layout must not be rooted: {:?}",
        context.module_graph_orphans
    );

    let sole_file = fixture(
        "dual-layout-file-only",
        &[
            ("Cargo.toml", manifest),
            ("src/lib.rs", ""),
            ("tests/registered.rs", "#[test] fn from_file() {}\n"),
        ],
    )?;
    let reached = evidence_for(&sole_file, &["tests/registered.rs"]);
    assert!(
        !reached
            .module_graph_orphans
            .contains(Path::new("tests/registered.rs")),
        "the sole file layout stays a declared root: {:?}",
        reached.module_graph_orphans
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    std::fs::remove_dir_all(sole_file).map_err(|error| error.to_string())
}

/// #17734: the cache-key text names each resolved link, where it lands and
/// what kind of target it is, and nothing for a workspace without links.
#[cfg(unix)]
#[test]
fn symlink_identity_follows_each_link_and_its_target() -> Result<(), String> {
    let root = fixture(
        "symlink-identity",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", ""),
            ("docs/notes.txt", ""),
            ("docs/more/notes.txt", ""),
            ("target/debug/out.txt", ""),
        ],
    )?;
    let link = |name: &str, target: &str| {
        let path = root.join(name);
        let _ = std::fs::remove_file(&path);
        std::os::unix::fs::symlink(root.join(target), &path).map_err(|error| error.to_string())
    };
    let none = workspace_symlink_identity(&root);
    link("alias", "docs")?;
    let docs = workspace_symlink_identity(&root);
    link("alias", "docs/more")?;
    let retargeted = workspace_symlink_identity(&root);
    link("alias", "docs/notes.txt")?;
    let file = workspace_symlink_identity(&root);
    link("alias", "docs")?;
    let back = workspace_symlink_identity(&root);
    link("other", "docs")?;
    let moved_only = {
        std::fs::remove_file(root.join("alias")).map_err(|error| error.to_string())?;
        workspace_symlink_identity(&root)
    };
    // Build output is listed too: the manifest inventory reads it.
    link("target/debug/latest", "docs")?;
    let in_target = workspace_symlink_identity(&root);
    std::fs::remove_file(root.join("other")).map_err(|error| error.to_string())?;
    std::fs::remove_file(root.join("target/debug/latest")).map_err(|error| error.to_string())?;
    link("dangling", "missing")?;
    let dangling = workspace_symlink_identity(&root);
    let _ = std::fs::remove_dir_all(&root);

    assert_eq!(none, None);
    assert_eq!(dangling, None, "a dangling link aliases nothing");
    assert_eq!(docs.as_deref(), Some("alias\0in\0docs\0dir"));
    assert_eq!(retargeted.as_deref(), Some("alias\0in\0docs/more\0dir"));
    assert_eq!(file.as_deref(), Some("alias\0in\0docs/notes.txt\0file"));
    assert_eq!(back, docs);
    assert_eq!(moved_only.as_deref(), Some("other\0in\0docs\0dir"));
    assert_eq!(
        in_target.as_deref(),
        Some("other\0in\0docs\0dir\ntarget/debug/latest\0in\0docs\0dir")
    );
    Ok(())
}

/// #17938 review: on Unix `a\b` is one directory name and `a/b` two, so a
/// link retargeted from one to the other must change the identity. Two
/// non-UTF-8 names that read alike lossily must not share one either.
#[cfg(unix)]
#[test]
fn symlink_identity_keeps_backslash_and_non_utf8_names_apart() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let root = fixture(
        "symlink-identity-spelling",
        &[
            ("Cargo.toml", MANIFEST),
            ("src/lib.rs", ""),
            ("a/b/notes.txt", ""),
            ("a\\b/notes.txt", ""),
        ],
    )?;
    let link = |target: &Path| {
        let path = root.join("alias");
        let _ = std::fs::remove_file(&path);
        std::os::unix::fs::symlink(target, &path).map_err(|error| error.to_string())
    };
    link(&root.join("a/b"))?;
    let two_components = workspace_symlink_identity(&root);
    link(&root.join("a\\b"))?;
    let one_component = workspace_symlink_identity(&root);
    // APFS refuses a file name that is not valid UTF-8 (EILSEQ).
    let raw = if cfg!(target_vendor = "apple") {
        None
    } else {
        let first = root.join(OsStr::from_bytes(b"raw\xff"));
        let second = root.join(OsStr::from_bytes(b"raw\xfe"));
        std::fs::create_dir_all(&first).map_err(|error| error.to_string())?;
        std::fs::create_dir_all(&second).map_err(|error| error.to_string())?;
        link(&first)?;
        let first_raw = workspace_symlink_identity(&root);
        link(&second)?;
        Some((first_raw, workspace_symlink_identity(&root)))
    };
    let _ = std::fs::remove_dir_all(&root);

    assert_eq!(two_components.as_deref(), Some("alias\0in\0a/b\0dir"));
    assert_eq!(one_component.as_deref(), Some("alias\0in\0a%5Cb\0dir"));
    if let Some((first_raw, second_raw)) = raw {
        assert_eq!(first_raw.as_deref(), Some("alias\0in\0raw%FF\0dir"));
        assert_eq!(second_raw.as_deref(), Some("alias\0in\0raw%FE\0dir"));
    }
    Ok(())
}

/// The spelling splits only on real separators and escapes everything a
/// component could use to imitate one, including the escape itself.
#[test]
fn symlink_identity_spelling_is_unambiguous_for_separators_and_escapes() {
    assert_eq!(symlink_identity_spelling(Path::new("a/b")), "a/b");
    assert_eq!(symlink_identity_spelling(Path::new("/a/b")), "/a/b");
    assert_eq!(symlink_identity_spelling(Path::new("a b/c")), "a b/c");
    assert_eq!(symlink_identity_spelling(Path::new("a%5Cb")), "a%255Cb");
    assert_ne!(
        symlink_identity_spelling(Path::new("a%2Fb")),
        symlink_identity_spelling(Path::new("a/b"))
    );
}

const SHADOWING_MANIFEST: &str = "[package]\nname='a'\nversion='0.1.0'\nedition='2021'\n[[test]]\nname='gate'\npath='checks/gate.rs'\n";

#[test]
fn module_a_built_target_shares_with_a_shadowed_tree_keeps_its_escaping_edges() -> Result<(), String>
{
    // #19642 review (Devin): `a/src/bridge/mod.rs` is loaded by `a`'s
    // library and by the shadowed `a/tests/gate/main.rs`. The library
    // compiles it, so its `#[path]` into `b` still compiles `b/src/price.rs`
    // and that file is no orphan.
    let files = |lib: &'static str| {
        [
            ("Cargo.toml", "[workspace]\nmembers=['a','b']\n"),
            ("a/Cargo.toml", SHADOWING_MANIFEST),
            ("a/src/lib.rs", lib),
            (
                "a/src/bridge/mod.rs",
                "#[path = \"../../../b/src/price.rs\"]\nmod price;\n",
            ),
            (
                "a/tests/gate/main.rs",
                "#[path = \"../../src/bridge/mod.rs\"]\nmod bridge;\n",
            ),
            ("a/checks/gate.rs", ""),
            ("b/Cargo.toml", MANIFEST),
            ("b/src/lib.rs", ""),
            ("b/src/price.rs", ""),
            ("b/src/stray.rs", ""),
        ]
    };
    let root = fixture("shadowed-shared-bridge", &files("mod bridge;\n"))?;
    let context = evidence_for(&root, &["b/src/price.rs", "b/src/stray.rs"]);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([PathBuf::from("b/src/stray.rs")])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())?;
    // Control: without the library's `mod bridge;` only the unbuilt root
    // names the bridge, and nothing compiles the file it loads.
    let root = fixture("shadowed-only-bridge", &files(""))?;
    let context = evidence_for(&root, &["b/src/price.rs", "b/src/stray.rs"]);
    assert_eq!(
        context.module_graph_orphans,
        BTreeSet::from([
            PathBuf::from("b/src/price.rs"),
            PathBuf::from("b/src/stray.rs")
        ])
    );
    std::fs::remove_dir_all(root).map_err(|error| error.to_string())
}

#[test]
fn shadowed_tree_walk_reads_nothing_outside_the_workspace() -> Result<(), String> {
    // #19642 review (Devin): Cargo never builds the shadowed root, so the
    // file it names above the workspace is no input of any build. Judging
    // the tree must not read or probe it (the report bundle's input
    // boundary refuses a run that does), and the tree is left unjudged.
    let outer = fixture(
        "shadowed-outside-path",
        &[
            ("ws/Cargo.toml", SHADOWING_MANIFEST),
            ("ws/src/lib.rs", ""),
            (
                "ws/tests/gate/main.rs",
                "#[path = \"../../../old_fixture.rs\"]\nmod old;\n",
            ),
            // The built target names the outside file too. Judging the
            // shadowed tree is no reason to read it either.
            (
                "ws/checks/gate.rs",
                "#[path = \"../../old_fixture.rs\"]\nmod outside;\n",
            ),
            ("old_fixture.rs", "#[test]\nfn t() {}\n"),
        ],
    )?;
    let root = outer.join("ws");
    let boundary = crate::analysis::input_boundary::Boundary::new(&root)?;
    let shadowed_root = Path::new("tests/gate/main.rs");
    assert!(
        loaded_files_in_shadowed_test_root_trees(&root, [shadowed_root].into_iter()).is_empty(),
        "a tree that leaves the workspace is not judged"
    );
    boundary.verify()?;
    // Control: the same root with its target inside the workspace has a tree.
    std::fs::write(
        root.join("tests/gate/main.rs"),
        "#[path = \"../sub/old_fixture.rs\"]\nmod old;\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::create_dir_all(root.join("tests/sub")).map_err(|error| error.to_string())?;
    std::fs::write(root.join("tests/sub/old_fixture.rs"), "").map_err(|error| error.to_string())?;
    let inside = Path::new("tests/sub/old_fixture.rs");
    let trees =
        loaded_files_in_shadowed_test_root_trees(&root, [shadowed_root, inside].into_iter());
    assert_eq!(trees, vec![BTreeSet::from([shadowed_root, inside])]);
    for tree in &trees {
        assert!(shadowed_tree_files_running_tests_load(&root, tree).is_empty());
    }
    boundary.verify()?;
    // The same tree judged from inside the workspace, as `--root .` does:
    // the tree holds the walked spellings only, so no manifest above the
    // root is probed for a canonical alias.
    {
        let _cwd = crate::testing::cwd_lock::hold_cwd();
        let previous = std::env::current_dir().map_err(|error| error.to_string())?;
        std::env::set_current_dir(&root).map_err(|error| error.to_string())?;
        let relative_boundary = crate::analysis::input_boundary::Boundary::new(Path::new("."));
        let relative_trees = loaded_files_in_shadowed_test_root_trees(
            Path::new("."),
            [shadowed_root, inside].into_iter(),
        );
        let verdict = relative_boundary.and_then(|boundary| boundary.verify());
        std::env::set_current_dir(previous).map_err(|error| error.to_string())?;
        assert_eq!(relative_trees, trees);
        verdict?;
    }
    // Control: the boundary does see an outside read when one happens.
    let _ = read_module(&root, &lexical(&normalize(&outer.join("old_fixture.rs"))));
    assert!(boundary.verify().is_err());
    drop(boundary);
    std::fs::remove_dir_all(outer).map_err(|error| error.to_string())
}

/// jiff #803: a benchmark crate keeps its harness and modules under `src/`.
/// Its library is empty, so only the `[[bench]]` root compiles the modules.
#[test]
fn a_module_only_a_declared_bench_compiles_is_benchmark_code() -> Result<(), String> {
    const BENCH: &str = "[package]\nname='tree'\nversion='0.1.0'\nedition='2021'\n[lib]\nbench=false\n[[bench]]\nname='tree'\nharness=false\npath='src/bench.rs'\n";
    let case = |name: &str, files: &[(&str, &str)]| -> Result<(bool, bool), String> {
        let root = fixture(name, files)?;
        let date = Path::new("src/date.rs");
        let mut context = super::super::cargo_targets::context_for_files(&root, [date]);
        apply_module_graph_evidence(&root, &mut context, [date]);
        let seeds = super::super::source_role::seeds_diff_probes(date, &context);
        let orphan = context.module_graph_orphans.contains(date);
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
        Ok((seeds, orphan))
    };
    let bench = ("src/bench.rs", "mod date;\nfn main() { date::run(); }\n");
    let date = ("src/date.rs", "pub fn run() -> u8 { 1 }\n");
    let manifest = ("Cargo.toml", BENCH);
    let empty = ("src/lib.rs", "// intentionally empty\n");
    assert_eq!(
        case("bench-module", &[manifest, empty, bench, date])?,
        (false, false)
    );
    for (name, files) in [
        // The library compiles the module too.
        (
            "bench-shared",
            vec![manifest, ("src/lib.rs", "pub mod date;\n"), bench, date],
        ),
        // The library may compile it through a macro ripr cannot read.
        (
            "bench-macro",
            vec![manifest, ("src/lib.rs", "modules! { date }\n"), bench, date],
        ),
        // The build script may be what compiles it.
        (
            "bench-build",
            vec![manifest, empty, bench, date, ("build.rs", "fn main() {}\n")],
        ),
        // Another package compiles it as production.
        (
            "bench-outside",
            vec![
                manifest,
                empty,
                bench,
                date,
                ("other/Cargo.toml", MANIFEST),
                (
                    "other/src/lib.rs",
                    "#[path = \"../../src/date.rs\"]\npub mod date;\n",
                ),
            ],
        ),
    ] {
        assert_eq!(case(name, &files)?, (true, false), "{name}");
    }
    Ok(())
}
