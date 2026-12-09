//! Fixture admission controls for RIPR-SPEC-0414. The current CLI goldens run
//! separately through `cargo xtask fixtures <name>`.
use ripr::analysis::go_package::selection::{
    Limits, SelectionError, SourceAdmission, SourcePolicy, Workspace, select_snapshot,
};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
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
                    use ripr::analysis::go_package::selection::select_worktree;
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

#[test]
fn every_go_source_has_an_admission_row_in_each_declared_context() -> Result {
    for name in [
        "workspace_member",
        "workspace_nonmember",
        "package_conflict",
        "moduleless",
        "source_roles",
        "redirected_import",
        "build_context",
    ] {
        let (files, manifest) = load(name)?;
        let actual: BTreeSet<_> = files
            .keys()
            .filter(|path| path.ends_with(".go"))
            .map(String::as_str)
            .collect();
        assert!(!actual.is_empty());
        let check = |lists: &[&Value]| -> Result {
            let mut declared = BTreeSet::new();
            for list in lists {
                if let Some(object) = list.as_object() {
                    for path in object.keys() {
                        assert!(
                            declared.insert(path.as_str()),
                            "{name}: {path} listed twice"
                        );
                    }
                } else {
                    for path in list.as_array().ok_or("expected an admission list")? {
                        assert!(
                            declared.insert(path.as_str().ok_or("expected a source path")?),
                            "{name}: duplicate {path}"
                        );
                    }
                }
            }
            assert_eq!(declared, actual, "{name}");
            Ok(())
        };
        if name == "build_context" {
            check(&[
                &manifest["no_context"]["selected"],
                &manifest["no_context"]["unresolved"],
            ])?;
            let contexts = manifest["contexts"].as_array().ok_or("missing contexts")?;
            assert_eq!(contexts.len(), 3);
            for context in contexts {
                check(&[&context["selected"], &context["omitted"]])?;
                let selected = context["selected"]
                    .as_array()
                    .ok_or("missing selected files")?;
                let active = |path: &str| selected.iter().any(|p| p.as_str() == Some(path));
                assert_ne!(active("fast_linux_amd64.go"), active("slow_windows.go"));
                assert_eq!(active("parity_legacy.go"), active("parity_modern.go"));
                assert_eq!(active("parity_modern.go"), active("fast_linux_amd64.go"));
            }
            for (file, tag) in [
                ("fast_linux_amd64.go", "fast"),
                ("slow_windows.go", "!fast"),
            ] {
                let src = std::str::from_utf8(&files[file])?;
                assert!(
                    src.starts_with(&format!(
                        "//go:build {tag}\n// +build {tag}\n\npackage calc\n"
                    )),
                    "{file}: lost build constraint"
                );
            }
        } else {
            check(&[&manifest["selected"], &manifest["omitted"]])?;
        }
    }
    Ok(())
}

#[test]
fn context_validation_subjects_reach_the_public_config_boundary() -> Result {
    let (files, manifest) = load("build_context")?;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir(root.join(".git"))?;
    for (path, bytes) in files {
        fs::write(root.join(path), bytes)?;
    }
    let run = || -> Result<(std::process::Output, Value)> {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_ripr"))
            .current_dir(root)
            .args(["check", "--root", ".", "--diff"])
            .arg(fixture("build_context").join("diff.patch"))
            .args(["--format", "json"])
            .output()?;
        let report = serde_json::from_slice(&output.stdout)?;
        Ok((output, report))
    };
    let (output, baseline) = run()?;
    assert!(output.status.success());
    assert_eq!(baseline["analysis_outcome"]["analysis_complete"], false);
    let limit = &baseline["analysis_outcome"]["outcome"]["limitations"][0];
    assert_eq!(limit["kind"], "language_scope_unsupported");
    assert_eq!(limit["affected_items"], 1);

    let run_context = |case: &Value| -> Result<(std::process::Output, Value)> {
        let input = serde_json::json!({
            "goos": case["goos"], "goarch": case["goarch"], "tags": case["tags"]
        });
        let settings = serde_json::json!({ "languages": { "go": { "contexts": [input] } } });
        fs::write(root.join("ripr.toml"), toml::to_string(&settings)?)?;
        run()
    };

    let contexts = manifest["contexts"].as_array().ok_or("missing contexts")?;
    assert_eq!(contexts.len(), 3);
    for context in contexts {
        let (output, report) = run_context(context)?;
        assert_eq!(output.status.code(), Some(0), "{report}");
        assert_eq!(report["analysis_outcome"]["analysis_complete"], false);
        assert_eq!(
            report["analysis_outcome"]["outcome"]["limitations"],
            baseline["analysis_outcome"]["outcome"]["limitations"],
        );
        assert_eq!(report["summary"]["findings"], 0);
    }

    let invalid = manifest["invalid_contexts"]
        .as_array()
        .ok_or("missing invalid contexts")?;
    let diagnostics = [
        "expected a quoted string",
        "unsupported goos/goarch target",
        "duplicate tag",
    ];
    assert_eq!(invalid.len(), diagnostics.len());
    for (case, expected) in invalid.iter().zip(diagnostics) {
        let (output, report) = run_context(case)?;
        assert_eq!(output.status.code(), Some(2), "{report}");
        assert_eq!(report["error"]["code"], "config_invalid");
        let detail = std::str::from_utf8(&output.stderr)?;
        assert!(detail.contains(expected), "{detail}");
    }
    Ok(())
}
