#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::super::model::RustIndex;
use std::fs;
use std::path::{Path, PathBuf};

const HAY: &str = "benchmarks/haystacks/code/rust-library.rs";
const HAY_SOURCE: &str = "#[test]\nfn corpus_case() { assert_eq!(1 + 1, 2); }\n";
const LIB: &str = "pub fn discount(q: u32) -> u32 { q }\n";
const MANIFEST: &str = "[package]\nname='demo'\nversion='0.1.0'\nedition='2021'\n";

fn fixture(name: &str, extra: &[(&str, &str)]) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let stamp = crate::testing::unique_temp_suffix();
    let root = crate::testing::checkout_temp_dir().join(format!("ripr-stray-{name}-{stamp}"));
    let mut files = Vec::new();
    let mut manifest = MANIFEST.to_string();
    let mut sources: Vec<(&str, &str)> = vec![
        ("src/lib.rs", LIB),
        ("tests/it.rs", "#[test]\nfn it() { assert_eq!(1, 1); }\n"),
    ];
    for (path, text) in extra {
        if *path == "Cargo.toml" {
            manifest.push_str(text);
        } else {
            sources.push((path, text));
        }
    }
    // A later entry replaces the default of the same path.
    let sources: std::collections::BTreeMap<&str, &str> = sources.into_iter().collect();
    fs::create_dir_all(&root).map_err(|error| error.to_string())?;
    fs::write(root.join("Cargo.toml"), manifest).map_err(|error| error.to_string())?;
    for (path, text) in sources {
        let full = root.join(path);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(&full, text).map_err(|error| error.to_string())?;
        if path.ends_with(".rs") {
            files.push(PathBuf::from(path));
        }
    }
    Ok((root, files))
}

fn outside(index: &RustIndex, file: &str) -> bool {
    index
        .files()
        .get(Path::new(file))
        .is_some_and(|facts| facts.role_provenance.outside_module_tree)
}

fn test_files(index: &RustIndex) -> Vec<String> {
    index
        .tests()
        .iter()
        .map(|test| test.file.to_string_lossy().replace('\\', "/"))
        .collect()
}

fn build(root: &Path, files: &[PathBuf]) -> Result<RustIndex, String> {
    crate::analysis::facts::build_index(root, files)
}

fn run(name: &str, extra: &[(&str, &str)]) -> Result<RustIndex, String> {
    let (root, files) = fixture(name, extra)?;
    let index = build(&root, &files);
    let _ = fs::remove_dir_all(&root);
    index
}

#[test]
fn stray_haystack_tests_are_not_related_test_evidence() -> Result<(), String> {
    let index = run("positive", &[(HAY, HAY_SOURCE)])?;
    assert!(outside(&index, HAY), "haystack is outside every target");
    assert_eq!(test_files(&index), vec!["tests/it.rs".to_string()]);
    Ok(())
}

#[test]
fn stray_file_the_parser_refuses_is_still_outside_every_target() -> Result<(), String> {
    let index = run(
        "fallback",
        &[(HAY, "#[test]\nfn corpus_case() {\nfn broken( {\n")],
    )?;
    let facts = index
        .files()
        .get(Path::new(HAY))
        .ok_or("haystack indexed")?;
    assert!(facts.used_lexical_fallback, "premise: parser refusal");
    assert!(outside(&index, HAY));
    assert_eq!(test_files(&index), vec!["tests/it.rs".to_string()]);
    Ok(())
}

#[test]
fn inline_module_path_with_punctuation_or_escape_keeps_the_file() -> Result<(), String> {
    for (name, file, lib) in [
        (
            "space",
            "benchmarks/my hay.rs",
            "mod o { #[path = \"../../benchmarks/my hay.rs\"] mod h; }\n",
        ),
        (
            "paren",
            "benchmarks/a(1).rs",
            "mod o { #[path = \"../../benchmarks/a(1).rs\"] mod h; }\n",
        ),
        (
            "escape",
            "benchmarks/rust.rs",
            "mod o { #[path = \"../../benchmarks/\\u{72}ust.rs\"] mod h; }\n",
        ),
        (
            "hex",
            "benchmarks/rust.rs",
            "mod o { #[path = \"../../benchmarks/rust\\x2ers\"] mod h; }\n",
        ),
        (
            "continuation",
            "benchmarks/rust-library.rs",
            "mod o { #[path = \"../../benchmarks/rust-\\\n   library.rs\"] mod h; }\n",
        ),
        (
            "case",
            "benchmarks/Rust-Library.rs",
            "mod o { #[path = \"../../benchmarks/rust-library.rs\"] mod h; }\n",
        ),
    ] {
        let lib_source = format!("{LIB}{lib}");
        let index = run(name, &[("src/lib.rs", &lib_source), (file, HAY_SOURCE)])?;
        assert!(!outside(&index, file), "{name}");
    }
    Ok(())
}

