#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
//! Import-route initializer scan bounds for [`super::import_identity`] (#20760).

use super::import_identity::{
    self, ImportPathAdmission, ImportShadowRoots, inert_initializer_check_count,
    reset_source_initializer_scan_count, source_initializer_scan_count,
};
use super::module_value::{self, ForeignWrites};
use std::collections::{BTreeSet, HashMap};
use std::ops::Deref;
use std::path::{Path, PathBuf};

struct FixtureRoot(PathBuf);

impl FixtureRoot {
    fn new(label: &str) -> Result<Self, String> {
        let root = crate::testing::checkout_temp_dir().join(format!(
            "ripr-import-identity-{label}-{}",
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

fn nested_packages(
    root: &Path,
    depth: usize,
) -> Result<(PathBuf, HashMap<PathBuf, String>), String> {
    let mut chain = PathBuf::new();
    let mut sources = HashMap::new();
    let test_py = PathBuf::from("tests/test_m.py");
    let test_body = "def test_a():\n    assert True\n";
    write_file(&root.join(&test_py), test_body)?;
    sources.insert(test_py, test_body.to_string());
    for _ in 0..depth {
        chain.push("p");
        let init = chain.join("__init__.py");
        write_file(&root.join(&init), "pass\n")?;
        sources.insert(init, "pass\n".to_string());
    }
    let module = chain.join("m.py");
    let module_body = "VALUE = 1\n";
    write_file(&root.join(&module), module_body)?;
    sources.insert(module.clone(), module_body.to_string());
    Ok((module, sources))
}

#[test]
fn import_routes_reuse_only_the_checked_owner_packages() -> Result<(), String> {
    let root = FixtureRoot::new("route-cache")?;
    let depth = 12;
    let (module, sources) = nested_packages(&root, depth)?;
    let roots_set: BTreeSet<PathBuf> = sources
        .keys()
        .flat_map(|file| file.ancestors().skip(1))
        .map(Path::to_path_buf)
        .collect();
    let root_refs: BTreeSet<&Path> = roots_set.iter().map(PathBuf::as_path).collect();
    let extension_names = BTreeSet::new();

    reset_source_initializer_scan_count();
    let mut probe = module_value::CompiledPackageShadowProbe::default();
    assert!(
        import_identity::module_import_unshadowed(
            &root,
            module.as_path(),
            &sources,
            ImportShadowRoots {
                probe: &mut probe,
                import_roots: &root_refs,
                extension_names: Some(&extension_names),
            },
            ImportPathAdmission::Existing,
            &ForeignWrites::default(),
        ),
        "fixture should satisfy import custody for the deep owner module"
    );
    assert_eq!(
        source_initializer_scan_count(),
        depth,
        "each owner package directory should be scanned once per module_import_unshadowed call"
    );
    assert_eq!(
        inert_initializer_check_count(),
        depth,
        "import routes should not re-walk owner __init__.py files validated in own_package_chain"
    );
    Ok(())
}
