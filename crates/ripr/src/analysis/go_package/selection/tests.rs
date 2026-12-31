#![cfg(not(ripr_lib_test_skip = "analysis::go_package"))]
//! #6403. The input selector runs on local bytes with no Go binary or environment lookup.
use super::{
    Limits, Selection, SelectionError, SourceAdmission, SourcePolicy, Workspace, select_snapshot,
};
use std::{collections::BTreeMap, path::Path};

const LIMITS: Limits = Limits {
    entries: 100,
    bytes: 8192,
    packages: 8,
};
type Files = BTreeMap<String, Vec<u8>>;

fn layout() -> Files {
    [
        ("go.work", "go 1.22\nuse (\n ./m\n ./other\n)\n"),
        ("m/go.mod", "module example.test/m\ngo 1.22\n"),
        ("m/a.go", "package m\n"),
        ("m/a_test.go", "package m_test\n"),
        ("m/lib/b.go", "package b\n"),
        ("m/lib/nested/go.mod", "module example.test/nested\n"),
        ("m/lib/nested/c.go", "package c\n"),
        ("m/go.sum", ""),
        ("m/bad/x.go", "invalid\n"),
        ("m/ignored.go", "ignored\n"),
        ("other/go.mod", "module example.test/other\n"),
        ("other/b.go", "package b\n"),
    ]
    .into_iter()
    .map(|(path, bytes)| (path.to_owned(), bytes.as_bytes().to_vec()))
    .collect()
}

// Known byte spans on the fixed fixture inputs stand in for the adapter.
struct FixturePolicy;

impl SourcePolicy for FixturePolicy {
    fn generation(&self) -> &str {
        "fixture-spans.v1"
    }
    fn selected(&self, path: &str, _: &[u8], ordinary: Option<&str>) -> bool {
        // A conventional external-test clause needs its evidenced ordinary package.
        if path == "m/a_test.go" {
            assert_eq!(ordinary, Some("m"));
        }
        !path.ends_with("skipped.go")
    }
    fn header(&self, path: &str, bytes: &[u8]) -> SourceAdmission {
        if path.ends_with("/ignored.go") {
            return SourceAdmission::Excluded;
        }
        let span = match bytes {
            b"package m\n" | b"package b\n" | b"package c\n" => Some(8..9),
            b"package m_test\n" => Some(8..14),
            _ => None,
        };
        SourceAdmission::Parsed(span)
    }
}
fn select(
    root: &Path,
    files: &Files,
    workspace: Workspace,
    limits: Limits,
) -> Result<Selection, SelectionError> {
    select_snapshot(root, files, "m/go.mod", workspace, limits, &FixturePolicy)
}

#[test]
fn workspace_selection_binds_current_inputs_and_keeps_concrete_roots_separate() -> Result<(), String>
{
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut files = layout();
    let first = |f: &Files| {
        select(tmp.path(), f, Workspace::RootFile, LIMITS).map_err(|e| format!("{e:?}"))
    };
    let before = first(&files)?;
    assert_eq!(before.packages, [".", "./lib"]);
    assert_eq!(before.limited_directories, ["m/bad"]);
    assert_eq!(before.module, "example.test/m");
    assert_eq!(before.manifest, "m/go.mod");
    assert_eq!(
        before.workspace_members,
        BTreeMap::from([
            ("example.test/m".to_owned(), "m/go.mod".to_owned()),
            ("example.test/other".to_owned(), "other/go.mod".to_owned()),
        ])
    );
    assert_eq!(before.input_files, files.len());
    assert_eq!(
        before.input_bytes,
        "fixture-spans.v1".len() + files.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()
    );
    assert_eq!(before.limits, LIMITS);
    assert_eq!(before.omitted_packages, 0);
    let other = select(
        &tmp.path().join("relocated"),
        &files,
        Workspace::RootFile,
        LIMITS,
    )
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(other.currentness, before.currentness);
    assert_ne!(other.cwd, before.cwd);
    assert_ne!(other.gowork, before.gowork);
    assert_eq!(before.gowork, tmp.path().join("go.work").as_os_str());
    for (path, bytes) in [
        ("go.work", "go 1.22\nuse ./other\nuse ./m\n"),
        ("m/go.mod", "module example.test/renamed\n"),
        ("m/ignored.go", "other excluded bytes\n"),
        ("m/go.sum", "changed"),
        ("go.work.sum", "changed"),
    ] {
        let mut moved = files.clone();
        moved.insert(path.to_owned(), bytes.as_bytes().to_vec());
        assert_ne!(first(&moved)?.currentness, before.currentness, "{path}");
    }
    files.insert("go.work".into(), b"go 1.22\nuse ./other\n".to_vec());
    assert_eq!(
        select(tmp.path(), &files, Workspace::RootFile, LIMITS),
        Err(SelectionError::Workspace)
    );
    let off = select(tmp.path(), &files, Workspace::Off, LIMITS).map_err(|e| format!("{e:?}"))?;
    assert_eq!(off.gowork, std::ffi::OsStr::new("off"));
    assert_ne!(off.currentness, before.currentness);
    Ok(())
}

