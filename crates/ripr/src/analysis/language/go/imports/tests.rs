#![cfg(not(ripr_lib_test_skip = "analysis::language::go"))]
use super::super::GoAdapter;
use super::{Alias, FileImports, Limit, Limitation, ProjectFile, Target};

// Stand-ins for the selected project's immutable IDs and membership answers.
// Both local paths end in "testing". Neither package declares that name.
fn target<'a>(path: &str) -> Target<'a, u32> {
    match path {
        "local.test/m/left/testing" => Target::Repository {
            id: &10,
            declared_name: "leftimpl",
        },
        "local.test/m/right/testing" => Target::Repository {
            id: &20,
            declared_name: "rightimpl",
        },
        "local.test/m/redirected" => Target::Unresolved,
        _ => Target::External,
    }
}

fn collect(source: &str) -> Result<FileImports<'_, u32>, Limit> {
    GoAdapter::imports(
        "pkg/file.go",
        Some(ProjectFile {
            file: "pkg/file.go",
            captured_source: source,
            package: &1,
            revision: "graph-a",
        }),
        source,
        target,
        || false,
    )
}

#[test]
fn local_identity_uses_project_declarations_and_preserves_source_order_and_byte_spans()
-> Result<(), Limit> {
    let source = "// π\npackage p\nimport (\n rr `local.test/m/right/testing`\n \"local.test/m/left/testing\"\n tt \"testing\"\n)\n// import fake \"testing\"\nconst trap = `import phantom \"testing\"`\n";
    let facts = collect(source)?;
    assert!(facts.limitations.is_empty(), "{:?}", facts.limitations);
    assert_eq!(facts.rows.len(), 3);
    assert_eq!(
        facts
            .rows
            .iter()
            .map(|r| r.path.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("local.test/m/left/testing"),
            Some("local.test/m/right/testing"),
            Some("testing")
        ]
    );
    assert!(facts.rows[1].span.start < facts.rows[0].span.start);
    assert_eq!(
        &source[facts.rows[1].span.clone()],
        "rr `local.test/m/right/testing`"
    );
    assert_eq!(
        &source[facts.rows[1].path_span.clone()],
        "`local.test/m/right/testing`"
    );
    assert_eq!(
        facts.registered("leftimpl").map(|r| &r.target),
        Some(&target("local.test/m/left/testing"))
    );
    assert_eq!(
        facts.registered("rr").map(|r| &r.target),
        Some(&target("local.test/m/right/testing"))
    );
    assert_eq!(
        facts.registered("tt").and_then(|r| r.path.as_deref()),
        Some("testing")
    );
    for absent in ["rightimpl", "testing", "fake", "phantom"] {
        assert!(facts.registered(absent).is_none(), "{absent}");
    }
    Ok(())
}

#[test]
fn blank_dot_and_same_spelling_packages_do_not_supply_a_testing_binding() -> Result<(), Limit> {
    let facts = collect(
        "package p\nimport (\n . \"testing\"\n _ \"vendor.test/testing\"\n testing \"local.test/m/left/testing\"\n)\n",
    )?;
    assert_eq!(
        facts.rows.iter().filter(|r| r.alias == Alias::Dot).count(),
        1
    );
    assert_eq!(
        facts
            .rows
            .iter()
            .filter(|r| r.alias == Alias::Blank)
            .count(),
        1
    );
    for absent in ["T", ".", "_", "tt"] {
        assert!(facts.registered(absent).is_none());
    }
    assert_eq!(
        facts.registered("testing").and_then(|r| r.path.as_deref()),
        Some("local.test/m/left/testing")
    );
    let standard = collect("package p\nimport \"testing\"\n")?;
    assert_eq!(
        standard.registered("testing").map(|r| &r.target),
        Some(&Target::External)
    );
    Ok(())
}

#[test]
fn unknown_default_name_withholds_only_its_own_binding() -> Result<(), Limit> {
    let unknown = collect(
        "package p\nimport (\n tt \"testing\"\n \"testing\"\n \"outside.test/testing/v2\"\n \"fmt\"\n \"local.test/m/redirected\"\n)\n",
    )?;
    assert_eq!(
        unknown
            .limitations
            .iter()
            .filter(|l| matches!(l, Limitation::UnknownDefaultName(_)))
            .count(),
        3
    );
    for name in ["testing", "tt"] {
        assert_eq!(
            unknown.registered(name).and_then(|r| r.path.as_deref()),
            Some("testing"),
            "{name}"
        );
    }
    for absent in ["v2", "fmt", "redirected"] {
        assert!(unknown.registered(absent).is_none(), "{absent}");
    }
    // A dot import beside them still refuses exported names.
    let dotted =
        collect("package p\nimport (\n T \"testing\"\n . \"other.test/exported\"\n \"fmt\"\n)\n")?;
    assert!(dotted.registered("T").is_none());
    let explicit = collect("package p\nimport v \"outside.test/testing/v2\"\n")?;
    assert_eq!(
        explicit.registered("v").and_then(|r| r.path.as_deref()),
        Some("outside.test/testing/v2")
    );
    assert_eq!(explicit.rows[0].target, Target::External);
    Ok(())
}

