#![cfg(not(ripr_lib_test_skip = "analysis::workspace"))]
use super::*;

#[test]
fn context_for_files_records_only_build_scripts_cargo_compiles() -> Result<(), String> {
    // Cargo builds `build.rs` by default, `package.build = "path"` by
    // name, nothing under `build = false`, and nothing for a virtual
    // workspace or a directory with no manifest.
    let dir = unique_workspace("build-scripts-ctx");
    let files = [
        (
            "default/Cargo.toml",
            "[package]\nname='d'\nversion='0.1.0'\n",
        ),
        ("default/build.rs", "fn main() {}\n"),
        (
            "custom/Cargo.toml",
            "[package]\nname='c'\nversion='0.1.0'\nbuild='tools/gen.rs'\n",
        ),
        ("custom/src/lib.rs", "pub fn f() {}\n"),
        ("custom/tools/gen.rs", "fn main() {}\n"),
        (
            "disabled/Cargo.toml",
            "[package]\nname='x'\nversion='0.1.0'\nbuild=false\n",
        ),
        ("disabled/build.rs", "compile_error!(\"never built\");\n"),
        ("virtual/Cargo.toml", "[workspace]\nmembers=[]\n"),
        ("virtual/build.rs", "fn main() {}\n"),
        ("loose/build.rs", "fn main() {}\n"),
    ];
    for (path, text) in files {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, text).map_err(|e| e.to_string())?;
    }
    let rust_files = [
        "default/build.rs",
        "custom/src/lib.rs",
        "custom/tools/gen.rs",
        "disabled/build.rs",
        "virtual/build.rs",
        "loose/build.rs",
    ]
    .map(PathBuf::from);
    let context = context_for_files(&dir, rust_files.iter().map(PathBuf::as_path));
    assert_eq!(
        context.build_scripts,
        BTreeSet::from([
            PathBuf::from("custom/tools/gen.rs"),
            PathBuf::from("default/build.rs"),
        ])
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn context_for_files_records_declared_lib_and_bin_roots() -> Result<(), String> {
    // `[lib]` is a table and `[[bin]]` an array; both may point outside
    // `src/`. `./` and `..` spellings resolve to the diff's identity.
    // Files below a root in its own directory are admitted only when the
    // same package owns them; a root beside (or above) its manifest
    // never declares the whole package directory.
    let dir = unique_workspace("production-roots-ctx");
    let files = [
        (
            "Cargo.toml",
            "[package]\nname='odd'\nversion='0.1.0'\n[lib]\npath='./lib/odd.rs'\n[[bin]]\nname='cli'\npath='tools/x/../cli.rs'\n",
        ),
        ("lib/odd.rs", "pub fn f() {}\n"),
        ("lib/odd/helper.rs", "pub fn g() {}\n"),
        ("tools/cli.rs", "fn main() {}\n"),
        ("scripts/gen.rs", "fn main() {}\n"),
        (
            "lib/nested/Cargo.toml",
            "[package]\nname='nested'\nversion='0.1.0'\nbuild=false\n",
        ),
        ("lib/nested/build.rs", "compile_error!(\"never built\");\n"),
        (
            "flat/Cargo.toml",
            "[package]\nname='flat'\nversion='0.1.0'\n[lib]\npath='lib.rs'\n",
        ),
        ("flat/lib.rs", "pub fn f() {}\n"),
        ("flat/loose.rs", "pub fn f() {}\n"),
        (
            "up/Cargo.toml",
            "[package]\nname='up'\nversion='0.1.0'\n[lib]\npath='../shared.rs'\n",
        ),
        ("shared.rs", "pub fn f() {}\n"),
        ("up/loose.rs", "pub fn f() {}\n"),
        (
            "plain/Cargo.toml",
            "[package]\nname='plain'\nversion='0.1.0'\n",
        ),
        ("plain/src/lib.rs", "pub fn f() {}\n"),
    ];
    for (path, text) in files {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, text).map_err(|e| e.to_string())?;
    }
    let rust_files = [
        "lib/odd.rs",
        "lib/odd/helper.rs",
        "lib/nested/build.rs",
        "tools/cli.rs",
        "scripts/gen.rs",
        "flat/lib.rs",
        "flat/loose.rs",
        "up/loose.rs",
        "plain/src/lib.rs",
    ]
    .map(PathBuf::from);
    let context = context_for_files(&dir, rust_files.iter().map(PathBuf::as_path));
    assert_eq!(
        context.declared_production_sources,
        BTreeSet::from([
            PathBuf::from("flat/lib.rs"),
            PathBuf::from("lib/odd.rs"),
            PathBuf::from("lib/odd/helper.rs"),
            PathBuf::from("shared.rs"),
            PathBuf::from("tools/cli.rs"),
        ]),
        "the nested package's build.rs, loose files beside a flat root, and \
             files beside an escaping root stay undeclared"
    );

    // A `.` workspace root (the CLI default) strips to the same identities.
    let relative = context_for_files(Path::new("."), std::iter::empty());
    assert!(relative.declared_production_sources.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn context_for_files_collects_declared_targets_from_disk() -> Result<(), String> {
    // #3283 discriminating test for the aggregation itself: a real
    // manifest on disk contributes its declared targets, workspace
    // relative, while an unrelated package contributes nothing.
    let dir = unique_workspace("targets-ctx");
    std::fs::create_dir_all(dir.join("pkg-a/src")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir.join("pkg-b/src")).map_err(|e| e.to_string())?;
    std::fs::write(
        dir.join("pkg-a/Cargo.toml"),
        "[package]\nname='a'\nversion='0.1.0'\n\n[[test]]\npath='src/contract_test.rs'\n[[bench]]\npath='src/perf.rs'\n",
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(
        dir.join("pkg-b/Cargo.toml"),
        "[package]\nname='b'\nversion='0.1.0'\n",
    )
    .map_err(|error| error.to_string())?;
    let files = [dir.join("pkg-a/src/lib.rs"), dir.join("pkg-b/src/lib.rs")]
        .iter()
        .map(|path| {
            path.strip_prefix(&dir)
                .map(Path::to_path_buf)
                .unwrap_or_else(|_| path.clone())
        })
        .collect::<Vec<_>>();
    let context = context_for_files(
        &dir,
        files.iter().map(|path| path.as_path()).collect::<Vec<_>>(),
    );
    assert!(
        context
            .declared_test_targets
            .contains(&PathBuf::from("pkg-a/src/contract_test.rs"))
    );
    assert!(
        context
            .declared_bench_targets
            .contains(&PathBuf::from("pkg-a/src/perf.rs"))
    );
    assert!(context.production_like_targets.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #8629: a package can declare hundreds of test programs, so listing them
/// again for every source file took seconds of each check.
#[test]
fn context_for_files_lists_each_package_once() -> Result<(), String> {
    let dir = unique_workspace("package-once-ctx");
    let mut rust_files = Vec::new();
    for package in ["a", "b"] {
        for folder in ["src", "tests"] {
            std::fs::create_dir_all(dir.join(package).join(folder)).map_err(|e| e.to_string())?;
        }
        std::fs::write(
            dir.join(package).join("Cargo.toml"),
            format!(
                "[package]\nname='{package}'\nversion='0.1.0'\n[[test]]\nname='t'\npath='tests/t.rs'\n"
            ),
        )
        .map_err(|e| e.to_string())?;
        for file in ["src/lib.rs", "src/one.rs", "src/two.rs", "tests/t.rs"] {
            std::fs::write(dir.join(package).join(file), "").map_err(|e| e.to_string())?;
            rust_files.push(PathBuf::from(package).join(file));
        }
    }
    let before = PACKAGE_DECLARATIONS.with(std::cell::Cell::get);
    let context = context_for_files(&dir, rust_files.iter().map(PathBuf::as_path));
    let declared = PACKAGE_DECLARATIONS.with(std::cell::Cell::get) - before;
    assert_eq!(
        context.declared_test_targets,
        BTreeSet::from([PathBuf::from("a/tests/t.rs"), PathBuf::from("b/tests/t.rs")])
    );
    assert_eq!(declared, 2, "eight files of two packages");
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