#[test]
fn workspace_refuses_escape_duplicate_missing_or_redirected_members() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    for line in [
        "use ../outside",
        "use ./m/../other",
        "use ./m\nuse ./m",
        "use ./missing",
        "use (\n./m",
        "use ./m\nreplace example.test/m => ../outside",
        "use ./m//../outside",
    ] {
        let mut files = layout();
        files.insert("go.work".into(), format!("go 1.22\n{line}\n").into_bytes());
        assert_eq!(
            select(tmp.path(), &files, Workspace::RootFile, LIMITS),
            Err(SelectionError::Workspace),
            "{line}"
        );
    }
    let mut files = layout();
    files.insert(
        "other/go.mod".into(),
        b"module example.test/other\nreplace example.test/else => ../outside\n".to_vec(),
    );
    assert_eq!(
        select(tmp.path(), &files, Workspace::RootFile, LIMITS),
        Err(SelectionError::Workspace)
    );
    let standalone = select(tmp.path(), &files, Workspace::Off, LIMITS)
        .map_err(|error| format!("standalone root with redirected workspace sibling: {error:?}"))?;
    assert_eq!(standalone.packages, [".", "./lib"]);
    files.insert(
        "m/go.mod".into(),
        b"module example.test/m\nreplace example.test/else => ../outside\n".to_vec(),
    );
    assert_eq!(
        select(tmp.path(), &files, Workspace::Off, LIMITS),
        Err(SelectionError::Module)
    );
    Ok(())
}

#[test]
fn literal_operands_preserve_siblings_and_account_for_caps() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut files = layout();
    for path in ["m/a...z/x.go", "m/named.go/x.go"] {
        files.insert(path.into(), b"package m\n".to_vec());
    }
    files.insert("m/skipped/skipped.go".into(), b"package m\n".to_vec());
    let pick = |limits| select(tmp.path(), &files, Workspace::Off, limits);
    let capped = pick(Limits {
        packages: 1,
        ..LIMITS
    })
    .map_err(|e| format!("{e:?}"))?;
    assert_eq!(capped.packages, ["."]);
    assert_eq!(capped.omitted_packages, 1);
    assert_eq!(
        capped.limited_directories,
        ["m/a...z", "m/bad", "m/named.go", "m/skipped"]
    );
    assert_eq!(
        pick(Limits {
            packages: 0,
            ..LIMITS
        }),
        Err(SelectionError::NoPackages {
            omitted_packages: 2,
            limited_directories: capped.limited_directories.clone()
        })
    );
    assert_eq!(
        pick(Limits {
            entries: 1,
            ..LIMITS
        }),
        Err(SelectionError::DiscoveryLimit)
    );
    assert_eq!(
        pick(Limits { bytes: 8, ..LIMITS }),
        Err(SelectionError::DiscoveryLimit)
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn live_worktree_matches_snapshot_and_refuses_linked_inputs() -> Result<(), String> {
    use super::select_worktree;
    use std::{fs, os::unix::fs::symlink};
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let files = layout();
    fs::write(tmp.path().join("go.work"), "go 1.22\nuse ../outside").map_err(|e| e.to_string())?;
    let root = tmp.path().join("subject");
    for (name, bytes) in files.iter().rev() {
        let p = root.join(name);
        fs::create_dir_all(p.parent().ok_or("missing parent")?).map_err(|e| e.to_string())?;
        fs::write(p, bytes).map_err(|e| e.to_string())?;
    }
    let pick = |limits| {
        select_worktree(
            &root,
            "m/go.mod",
            Workspace::RootFile,
            limits,
            &FixturePolicy,
        )
    };
    let got = pick(LIMITS).map_err(|e| format!("{e:?}"))?;
    assert_eq!(
        got,
        select(
            &root.canonicalize().map_err(|e| e.to_string())?,
            &files,
            Workspace::RootFile,
            LIMITS
        )
        .map_err(|e| format!("{e:?}"))?
    );
    assert_eq!(
        pick(Limits {
            entries: 2,
            ..LIMITS
        }),
        Err(SelectionError::DiscoveryLimit)
    );
    fs::remove_file(root.join("go.work")).map_err(|e| e.to_string())?;
    symlink(tmp.path().join("go.work"), root.join("go.work")).map_err(|e| e.to_string())?;
    assert_eq!(pick(LIMITS), Err(SelectionError::Unavailable));
    Ok(())
}

#[test]
fn workspace_go_version_must_cover_every_member() -> Result<(), String> {
    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
    // Outcomes match `go list` under go1.27.5 with the same two `go` lines.
    for (work, member, admitted) in [
        ("1.22", "1.23", false),
        ("1.23", "1.23", true),
        ("1.24", "1.23", true),
        // Go enforces the rule only for members at 1.21 or later.
        ("1.18", "1.20", true),
        ("1.9", "1.10", true),
        ("1.20", "1.21", false),
        ("1.21", "1.22", false),
        ("1.22", "1.22.0", false),
        ("1.22.0", "1.22", true),
        ("1.22", "1.22.1", false),
        ("1.21", "1.21.0", false),
        ("1.20", "1.20.0", true),
        ("1.20.0", "1.20", true),
    ] {
        // The newest requirement comes from a sibling of the selected module,
        // and `go` may follow `use`.
        for (path, work_text) in [
            (
                "other/go.mod",
                format!("go {work}\nuse (\n ./m\n ./other\n)\n"),
            ),
            ("m/go.mod", format!("use ./other\nuse ./m\ngo {work}\n")),
        ] {
            let mut files = layout();
            files.insert("m/go.mod".into(), b"module example.test/m\n".to_vec());
            files.insert("go.work".into(), work_text.into_bytes());
            let module = if path == "m/go.mod" { "m" } else { "other" };
            files.insert(
                path.into(),
                format!("module example.test/{module}\ngo {member}\n").into_bytes(),
            );
            let picked = select(tmp.path(), &files, Workspace::RootFile, LIMITS);
            assert_eq!(
                picked.as_ref().err(),
                (!admitted).then_some(&SelectionError::Workspace),
                "go.work {work}, {path} {member}: {picked:?}"
            );
            // Standalone selection does not consult go.work.
            assert_eq!(
                select(tmp.path(), &files, Workspace::Off, LIMITS).err(),
                None,
                "standalone selection of {path} must not consult go.work {work}"
            );
        }
    }
    Ok(())
}