#[test]
fn repeated_aliases_fail_closed_and_retain_unambiguous_siblings() -> Result<(), Limit> {
    let facts = collect(
        "package p\nimport (\n testing \"one.test/a\"\n \"testing\"\n testing \"two.test/b\"\n ok \"three.test/c\"\n)\n",
    )?;
    assert_eq!(
        facts.limitations,
        [Limitation::DuplicateAlias("testing".into())]
    );
    assert!(facts.registered("testing").is_none());
    assert_eq!(
        facts.registered("ok").and_then(|r| r.path.as_deref()),
        Some("three.test/c")
    );
    Ok(())
}

#[test]
fn incomplete_or_redirected_project_retains_only_written_authority() -> Result<(), Limit> {
    let source = "package p\nimport tt \"testing\"\n";
    let queried = std::cell::Cell::new(false);
    let absent = GoAdapter::imports(
        "p.go",
        None::<ProjectFile<'_, u32>>,
        source,
        |_| {
            queried.set(true);
            Target::External
        },
        || false,
    )?;
    assert!(!queried.get());
    assert_eq!(absent.rows[0].written, "\"testing\"");
    assert_eq!(absent.rows[0].alias, Alias::Explicit("tt"));
    assert!(absent.limitations.contains(&Limitation::MissingProject));
    assert!(absent.registered("tt").is_none());
    let replaced = collect("package p\nimport tt \"local.test/m/redirected\"\n")?;
    assert_eq!(replaced.rows[0].target, Target::Unresolved);
    assert!(replaced.registered("tt").is_none());
    Ok(())
}

#[test]
fn malformed_or_unsupported_source_retains_intact_written_siblings() -> Result<(), Limit> {
    for damaged in [
        "import (\n bad = \"invalid\"\n)",
        "import bad \"bad path\"",
        "import init \"testing\"",
        "import á \"testing\"",
    ] {
        let source = format!("package p\n{damaged}\nimport tt \"testing\"\n");
        let facts = collect(&source)?;
        assert!(!facts.limitations.is_empty(), "{source}");
        assert!(
            facts
                .rows
                .iter()
                .any(|r| r.alias == Alias::Explicit("tt") && r.path.as_deref() == Some("testing")),
            "{facts:?}"
        );
        assert!(facts.registered("tt").is_none());
    }
    Ok(())
}

#[test]
fn identity_changes_with_source_project_file_or_package() -> Result<(), Limit> {
    let source = "package p\nimport t \"testing\"\n";
    let first = collect(source)?;
    assert_eq!(first.identity, collect(source)?.identity);
    assert_ne!(
        first.identity,
        collect("package p\nimport q \"testing\"\n")?.identity
    );
    for (file, package, revision) in [
        ("pkg/other.go", &1, "graph-a"),
        ("pkg/file.go", &2, "graph-a"),
        ("pkg/file.go", &1, "graph-b"),
    ] {
        let other = GoAdapter::imports(
            file,
            Some(ProjectFile {
                file,
                captured_source: source,
                package,
                revision,
            }),
            source,
            target,
            || false,
        )?;
        assert_ne!(first.identity, other.identity);
    }
    Ok(())
}

#[test]
fn resource_or_cancellation_limits_never_return_a_partial_registration() {
    let source = "package p\nimport tt \"testing\"\n";
    assert!(matches!(
        GoAdapter::imports("p.go", None, source, target, || true),
        Err(Limit::Cancelled)
    ));
    assert!(matches!(
        collect(&" ".repeat(super::parser::MAX_BYTES + 1)),
        Err(Limit::SourceBytes)
    ));
}

