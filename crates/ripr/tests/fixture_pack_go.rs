//! Fixture admission controls for RIPR-SPEC-0414. The current CLI goldens run
//! separately through `cargo xtask fixtures <name>`. The workspace replay
//! through the crate-internal package selector is an owner-local unit test
//! (`analysis::go_package::selection::fixture_tests`).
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

    let config = root.join("ripr.toml");
    for field in ["contexts", "invalid_contexts"] {
        let cases = manifest[field]
            .as_array()
            .ok_or("missing context subjects")?;
        assert!(!cases.is_empty());
        for case in cases {
            let input = serde_json::json!({
                "goos": case["goos"], "goarch": case["goarch"], "tags": case["tags"]
            });
            let settings = serde_json::json!({ "languages": { "go": { "contexts": [input] } } });
            fs::write(&config, toml::to_string(&settings)?)?;
            let (output, refusal) = run()?;
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(refusal["error"]["code"], "config_invalid");
            let detail = std::str::from_utf8(&output.stderr)?;
            assert!(detail.contains("unknown field `go`"), "{detail}");
        }
    }
    Ok(())
}
