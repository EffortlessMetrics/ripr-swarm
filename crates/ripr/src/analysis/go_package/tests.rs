#![cfg(not(ripr_lib_test_skip = "analysis::go_package"))]
//! Selected-root package identities at the analysis boundary (#6378).
use super::{Input, ModuleLimitation, Ownership, PackageId, SnapshotError, resolve};
use std::{collections::BTreeMap, error::Error, fs, path::Path};

type TestResult = Result<(), Box<dyn Error>>;

const SOURCE: &[u8] = b"package calc\n";
const EXTERNAL: &[u8] = b"package calc_test\n";

fn source(bytes: &[u8], end: usize) -> Input<'_> {
    Input::Source(bytes, Some(8..end))
}

fn package<'a>(module: &'a str, directory: Option<&'a str>, name: &'a str) -> Ownership<'a> {
    Ownership::Module(PackageId {
        module,
        directory,
        name,
    })
}

fn write_layout(root: &Path) -> std::io::Result<()> {
    for dir in ["lib", "other", "other/lib", "lib2"] {
        fs::create_dir_all(root.join(dir))?;
    }
    fs::write(
        root.join("go.mod"),
        b"// root\r\nmodule \"example.test/a\" // owner\r\ngo 1.23.0\r\ntoolchain go1.23.1\r\nrequire (\n example.test/dependency v1.0.2 // indirect\n)\n",
    )?;
    fs::write(
        root.join("other/go.mod"),
        b"module (\n example.test/b\n)\nreplace (\n example.test/a => ..\n)\n",
    )?;
    for file in [
        "main.go",
        "lib/x.go",
        "lib2/x.go",
        "other/root.go",
        "other/lib/x.go",
    ] {
        fs::write(root.join(file), SOURCE)?;
    }
    fs::write(root.join("lib2/GO.MOD"), b"module wrong")?;
    fs::write(root.join("go.work"), b"use ../outside")?;
    fs::write(root.join("lib/x_test.go"), EXTERNAL)
}

fn read_layout(root: &Path) -> Result<String, Box<dyn Error>> {
    let paths = [
        "go.mod",
        "go.work",
        "lib2/GO.MOD",
        "other/go.mod",
        "main.go",
        "lib/x.go",
        "lib2/x.go",
        "other/root.go",
        "other/lib/x.go",
        "lib/x_test.go",
    ];
    let mut bytes = BTreeMap::new();
    for path in paths {
        bytes.insert(path, fs::read(root.join(path))?);
    }
    let inputs = bytes
        .iter()
        .map(|(&path, data)| {
            let input = match path {
                "lib/x_test.go" => source(data, 17),
                _ if path.ends_with(".go") => source(data, 12),
                _ => Input::File(Some(data)),
            };
            (path, input)
        })
        .collect();
    let facts = resolve(&inputs, "fixture.package-clause.v1", 10, 4096)
        .map_err(|e| format!("refused fixture: {e:?}"))?;
    assert_eq!(
        (
            facts.modules.len(),
            facts.sources.len(),
            facts.unselected_files
        ),
        (2, 6, 2)
    );
    for (path, module, dir, name) in [
        ("main.go", "example.test/a", None, "calc"),
        ("lib/x.go", "example.test/a", Some("lib"), "calc"),
        ("lib2/x.go", "example.test/a", Some("lib2"), "calc"),
        ("other/root.go", "example.test/b", None, "calc"),
        ("other/lib/x.go", "example.test/b", Some("lib"), "calc"),
        ("lib/x_test.go", "example.test/a", Some("lib"), "calc_test"),
    ] {
        let fact = facts.sources.get(path).ok_or("missing selected source")?;
        assert_eq!(fact.ownership, package(module, dir, name));
        assert_eq!(fact.ordinary_package, Some("calc"));
        assert_eq!(
            fact.manifest,
            Some(if path.starts_with("other/") {
                "other/go.mod"
            } else {
                "go.mod"
            })
        );
        assert_eq!(fact.name_span, Some(8..8 + name.len()));
    }
    let outer = facts.modules["go.mod"]
        .as_ref()
        .map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        &bytes["go.mod"][outer.path_span.clone()],
        b"\"example.test/a\""
    );
    assert_eq!(
        (outer.go_version, outer.toolchain),
        (Some("1.23.0"), Some("go1.23.1"))
    );
    let inner = facts.modules["other/go.mod"]
        .as_ref()
        .map_err(|e| format!("{e:?}"))?;
    let [span] = &inner.unresolved_replacements[..] else {
        return Err("expected one unresolved replacement".into());
    };
    assert_eq!(
        &bytes["other/go.mod"][span.clone()],
        b"example.test/a => .."
    );
    Ok(facts.currentness)
}

