#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::{
    build_package_invisible_declaration_scan, compose_index_source_roles,
    invisible_declaration_source_reads_reset, invisible_declaration_source_reads_take,
    invisible_declaration_source_traversals_reset, invisible_declaration_source_traversals_take,
    invisible_declaration_stem_lookups_take, module_may_be_declared_invisibly_reference,
};
use crate::analysis::facts::build_index;
use crate::analysis::facts::model::RustIndex;
use std::collections::BTreeSet;
use std::fs;
use std::path::Component;
use std::path::{Path, PathBuf};

fn temp_dir(name: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-invisible-mod-{name}-{}",
        crate::testing::unique_temp_suffix()
    ));
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(dir)
}

fn write_manifest(root: &Path) -> Result<(), String> {
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='invisible-mod'\nversion='0.1.0'\nedition='2024'\n",
    )
    .map_err(|error| error.to_string())
}

fn write(root: &Path, relative: &str, source: &str) -> Result<PathBuf, String> {
    let full = root.join(relative);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&full, source).map_err(|error| error.to_string())?;
    Ok(PathBuf::from(relative))
}

fn package_dir() -> PathBuf {
    PathBuf::from("")
}

fn package_direct_src_stems(index: &RustIndex, package_dir: &Path) -> BTreeSet<String> {
    let mut stems = BTreeSet::new();
    for path in index
        .files
        .keys()
        .filter(|path| path.starts_with(package_dir))
    {
        let Ok(relative) = path.strip_prefix(package_dir) else {
            continue;
        };
        let direct = matches!(
            relative.components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(dir), Component::Normal(name)]
                if dir.to_str() == Some("src")
                    && name.to_str().is_some_and(|name| name.ends_with(".rs"))
        );
        if !direct {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
            stems.insert(stem.to_owned());
        }
    }
    stems
}

fn assert_scan_matches_reference(
    index: &RustIndex,
    workspace_root: &Path,
    package: &Path,
    candidate: &Path,
) -> Result<(), String> {
    let reference =
        module_may_be_declared_invisibly_reference(index, workspace_root, package, candidate);
    let stems = package_direct_src_stems(index, package);
    let scan = build_package_invisible_declaration_scan(index, workspace_root, package, &stems);
    let optimized = scan.may_hide_declaration(candidate);
    if reference != optimized {
        return Err(format!(
            "scan mismatch for {}: reference={reference} optimized={optimized}",
            candidate.display()
        ));
    }
    Ok(())
}

