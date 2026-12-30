#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Filesystem probe memoization and semantics for [`super::module_value::compiled_package_shadow`] (#20760).

use super::module_value;
use std::collections::BTreeSet;
use std::ops::Deref;
use std::path::{Path, PathBuf};

/// Exclusive checkout-local fixture root for one test (#20760).
///
/// Avoids fixed paths under the process temp directory that `remove_dir_all`
/// could delete out from under unrelated harness state.
struct FixtureRoot(PathBuf);

impl FixtureRoot {
    fn new(label: &str) -> Result<Self, String> {
        let root = crate::testing::checkout_temp_dir().join(format!(
            "ripr-cpp-shadow-{label}-{}",
            crate::testing::unique_temp_suffix()
        ));
        std::fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        Ok(Self(root))
    }
}

impl Deref for FixtureRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn import_roots<'a>(sources: &[&'a Path]) -> BTreeSet<&'a Path> {
    sources
        .iter()
        .flat_map(|file| file.ancestors().skip(1))
        .collect()
}

fn shadow(root: &Path, sources: &[&Path], file: &Path) -> Result<(bool, usize), String> {
    let roots = import_roots(sources);
    let (shadowed, probe) = module_value::compiled_package_shadow_for_test(root, &roots, file);
    Ok((shadowed, probe.io_probe_count()))
}

fn nested_packages(root: &Path, depth: usize) -> Result<(PathBuf, Vec<PathBuf>), String> {
    let mut chain = PathBuf::new();
    let mut sources = vec![PathBuf::from("tests/test_m.py")];
    write_file(
        &root.join("tests/test_m.py"),
        "def test_a():\n    assert True\n",
    )?;
    for _ in 0..depth {
        chain.push("p");
        write_file(&root.join(&chain).join("__init__.py"), "")?;
        sources.push(chain.join("__init__.py"));
    }
    let module = chain.join("m.py");
    write_file(&root.join(&module), "VALUE = 1\n")?;
    sources.push(module.clone());
    let source_refs: Vec<PathBuf> = sources;
    Ok((module, source_refs))
}

#[test]
fn sourceless_pyc_under_test_root_shadows_the_module() -> Result<(), String> {
    let root = FixtureRoot::new("pyc")?;
    write_file(&root.join("tests/reach/ledger.pyc"), "fake")?;
    write_file(&root.join("reach/ledger.py"), "VALUE = 1\n")?;
    let sources = [
        Path::new("tests/reach/ledger.pyc"),
        Path::new("reach/ledger.py"),
    ];
    let (shadowed, _) = shadow(&root, &sources, Path::new("reach/ledger.py"))?;
    assert!(
        shadowed,
        "ledger.pyc on an import root should shadow ledger.py"
    );
    Ok(())
}

#[test]
fn sibling_module_py_shadows_a_nested_package_module() -> Result<(), String> {
    let root = FixtureRoot::new("sibling")?;
    write_file(&root.join("tests/shapes.py"), "def load():\n    return 0\n")?;
    write_file(&root.join("shapes/rates/table.py"), "VALUE = 1\n")?;
    write_file(&root.join("shapes/__init__.py"), "")?;
    write_file(&root.join("shapes/rates/__init__.py"), "")?;
    let sources = [
        Path::new("tests/shapes.py"),
        Path::new("shapes/rates/table.py"),
        Path::new("shapes/__init__.py"),
        Path::new("shapes/rates/__init__.py"),
    ];
    let (shadowed, _) = shadow(&root, &sources, Path::new("shapes/rates/table.py"))?;
    assert!(
        shadowed,
        "tests/shapes.py on an import root should shadow shapes.rates.table"
    );
    Ok(())
}

#[test]
fn compiled_extension_in_parent_shadows_the_next_component() -> Result<(), String> {
    let root = FixtureRoot::new("so")?;
    write_file(&root.join("pkg/inner.so"), "")?;
    write_file(&root.join("pkg/inner/deep.py"), "VALUE = 1\n")?;
    let sources = [Path::new("pkg/inner.so"), Path::new("pkg/inner/deep.py")];
    let (shadowed, _) = shadow(&root, &sources, Path::new("pkg/inner/deep.py"))?;
    assert!(
        shadowed,
        "pkg/inner.so should shadow the pkg.inner package path to deep.py"
    );
    Ok(())
}

