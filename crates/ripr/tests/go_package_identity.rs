//! Selected-root package identities at the analysis library boundary (#6378).
use ripr::analysis::go_package::{
    Input, ModuleLimitation, Ownership, PackageId, SnapshotError, resolve,
};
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
        b"// root\r\nmodule \"example.test/a\" // owner\r\ngo 1.23.0\r\ntoolchain go1.23.1\r\n",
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
    fs::write(root.join("lib/x_test.go"), EXTERNAL)
}

fn read_layout(root: &Path) -> Result<String, Box<dyn Error>> {
    let paths = [
        "go.mod",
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
                "go.mod" | "other/go.mod" => Input::Manifest(Some(data)),
                "lib/x_test.go" => source(data, 17),
                _ => source(data, 12),
            };
            (path, input)
        })
        .collect();
    let facts = resolve(&inputs, "fixture.package-clause.v1", 8, 4096)
        .map_err(|e| format!("refused fixture: {e:?}"))?;
    assert_eq!((facts.modules.len(), facts.sources.len()), (2, 6));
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
            Some(&b"module x\nrequire example.org/z v0.1.0"[..]),
            ModuleLimitation::Unsupported,
        ),
    ] {
        let inputs = BTreeMap::from([
            ("go.mod", Input::Manifest(Some(b"module root"))),
            ("sub/go.mod", Input::Manifest(manifest)),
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
        ("go.mod", Input::Manifest(Some(b"module root"))),
        ("b/go.mod", Input::Manifest(Some(b"module root"))),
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
        "C:/go.mod",
        "a\\go.mod",
        "a/./go.mod",
        "go.work",
    ] {
        let outside = BTreeMap::from([(path, Input::Manifest(Some(b"module decoy")))]);
        assert_eq!(
            resolve(&outside, "v1", 1, 128),
            Err(SnapshotError::InvalidPath)
        );
    }
    Ok(())
}