#[test]
fn manifest_bench_path_keeps_the_file_a_target() -> Result<(), String> {
    let manifest = format!("[[bench]]\nname='hay'\npath='{HAY}'\nharness=false\n");
    let index = run("manifest", &[("Cargo.toml", &manifest), (HAY, HAY_SOURCE)])?;
    assert!(!outside(&index, HAY));
    assert!(test_files(&index).contains(&HAY.to_string()));
    Ok(())
}

#[test]
fn another_packages_manifest_naming_the_file_keeps_it_a_target() -> Result<(), String> {
    let manifest = format!(
        "[package]\nname='other'\nversion='0.1.0'\nedition='2021'\n\n[[bench]]\nname='hay'\npath='../{HAY}'\nharness=false\n"
    );
    let other = [
        ("other/Cargo.toml", manifest.as_str()),
        ("other/src/lib.rs", LIB),
    ];
    let named = run("other-manifest", &[(HAY, HAY_SOURCE), other[0], other[1]])?;
    assert!(!outside(&named, HAY), "the sibling manifest names the file");
    let unnamed = run(
        "other-control",
        &[(HAY, HAY_SOURCE), ("other/src/lib.rs", LIB)],
    )?;
    assert!(
        outside(&unnamed, HAY),
        "control: no manifest names the file"
    );
    Ok(())
}

#[test]
fn path_attribute_into_the_file_keeps_it_compiled() -> Result<(), String> {
    let lib =
        "#[cfg(test)]\n#[path = \"../benchmarks/haystacks/code/rust-library.rs\"]\nmod hay;\n";
    let index = run("path-attr", &[("src/lib.rs", lib), (HAY, HAY_SOURCE)])?;
    assert!(!outside(&index, HAY));
    Ok(())
}

#[test]
fn nested_module_or_include_mention_is_doubt() -> Result<(), String> {
    let nested =
        "mod outer { #[path = \"../benchmarks/haystacks/code/rust-library.rs\"] mod hay; }\n";
    let index = run("nested", &[("src/lib.rs", nested), (HAY, HAY_SOURCE)])?;
    assert!(!outside(&index, HAY), "inline-module #[path] is doubt");
    let include = "include!(\"../benchmarks/haystacks/code/rust-library.rs\");\n";
    let index = run("include", &[("src/lib.rs", include), (HAY, HAY_SOURCE)])?;
    assert!(!outside(&index, HAY), "include! is not an orphan");
    let stem = "mod shared { mod deep; }\n";
    let shared = "benchmarks/shared.rs";
    let index = run("stem", &[("src/lib.rs", stem), (shared, HAY_SOURCE)])?;
    assert!(
        !outside(&index, shared),
        "a same-stem mod anywhere is doubt"
    );
    let index = run("stem-control", &[("src/lib.rs", LIB), (shared, HAY_SOURCE)])?;
    assert!(outside(&index, shared), "control: no `mod shared` anywhere");
    Ok(())
}

#[test]
fn macro_built_module_operands_are_doubt() -> Result<(), String> {
    let lib = "macro_rules! m { ($n:ident) => { mod $n; } }\n";
    let index = run("macro", &[("src/lib.rs", lib), (HAY, HAY_SOURCE)])?;
    assert!(!outside(&index, HAY));
    Ok(())
}

#[test]
fn linked_unparsed_file_is_workspace_doubt_but_unlinked_one_is_not() -> Result<(), String> {
    // A lexical-fallback crate root emits no `mod` declarations, so it may
    // compile the haystack.
    let broken_root = "mod a; fn broken( {\n";
    let index = run(
        "broken-root",
        &[("src/lib.rs", broken_root), (HAY, HAY_SOURCE)],
    )?;
    assert!(!outside(&index, HAY));
    Ok(())
}