#[test]
fn decoded_paths_retain_original_spelling_and_dot_refuses_exported_collisions() -> Result<(), Limit>
{
    let source = r#"package /* legal */ p
import (
  Ω "te\x73ting"
  δ "te\163ting"
  . "other.test/exported"
)
"#;
    let facts = collect(source)?;
    assert!(facts.limitations.is_empty(), "{:?}", facts.limitations);
    assert!(facts.registered("Ω").is_none());
    let lower = facts.registered("δ");
    assert_eq!(lower.and_then(|r| r.path.as_deref()), Some("testing"));
    assert_eq!(lower.map(|r| r.written), Some(r#""te\163ting""#));
    Ok(())
}

#[test]
fn changed_local_declaration_uses_the_new_project_name_and_identity() -> Result<(), Limit> {
    let source = "package p\nimport \"local.test/m/left/testing\"\n";
    let first = collect(source)?;
    let renamed = GoAdapter::imports(
        "pkg/file.go",
        Some(ProjectFile {
            file: "pkg/file.go",
            captured_source: source,
            package: &1,
            revision: "graph-b",
        }),
        source,
        |_| Target::Repository {
            id: &11,
            declared_name: "renamed",
        },
        || false,
    )?;
    assert_ne!(first.identity, renamed.identity);
    assert!(renamed.registered("leftimpl").is_none());
    assert_eq!(
        renamed.registered("renamed").map(|r| &r.target),
        Some(&Target::Repository {
            id: &11,
            declared_name: "renamed"
        })
    );
    Ok(())
}

#[test]
fn stale_project_cannot_relabel_changed_source_or_a_different_file_as_current() -> Result<(), Limit>
{
    let source = "package p\nimport tt \"testing\"\n";
    for (file, captured_source, revision) in [
        ("old.go", source, "graph-a"),
        ("p.go", "package p\n", "graph-a"),
        ("p.go", source, ""),
    ] {
        let queried = std::cell::Cell::new(false);
        let stale = GoAdapter::imports(
            "p.go",
            Some(ProjectFile {
                file,
                captured_source,
                revision,
                package: &1,
            }),
            source,
            |_| {
                queried.set(true);
                Target::External
            },
            || false,
        )?;
        assert!(!queried.get());
        assert!(stale.limitations.contains(&Limitation::StaleProject));
        assert_eq!(stale.rows[0].written, "\"testing\"");
        assert!(stale.registered("tt").is_none());
    }
    Ok(())
}

#[test]
fn statements_in_a_file_header_do_not_authorize_package_registration() -> Result<(), Limit> {
    for statement in ["return", "x := 3"] {
        let source = format!("package p\nimport tt \"testing\"\n{statement}\n");
        let facts = collect(&source)?;
        assert_eq!(facts.rows.len(), 1);
        assert_eq!(facts.rows[0].written, "\"testing\"");
        assert!(facts.registered("tt").is_none(), "top-level {statement}");
        assert!(
            facts
                .limitations
                .iter()
                .any(|l| matches!(l, Limitation::MalformedSyntax(_)))
        );
    }
    Ok(())
}

#[test]
fn a_path_that_only_ends_in_testing_is_not_the_testing_package() -> Result<(), Limit> {
    let facts = collect("package p\nimport \"other.test/x/testing\"\n")?;
    assert_eq!(facts.rows[0].target, Target::External);
    assert!(facts.registered("testing").is_none());
    Ok(())
}

#[test]
fn damaged_or_misordered_files_register_nothing() -> Result<(), Limit> {
    for source in [
        "package p\nimport tt \"testing\"\nfunc broken(",
        "package p\nvar N = 1\nimport tt \"testing\"\n",
        "import tt \"testing\"\n",
    ] {
        let facts = collect(source)?;
        assert_eq!(facts.rows.len(), 1, "{source}");
        assert!(facts.registered("tt").is_none(), "{source}");
        assert!(
            facts
                .limitations
                .iter()
                .any(|l| matches!(l, Limitation::MalformedSyntax(_))),
            "{source}"
        );
    }
    // With no import to trip over, the missing package clause is still recorded.
    let headless = collect("// no package clause\n")?;
    assert!(
        matches!(headless.limitations[..], [Limitation::MalformedSyntax(_)]),
        "{headless:?}"
    );
    Ok(())
}

#[test]
fn a_repository_name_that_cannot_be_imported_stays_unresolved() -> Result<(), Limit> {
    let source = "package p\nimport \"local.test/m/cmd\"\n";
    for declared_name in ["main", "not-a-name"] {
        let facts = GoAdapter::imports(
            "p.go",
            Some(ProjectFile {
                file: "p.go",
                captured_source: source,
                package: &1,
                revision: "graph-a",
            }),
            source,
            |_| Target::Repository {
                id: &30,
                declared_name,
            },
            || false,
        )?;
        assert_eq!(facts.rows[0].target, Target::Unresolved, "{declared_name}");
        assert!(facts.registered(declared_name).is_none(), "{declared_name}");
    }
    Ok(())
}

#[test]
fn cgo_is_unsupported_and_raw_paths_drop_carriage_returns() -> Result<(), Limit> {
    let cgo = collect("package p\nimport \"C\"\n")?;
    assert_eq!(cgo.rows[0].path, None);
    assert!(
        cgo.limitations
            .iter()
            .any(|l| matches!(l, Limitation::UnsupportedPath(_)))
    );
    let raw = collect("package p\nimport tt `test\ring`\n")?;
    assert_eq!(
        raw.registered("tt").and_then(|r| r.path.as_deref()),
        Some("testing")
    );
    Ok(())
}