#[test]
fn undeclared_src_module_with_no_markers_is_not_hidden() -> Result<(), String> {
    let root = temp_dir("plain-orphan")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "pub fn root() {}\n")?,
        write(&root, "src/orphan.rs", "pub fn stranded() -> i32 { 1 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/orphan.rs"))?;
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(
        !scan.may_hide_declaration(Path::new("src/orphan.rs")),
        "orphan must not be treated as invisibly declared"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn another_file_mentioning_mod_stem_hides_only_that_stem() -> Result<(), String> {
    let root = temp_dir("mod-mention")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "mod linked;\n")?,
        write(&root, "src/linked.rs", "pub fn reached() -> i32 { 1 }\n")?,
        write(&root, "src/orphan.rs", "pub fn stranded() -> i32 { 2 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/linked.rs"))?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/orphan.rs"))?;
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(scan.may_hide_declaration(Path::new("src/linked.rs")));
    assert!(!scan.may_hide_declaration(Path::new("src/orphan.rs")));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn candidate_own_mod_mention_hides_itself() -> Result<(), String> {
    let root = temp_dir("self-mod")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "pub fn root() {}\n")?,
        write(
            &root,
            "src/self_mod.rs",
            "mod self_mod;\npub fn f() -> i32 { 1 }\n",
        )?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/self_mod.rs"))?;
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(scan.may_hide_declaration(Path::new("src/self_mod.rs")));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn macro_rules_in_candidate_own_file_hides_itself() -> Result<(), String> {
    let root = temp_dir("self-macro")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "pub fn root() {}\n")?,
        write(
            &root,
            "src/macro_owner.rs",
            "macro_rules! declare { () => {}; }\npub fn f() -> i32 { 1 }\n",
        )?,
        write(&root, "src/other.rs", "pub fn g() -> i32 { 2 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    for candidate in ["src/macro_owner.rs", "src/other.rs"] {
        assert_scan_matches_reference(&index, &root, &package_dir(), Path::new(candidate))?;
    }
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(scan.may_hide_declaration(Path::new("src/macro_owner.rs")));
    assert!(scan.may_hide_declaration(Path::new("src/other.rs")));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn cfg_if_or_macro_rules_in_sibling_hides_unrelated_candidates() -> Result<(), String> {
    let root = temp_dir("sibling-macro")?;
    write_manifest(&root)?;
    let files = vec![
        write(
            &root,
            "src/lib.rs",
            "cfg_if::cfg_if! { if #[cfg(unix)] { mod unix; } }\n",
        )?,
        write(&root, "src/unix.rs", "pub fn a() -> i32 { 1 }\n")?,
        write(&root, "src/orphan.rs", "pub fn stranded() -> i32 { 2 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    for candidate in ["src/unix.rs", "src/orphan.rs"] {
        assert_scan_matches_reference(&index, &root, &package_dir(), Path::new(candidate))?;
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn unicode_path_mapped_x_rs_matches_reference() -> Result<(), String> {
    let stem = "x\u{0338}";
    let root = temp_dir("unicode-mod-stem")?;
    write_manifest(&root)?;
    let files = vec![
        write(
            &root,
            "src/lib.rs",
            &format!(
                "#[cfg(test)]\n#[path = \".\"]\nmod outer {{\n    #[path = \"x.rs\"]\n    mod {stem};\n}}\n",
            ),
        )?,
        write(&root, "src/stray.rs", "pub fn stray() -> i32 { 1 }\n")?,
        write(
            &root,
            "src/x.rs",
            "#[test]\nfn nested() { assert!(true); }\n",
        )?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/x.rs"))?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/stray.rs"))?;
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(
        !scan.may_hide_declaration(Path::new("src/x.rs")),
        "mod {stem} is a distinct identifier from path-mapped stem `x` under is_name_letter boundaries"
    );
    assert!(
        !scan.may_hide_declaration(Path::new("src/stray.rs")),
        "stray sibling must stay visible to invisible-declaration doubt"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn mod_mod_m_mention_matches_reference() -> Result<(), String> {
    let root = temp_dir("mod-mod-m")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "// mod mod m\npub fn root() {}\n")?,
        write(&root, "src/m.rs", "pub fn f() -> i32 { 1 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/m.rs"))?;
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn combining_mark_mod_mentions_short_and_full_stems() -> Result<(), String> {
    let stem = "x\u{0338}";
    let root = temp_dir("combining-mark-stems")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", &format!("mod {stem};\n"))?,
        write(&root, "src/x.rs", "pub fn short() -> i32 {{ 1 }}\n")?,
        write(
            &root,
            &format!("src/{stem}.rs"),
            "pub fn full() -> i32 {{ 2 }}\n",
        )?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    for candidate in ["src/x.rs", &format!("src/{stem}.rs")] {
        assert_scan_matches_reference(&index, &root, &package_dir(), Path::new(candidate))?;
    }
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(
        !scan.may_hide_declaration(Path::new("src/x.rs")),
        "combining-mark module name must not truncate to the shorter `x` stem"
    );
    assert!(scan.may_hide_declaration(Path::new(&format!("src/{stem}.rs"))));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn path_mapped_semicolon_filename_matches_reference() -> Result<(), String> {
    let root = temp_dir("path-leaf-semicolon")?;
    write_manifest(&root)?;
    let files = vec![
        write(
            &root,
            "src/lib.rs",
            "#[cfg(test)]\n#[path = \".\"]\nmod outer {\n    #[path = \"leaf;.rs\"]\n    mod leaf;\n}\n",
        )?,
        write(
            &root,
            "src/leaf;.rs",
            "#[test]\nfn nested() { assert!(true); }\n",
        )?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/leaf;.rs"))?;
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn testmod_prefix_mentions_mod_x_matches_reference() -> Result<(), String> {
    let root = temp_dir("testmod-prefix")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "testmod x;\n")?,
        write(&root, "src/x.rs", "pub fn orphan() -> i32 { 1 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/x.rs"))?;
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn mod_stem_boundary_matches_reference() -> Result<(), String> {
    let root = temp_dir("mod-boundary")?;
    write_manifest(&root)?;
    let files = vec![
        write(&root, "src/lib.rs", "mod foobar_extra;\n")?,
        write(&root, "src/foobar.rs", "pub fn f() -> i32 { 1 }\n")?,
        write(&root, "src/foobar_extra.rs", "pub fn g() -> i32 { 2 }\n")?,
    ];
    let index = build_index(&root, &files).map_err(|error| error.to_string())?;
    assert_scan_matches_reference(&index, &root, &package_dir(), Path::new("src/foobar.rs"))?;
    assert_scan_matches_reference(
        &index,
        &root,
        &package_dir(),
        Path::new("src/foobar_extra.rs"),
    )?;
    let stems = package_direct_src_stems(&index, &package_dir());
    let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
    assert!(
        !scan.may_hide_declaration(Path::new("src/foobar.rs")),
        "mod foobar_extra must not hide foobar stem"
    );
    assert!(scan.may_hide_declaration(Path::new("src/foobar_extra.rs")));
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn dirty_alias_lib_uses_committed_snapshot_for_invisible_scan() -> Result<(), String> {
    use crate::analysis::committed_source::{CommittedSourceOverlay, with_overlay};
    use std::sync::Arc;

    let root = temp_dir("dirty-alias-committed")?;
    write_manifest(&root)?;
    let head_lib = concat!(
        "use std::u32 as nums;\n",
        "#[path = \".\"]\n",
        "mod outer {\n",
        "    pub fn bulk(quantity: u32) -> u32 {\n",
        "        if quantity >= 10 { 10 } else { 0 }\n",
        "    }\n",
        "    mod orphan;\n",
        "}\n",
    );
    write(
        &root,
        "src/lib.rs",
        "pub fn bulk(quantity: u32) -> u32 {\n    if quantity >= 10 { 10 } else { 0 }\n}\n",
    )?;
    write(&root, "src/orphan.rs", "pub fn side() -> char { 'x' }\n")?;
    write(
        &root,
        "src/nums.rs",
        "pub fn same_name_module() -> u32 { 1 }\n",
    )?;
    let files = vec![
        PathBuf::from("src/lib.rs"),
        PathBuf::from("src/orphan.rs"),
        PathBuf::from("src/nums.rs"),
    ];
    let mut index = build_index(&root, &files).map_err(|error| error.to_string())?;
    let overlay =
        CommittedSourceOverlay::from_entries(&root, [("src/lib.rs", Some(head_lib.as_bytes()))]);
    let candidate = Path::new("src/orphan.rs");
    with_overlay(Some(Arc::new(overlay)), || {
        assert_scan_matches_reference(&index, &root, &package_dir(), candidate)?;
        compose_index_source_roles(&mut index, &root);
        Ok::<(), String>(())
    })?;
    let outside = index
        .files
        .get(candidate)
        .is_some_and(|facts| facts.role_provenance.outside_module_tree);
    assert!(
        !outside,
        "HEAD still mentions `mod orphan` inside `outer` while the worktree lib is flat"
    );
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn near_miss_mod_mentions_count_one_stem_lookup_per_site() -> Result<(), String> {
    const FILE_COUNT: usize = 4_000;
    let root = temp_dir("near-miss-lookups")?;
    write_manifest(&root)?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let mut files = vec![
        write(&root, "src/lib.rs", "pub fn root() {}\n")?,
        write(&root, "build.rs", "fn main() {}\n")?,
    ];
    for index in 0..FILE_COUNT {
        let stem = format!("m{index:04}");
        let near = format!("z{index:04}");
        let path = format!("src/{stem}.rs");
        let source = format!("pub fn f() -> i32 {{ {index} }}\n// mod {near};\n");
        write(&root, &path, &source)?;
        files.push(PathBuf::from(path));
    }
    let mut index = build_index(&root, &files).map_err(|error| error.to_string())?;
    invisible_declaration_source_reads_reset();
    invisible_declaration_source_traversals_reset();
    compose_index_source_roles(&mut index, &root);
    let stem_lookups = invisible_declaration_stem_lookups_take();
    assert_eq!(
        stem_lookups, FILE_COUNT,
        "one set lookup per near-miss mod mention at eligible length ({stem_lookups} lookups)"
    );
    let candidate = PathBuf::from("src/m0000.rs");
    assert_scan_matches_reference(&index, &root, &package_dir(), &candidate)?;
    let _ = fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn many_undeclared_src_files_scan_once_with_matching_results() -> Result<(), String> {
    const FILE_COUNT: usize = 800;
    let root = temp_dir("scale")?;
    write_manifest(&root)?;
    fs::create_dir_all(root.join("src")).map_err(|error| error.to_string())?;
    let mut files = vec![
        write(&root, "src/lib.rs", "pub fn root() {}\n")?,
        write(&root, "build.rs", "fn main() {}\n")?,
    ];
    for index in 0..FILE_COUNT {
        let path = format!("src/m{index}.rs");
        let source = format!("pub fn f{index}() -> i32 {{ {index} }}\n");
        write(&root, &path, &source)?;
        files.push(PathBuf::from(path));
    }
    let mut index = build_index(&root, &files).map_err(|error| error.to_string())?;
    invisible_declaration_source_reads_reset();
    invisible_declaration_source_traversals_reset();
    compose_index_source_roles(&mut index, &root);
    let source_reads = invisible_declaration_source_reads_take();
    let source_traversals = invisible_declaration_source_traversals_take();
    let stem_lookups = invisible_declaration_stem_lookups_take();
    assert_eq!(
        source_reads,
        FILE_COUNT + 2,
        "one invisible-declaration read per indexed package source and build.rs, without double-reading indexed build.rs ({source_reads} reads)"
    );
    assert_eq!(
        source_traversals,
        FILE_COUNT + 2,
        "one mod-site pass per source read ({source_traversals} traversals)"
    );
    assert_eq!(
        stem_lookups, 0,
        "undeclared orphans should not look up stems when sources contain no mod sites ({stem_lookups} lookups)"
    );
    for file_index in 0..FILE_COUNT {
        let candidate = PathBuf::from(format!("src/m{file_index}.rs"));
        let outside = index
            .files
            .get(&candidate)
            .is_some_and(|facts| facts.role_provenance.outside_module_tree);
        assert!(
            outside,
            "{} should be outside the module tree",
            candidate.display()
        );
    }
    for file_index in [0, 1, FILE_COUNT / 2, FILE_COUNT - 1] {
        let candidate = PathBuf::from(format!("src/m{file_index}.rs"));
        assert_scan_matches_reference(&index, &root, &package_dir(), &candidate)?;
        let stems = package_direct_src_stems(&index, &package_dir());
        let scan = build_package_invisible_declaration_scan(&index, &root, &package_dir(), &stems);
        assert!(
            !scan.may_hide_declaration(&candidate),
            "{} should stay outside invisible declaration doubt",
            candidate.display()
        );
    }
    let _ = fs::remove_dir_all(&root);
    Ok(())
}