#[test]
fn package_without_an_indexed_crate_root_gives_no_evidence() -> Result<(), String> {
    let (root, _) = fixture("no-root", &[(HAY, HAY_SOURCE)])?;
    let only = vec![PathBuf::from(HAY)];
    let index = build(&root, &only);
    let _ = fs::remove_dir_all(&root);
    assert!(!outside(&index?, HAY));
    Ok(())
}

#[test]
fn an_unindexed_declared_root_keeps_stray_tests() -> Result<(), String> {
    let manifest = "[[bench]]\nname='entry'\npath='benchmarks/entry.rs'\nharness=false\n";
    let index = run(
        "unindexed-root",
        &[("Cargo.toml", manifest), (HAY, HAY_SOURCE)],
    )?;
    assert!(!outside(&index, HAY));
    assert!(test_files(&index).contains(&HAY.to_string()));
    Ok(())
}

#[test]
fn leaf_addition_that_links_a_withheld_file_rebuilds_like_fresh() -> Result<(), String> {
    let (root, files) = fixture("reuse", &[(HAY, HAY_SOURCE)])?;
    let load = |paths: &[PathBuf]| -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        paths
            .iter()
            .map(|path| {
                fs::read(root.join(path))
                    .map(|bytes| (path.clone(), bytes))
                    .map_err(|error| error.to_string())
            })
            .collect()
    };
    let core = load(&files)?;
    let cached = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        &root,
        &core,
        &[],
    )?;
    assert!(
        outside(&cached.index, HAY),
        "premise: withheld before the addition"
    );
    // A default-layout target first becomes a possible parent when it
    // exists. A manifest-declared root would keep uncertainty beforehand.
    let entry = "#[path = \"../benchmarks/haystacks/code/rust-library.rs\"]\nmod hay;\n";
    fs::write(root.join("tests/entry.rs"), entry).map_err(|error| error.to_string())?;
    let mut all = files.clone();
    all.push(PathBuf::from("tests/entry.rs"));
    let target = load(&all)?;
    let reused =
        crate::analysis::facts::reuse_cached_index_with_loaded_files(cached, &root, &target, &[])?;
    let fresh = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        &root,
        &target,
        &[],
    )?;
    let _ = fs::remove_dir_all(&root);
    assert!(
        !outside(&fresh.index, HAY),
        "premise: the new entry links the file"
    );
    assert!(test_files(&fresh.index).contains(&HAY.to_string()));
    assert_eq!(test_files(&reused.index), test_files(&fresh.index));
    Ok(())
}

#[test]
fn leaf_addition_that_only_mentions_a_withheld_file_rebuilds_like_fresh() -> Result<(), String> {
    let (root, files) = fixture("mention", &[(HAY, HAY_SOURCE)])?;
    let load = |paths: &[PathBuf]| -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        paths
            .iter()
            .map(|path| {
                fs::read(root.join(path))
                    .map(|bytes| (path.clone(), bytes))
                    .map_err(|error| error.to_string())
            })
            .collect()
    };
    let cached = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        &root,
        &load(&files)?,
        &[],
    )?;
    assert!(outside(&cached.index, HAY), "premise: withheld before");
    // A bare mention links nothing, but it is doubt: the file is kept.
    fs::write(root.join("src/note.rs"), "// see rust-library.rs\n")
        .map_err(|error| error.to_string())?;
    let mut all = files.clone();
    all.push(PathBuf::from("src/note.rs"));
    let target = load(&all)?;
    let reused =
        crate::analysis::facts::reuse_cached_index_with_loaded_files(cached, &root, &target, &[])?;
    let fresh = crate::analysis::facts::build_extensible_analysis_index_from_loaded_files(
        &root,
        &target,
        &[],
    )?;
    let _ = fs::remove_dir_all(&root);
    assert!(!outside(&fresh.index, HAY), "premise: a mention is doubt");
    assert_eq!(outside(&reused.index, HAY), outside(&fresh.index, HAY));
    assert_eq!(test_files(&reused.index), test_files(&fresh.index));
    Ok(())
}