#[test]
fn equal_names_in_relocated_modules_and_distinct_packages() -> TestResult {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("go.mod"), "module outside.invalid/decoy\n")?;
    let left = temp.path().join("left");
    let right = temp.path().join("deep/right");
    write_layout(&left)?;
    write_layout(&right)?;
    assert_eq!(read_layout(&left)?, read_layout(&right)?);
    let before = read_layout(&right)?;
    fs::OpenOptions::new()
        .append(true)
        .open(right.join("go.mod"))
        .and_then(|mut f| {
            use std::io::Write;
            f.write_all(b"// changed bytes only\n")
        })?;
    assert_ne!(read_layout(&right)?, before);
    Ok(())
}

#[test]
fn nearest_unavailable_or_invalid_manifest_blocks_ancestor_and_moduleless_is_explicit() -> TestResult
{
    for (manifest, expected) in [
        (None, ModuleLimitation::Unreadable),
        (
            Some(&b"module x\n\xff"[..]),
            ModuleLimitation::InvalidUtf8 { valid_up_to: 9 },
        ),
        (Some(&b"go 1.23\n"[..]), ModuleLimitation::MissingDirective),
        (
            Some(&b"module a\nmodule b\n"[..]),
            ModuleLimitation::Malformed,
        ),
        (Some(&b"module (\nsub\n"[..]), ModuleLimitation::Malformed),
        (
            Some(&b"module /outside/root\n"[..]),
            ModuleLimitation::Unsupported,
        ),
        (
            Some(&b"module x\nreplace bad"[..]),
            ModuleLimitation::Unsupported,
        ),
        (
            Some(&b"module x\nrequire example.org/z v2.0.0"[..]),
            ModuleLimitation::Unsupported,
        ),
    ] {
        let inputs = BTreeMap::from([
            ("go.mod", Input::File(Some(b"module root"))),
            ("sub/go.mod", Input::File(manifest)),
            ("sub/x.go", source(SOURCE, 12)),
            ("subject/x.go", source(SOURCE, 12)),
        ]);
        let facts = resolve(&inputs, "v1", 4, 512).map_err(|e| format!("{e:?}"))?;
        assert_eq!(
            facts.sources["sub/x.go"].ownership,
            Ownership::LimitedModule(expected)
        );
        assert_eq!(facts.sources["sub/x.go"].manifest, Some("sub/go.mod"));
        assert_eq!(
            facts.sources["subject/x.go"].ownership,
            package("root", Some("subject"), "calc")
        );
    }
    let inputs = BTreeMap::from([("sub/x.go", source(SOURCE, 12))]);
    let facts = resolve(&inputs, "v1", 1, 512).map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        facts.sources["sub/x.go"].ownership,
        Ownership::Synthetic {
            directory: "sub",
            name: "calc"
        }
    );
    Ok(())
}

#[test]
fn conflicting_package_and_duplicate_module_paths_are_limited() -> TestResult {
    let inputs = BTreeMap::from([
        ("go.mod", Input::File(Some(b"module root"))),
        ("b/go.mod", Input::File(Some(b"module root"))),
        ("b/x.go", source(SOURCE, 12)),
        ("lib/c.go", source(SOURCE, 12)),
        ("lib/z.go", source(EXTERNAL, 17)),
        ("bad/x.go", Input::Source(SOURCE, Some(90..92))),
    ]);
    let facts = resolve(&inputs, "v1", 6, 512).map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        facts.sources["b/x.go"].ownership,
        Ownership::DuplicateModule
    );
    assert_eq!(
        facts.sources["lib/c.go"].ownership,
        Ownership::ConflictingDeclarations
    );
    assert_eq!(
        facts.sources["lib/z.go"].ownership,
        Ownership::ConflictingDeclarations
    );
    assert_eq!(
        facts.sources["bad/x.go"].ownership,
        Ownership::MissingDeclaration
    );
    Ok(())
}

