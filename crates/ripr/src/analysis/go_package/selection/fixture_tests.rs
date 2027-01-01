#![cfg(not(ripr_lib_test_skip = "analysis::go_package"))]
//! #6370. Replays the owned workspace fixture pair through the package selector.
use super::{Limits, SelectionError, SourceAdmission, SourcePolicy, Workspace, select_snapshot};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    path::{Path, PathBuf},
};

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;
type Files = BTreeMap<String, Vec<u8>>;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(format!("go_{name}"))
}

fn snapshot(root: &Path, dir: &Path, files: &mut Files) -> Result {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            snapshot(root, &path, files)?;
        } else {
            let key = path
                .strip_prefix(root)?
                .to_str()
                .ok_or("fixture path")?
                .replace('\\', "/");
            files.insert(key, fs::read(path)?);
        }
    }
    Ok(())
}

fn load(name: &str) -> Result<(Files, Value)> {
    let subject = fixture(name);
    let root = subject.join("input");
    let mut files = Files::new();
    snapshot(&root, &root, &mut files)?;
    Ok((
        files,
        serde_json::from_slice(&fs::read(subject.join("admission.json"))?)?,
    ))
}

// These three import-free sources are identical. The fixed span supplies
// only a package clause; workspace membership comes from the real selector.
struct WorkspaceHeaders;
impl SourcePolicy for WorkspaceHeaders {
    fn generation(&self) -> &str {
        "6370.fixed-calc-clause.v1"
    }
    fn header(&self, _: &str, bytes: &[u8]) -> SourceAdmission {
        assert_eq!(bytes, b"package calc\n");
        SourceAdmission::Parsed(Some(8..12))
    }
    fn selected(&self, _: &str, _: &[u8], ordinary: Option<&str>) -> bool {
        ordinary == Some("calc")
    }
}

#[test]
fn one_workspace_use_controls_only_the_nested_module() -> Result {
    let (member, yes) = load("workspace_member")?;
    let (nonmember, no) = load("workspace_nonmember")?;
    let first = std::str::from_utf8(&member["go.work"])?;
    assert_eq!(first.matches("  ./app/nested\n").count(), 1);
    let reduced = first.replace("  ./app/nested\n", "").into_bytes();
    let mut only_use_removed = member.clone();
    only_use_removed.insert("go.work".into(), reduced);
    assert_eq!(only_use_removed, nonmember);
    let tmp = tempfile::tempdir()?;
    fs::write(tmp.path().join("go.work"), "go 1.22\nuse ./outside\n")?;
    let limits = Limits {
        entries: 64,
        bytes: 4096,
        packages: 8,
    };
    let mut digests = Vec::new();
    for (files, key, count) in [(&member, &yes, 2), (&nonmember, &no, 1)] {
        let mut previous = None;
        for dirname in ["root", "nested/relocated α"] {
            let root = tmp.path().join(dirname);
            for (path, bytes) in files {
                let dest = root.join(path);
                fs::create_dir_all(dest.parent().ok_or("missing fixture directory")?)?;
                fs::write(dest, bytes)?;
            }
            let select = |manifest| {
                let snapshot = select_snapshot(
                    &root,
                    files,
                    manifest,
                    Workspace::RootFile,
                    limits,
                    &WorkspaceHeaders,
                );
                #[cfg(unix)]
                {
                    use super::select_worktree;
                    let live = select_worktree(
                        &root,
                        manifest,
                        Workspace::RootFile,
                        limits,
                        &WorkspaceHeaders,
                    );
                    assert_eq!(live, snapshot);
                }
                snapshot
            };
            let outer = select("app/go.mod").map_err(|err| format!("{err:?}"))?;
            assert_eq!(outer.module, "example.test/calc");
            assert_eq!(outer.packages, [".", "./lib"]);
            assert_eq!(outer.workspace_members.len(), count);
            assert_eq!(outer.omitted_packages, 0);
            let nested = select("app/nested/go.mod");
            let mut paths = BTreeMap::from([
                ("app/main.go", [outer.module.as_str(), ".", "calc"]),
                ("app/lib/p.go", [outer.module.as_str(), "lib", "calc"]),
            ]);
            let mut omitted = BTreeMap::new();
            match &nested {
                Ok(selection) => {
                    assert_eq!(selection.packages, ["."]);
                    paths.insert("app/nested/p.go", [selection.module.as_str(), ".", "calc"]);
                }
                Err(SelectionError::Workspace) => {
                    omitted.insert("app/nested/p.go", "nonmember");
                }
                Err(err) => return Err(format!("{err:?}").into()),
            }
            assert_eq!(serde_json::to_value(paths)?, key["selected"]);
            assert_eq!(serde_json::to_value(omitted)?, key["omitted"]);
            if let Some(old) = previous.replace(outer.currentness.clone()) {
                assert_eq!(old, outer.currentness);
            }
        }
        digests.push(previous.ok_or("missing relocation run")?);
    }
    assert_ne!(digests[0], digests[1]);
    Ok(())
}