#[test]
fn deep_nested_packages_without_competitors_stay_unshadowed() -> Result<(), String> {
    let root = FixtureRoot::new("deep-clean")?;
    let (module, sources): (PathBuf, Vec<PathBuf>) = nested_packages(&root, 12)?;
    let source_refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
    let (shadowed, _) = shadow(&root, &source_refs, module.as_path())?;
    assert!(
        !shadowed,
        "a deep package chain without competing imports should not shadow itself"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_test_root_module_file_shadows_the_package() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let root = FixtureRoot::new("symlink-module-file")?;
    write_file(
        &root.join("tests/test_owner.py"),
        "def test_x():\n    pass\n",
    )?;
    write_file(&root.join("shadow.txt"), "not python\n")?;
    write_file(&root.join("pkg/item.py"), "VALUE = 1\n")?;
    symlink("../shadow.txt", root.join("tests/pkg.py")).map_err(|error| error.to_string())?;

    let sources = [Path::new("tests/test_owner.py"), Path::new("pkg/item.py")];
    let (shadowed, _) = shadow(&root, &sources, Path::new("pkg/item.py"))?;
    assert!(
        shadowed,
        "tests/pkg.py symlink to a regular file should shadow pkg.item"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn symlinked_test_root_package_dir_shadows_the_package() -> Result<(), String> {
    use std::os::unix::fs::symlink;

    let root = FixtureRoot::new("symlink-package-dir")?;
    write_file(
        &root.join("tests/test_owner.py"),
        "def test_x():\n    pass\n",
    )?;
    write_file(&root.join("other/__init__.py"), "")?;
    write_file(&root.join("pkg/item.py"), "VALUE = 1\n")?;
    symlink("../other", root.join("tests/pkg")).map_err(|error| error.to_string())?;

    let sources = [Path::new("tests/test_owner.py"), Path::new("pkg/item.py")];
    let (shadowed, _) = shadow(&root, &sources, Path::new("pkg/item.py"))?;
    assert!(
        shadowed,
        "tests/pkg symlink to a package directory should shadow pkg.item"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_non_utf8_directory_entry_shadows_conservatively() -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let root = FixtureRoot::new("non-utf8")?;
    write_file(&root.join("pkg/m.py"), "VALUE = 1\n")?;
    let non_utf8 = OsStr::from_bytes(b"\xFF\xfe.dat");
    std::fs::write(root.join("pkg").join(non_utf8), b"x").map_err(|error| error.to_string())?;

    let sources = [Path::new("pkg/m.py")];
    let (shadowed, _) = shadow(&root, &sources, Path::new("pkg/m.py"))?;
    assert!(
        shadowed,
        "a non-UTF-8 directory entry makes compiled_entry unreadable (#9226)"
    );

    Ok(())
}

#[test]
fn wide_multi_file_workspace_retains_bounded_positive_path_cache() -> Result<(), String> {
    let root = FixtureRoot::new("wide")?;
    let file_count = 48usize;
    let mut sources = Vec::new();
    for index in 0..file_count {
        let module = format!("pkg{index}/target.py");
        write_file(&root.join(&module), "VALUE = 1\n")?;
        write_file(&root.join(format!("pkg{index}/__init__.py")), "")?;
        sources.push(PathBuf::from(module));
    }
    write_file(
        &root.join("tests/test_all.py"),
        "def test_a():\n    assert True\n",
    )?;
    sources.push(PathBuf::from("tests/test_all.py"));
    let source_refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
    let roots = import_roots(&source_refs);

    let mut probe = module_value::CompiledPackageShadowProbe::default();
    for file in &sources {
        let _ = module_value::compiled_package_shadow(&mut probe, &root, &roots, file.as_path());
    }

    let positive_cap = file_count.saturating_mul(4).saturating_add(64);
    assert!(
        probe.retained_positive_path_cache_len() <= positive_cap,
        "positive path cache len {} should stay bounded on a wide diff (cap {positive_cap})",
        probe.retained_positive_path_cache_len()
    );
    let listing_cap = file_count.saturating_mul(3).saturating_add(32);
    assert!(
        probe.directory_listing_cache_len() <= listing_cap,
        "directory listing cache len {} should stay bounded (cap {listing_cap})",
        probe.directory_listing_cache_len()
    );

    Ok(())
}

#[test]
fn eighty_nested_packages_finish_with_linear_directory_probes() -> Result<(), String> {
    let root = FixtureRoot::new("deep-80")?;
    let depth = 80;
    let (module, sources) = nested_packages(&root, depth)?;
    write_file(&root.join(module.with_file_name("p")), "ordinary file")?;
    let source_refs: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
    let roots = import_roots(&source_refs);

    let (shadowed, mut probe) =
        module_value::compiled_package_shadow_for_test(&root, &roots, module.as_path());

    assert!(
        !shadowed,
        "expected no shadow for the issue's deep nested package fixture"
    );
    // Without memoization this scenario drives tens of thousands of listings;
    // each distinct directory should be listed at most once per probe kind.
    let linear_cap = depth
        .saturating_mul(32)
        .saturating_add(roots.len().saturating_mul(16));
    assert!(
        probe.io_probe_count() <= linear_cap,
        "probe count {} should stay near O(depth); cap was {linear_cap}",
        probe.io_probe_count()
    );
    let metadata_cap = depth
        .saturating_mul(32)
        .saturating_add(roots.len().saturating_mul(8));
    assert!(
        probe.metadata_probe_count() <= metadata_cap,
        "metadata probe count {} should stay near O(depth); cap was {metadata_cap}",
        probe.metadata_probe_count()
    );

    let probes_after_first = probe.io_probe_count();
    let metadata_after_first = probe.metadata_probe_count();
    let again = module_value::compiled_package_shadow(&mut probe, &root, &roots, module.as_path());
    assert_eq!(again, shadowed);
    assert_eq!(
        probe.io_probe_count(),
        probes_after_first,
        "a warm probe cache must not touch the filesystem again"
    );
    assert_eq!(
        probe.metadata_probe_count(),
        metadata_after_first,
        "a warm rerun must not repeat path.is_file/is_dir metadata probes"
    );

    Ok(())
}