#[test]
fn refuse_incomplete_or_nonportable_snapshot_and_bind_parser_generation() -> TestResult {
    let inputs = BTreeMap::from([("x.go", source(SOURCE, 12))]);
    let bytes = 2 + "x.go".len() + SOURCE.len();
    let first = resolve(&inputs, "v1", 1, bytes).map_err(|e| format!("{e:?}"))?;
    assert_ne!(
        first.currentness,
        resolve(&inputs, "v2", 1, bytes)
            .map_err(|e| format!("{e:?}"))?
            .currentness
    );
    assert_eq!(
        resolve(&inputs, "v1", 1, bytes - 1),
        Err(SnapshotError::OverBudget { omitted: 1 })
    );
    assert_eq!(
        resolve(&inputs, "v1", 0, bytes),
        Err(SnapshotError::OverBudget { omitted: 1 })
    );
    for path in [
        "../go.mod",
        "/go.mod",
        concat!("C:", "/go.mod"),
        "a\\go.mod",
        "a/./go.mod",
    ] {
        let outside = BTreeMap::from([(path, Input::File(Some(b"module decoy")))]);
        assert_eq!(
            resolve(&outside, "v1", 1, 128),
            Err(SnapshotError::InvalidPath)
        );
    }
    Ok(())
}

#[test]
fn equal_import_paths_and_names_can_belong_to_different_modules() -> TestResult {
    let inputs = BTreeMap::from([
        ("go.mod", Input::File(Some(b"module example.test/a"))),
        (
            "inner/go.mod",
            Input::File(Some(b"module example.test/a/b")),
        ),
        ("b/c/x.go", source(SOURCE, 12)),
        ("inner/c/x.go", source(SOURCE, 12)),
    ]);
    let facts = resolve(&inputs, "v1", 4, 512).map_err(|e| format!("{e:?}"))?;
    let Ownership::Module(left) = &facts.sources["b/c/x.go"].ownership else {
        return Err("outer missing".into());
    };
    let Ownership::Module(right) = &facts.sources["inner/c/x.go"].ownership else {
        return Err("nested missing".into());
    };
    assert_eq!(left.name, right.name);
    let import_path = |id: &PackageId<'_>| format!("{}/{}", id.module, id.directory.unwrap_or(""));
    assert_eq!(import_path(left), "example.test/a/b/c");
    assert_eq!(import_path(left), import_path(right));
    assert_ne!(left, right);
    Ok(())
}

#[test]
fn the_cache_key_binds_the_unselected_count() -> Result<(), String> {
    let mut entries = BTreeMap::from([("go.mod", Input::File(Some(b"module sample")))]);
    let first = resolve(&entries, "fixture.v1", 2, 128).map_err(|e| format!("{e:?}"))?;
    entries.insert("go.work", Input::File(Some(b"use ./unrelated")));
    let second = resolve(&entries, "fixture.v1", 2, 128).map_err(|e| format!("{e:?}"))?;
    assert_eq!((first.unselected_files, second.unselected_files), (0, 1));
    assert_ne!(
        first.currentness, second.currentness,
        "different reported denominators must invalidate cached facts"
    );
    entries.insert("go.work", Input::File(Some(b"use ./changed")));
    let third = resolve(&entries, "fixture.v1", 2, 128).map_err(|e| format!("{e:?}"))?;
    assert_eq!(second.currentness, third.currentness);
    Ok(())
}

#[test]
fn ordinary_package_suffix_is_evidence_from_source_and_never_guessed() -> TestResult {
    let inputs = BTreeMap::from([
        ("go.mod", Input::File(Some(b"module example.test/root"))),
        ("p.go", source(b"package p_test", 14)),
        ("p_test.go", source(b"package p_test", 14)),
        ("external_test.go", source(b"package p_test_test", 19)),
        ("alone/external_test.go", source(b"package p_test", 14)),
    ]);
    let facts = resolve(&inputs, "v1", 5, 512).map_err(|e| format!("{e:?}"))?;
    for (path, declared) in [
        ("p.go", "p_test"),
        ("p_test.go", "p_test"),
        ("external_test.go", "p_test_test"),
    ] {
        let row = &facts.sources[path];
        assert_eq!(row.ordinary_package, Some("p_test"));
        assert_eq!(row.ownership, package("example.test/root", None, declared));
    }
    let alone = &facts.sources["alone/external_test.go"];
    assert_eq!(alone.ordinary_package, None);
    assert_eq!(
        alone.ownership,
        package("example.test/root", Some("alone"), "p_test")
    );
    Ok(())
}
