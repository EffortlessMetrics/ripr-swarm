use super::super::{
    bindings::{Origin, State},
    workspace,
};
use std::{collections::BTreeMap, path::Path};

const MODULE: &str = "module example.test/root\n\ngo 1.22\n";
const SUBJECT: &str = "package hello\nimport \"example.test/root/lib\"\nfunc Subject() { different.Value(); Sibling(); FromTest() }\n";

fn files() -> BTreeMap<String, Vec<u8>> {
    [
        ("go.mod", MODULE),
        ("subject.go", SUBJECT),
        ("sibling.go", "package hello\nfunc Sibling() {}\n"),
        ("sibling_test.go", "package hello\nfunc FromTest() {}\n"),
        ("lib/entry.go", "package different\nfunc Value() {}\n"),
    ]
    .into_iter()
    .map(|(file, source)| (file.to_owned(), source.as_bytes().to_vec()))
    .collect()
}

fn snapshot(files: &BTreeMap<String, Vec<u8>>) -> Result<workspace::FileBindings, String> {
    workspace::inspect_snapshot(files, None)
        .map_err(|err| format!("{err:?}"))?
        .remove(Path::new("subject.go"))
        .and_then(|file| file.bindings.and_then(Result::ok))
        .ok_or_else(|| "missing subject bindings".to_string())
}

#[test]
fn cross_file_names_and_package_alias_come_from_real_package_facts() -> Result<(), String> {
    let facts = snapshot(&files())?;
    let find = |written| {
        facts
            .rows
            .iter()
            .find(|row| SUBJECT.get(row.callee.clone()) == Some(written))
            .ok_or_else(|| format!("missing {written} in {:?}", facts.rows))
    };
    assert_eq!(find("different.Value")?.state, State::PackageSelector);
    let sibling = find("Sibling")?;
    assert_eq!(sibling.state, State::SamePackageFunction);
    assert!(
        matches!(&sibling.origin, Some(Origin::Declaration { file: Some(file), span, .. }) if file == "sibling.go" && "package hello\nfunc Sibling() {}\n".get(span.clone()) == Some("Sibling"))
    );
    assert_eq!(find("FromTest")?.state, State::Unresolved);
    Ok(())
}

#[test]
fn ambiguous_enclosing_names_cannot_bind_to_sibling_functions() -> Result<(), String> {
    for (import, sibling) in [
        ("import . \"example.test/root/lib\"\n", ""),
        ("import \"example.test/missing\"\n", ""),
        ("import Sibling \"example.test/root/lib\"\n", ""),
        ("", "func Sibling() {}\n"),
    ] {
        let mut files = files();
        let source = format!("package hello\n{import}func Subject() {{ Sibling() }}\n{sibling}");
        files.insert("subject.go".into(), source.as_bytes().to_vec());
        let facts = snapshot(&files)?;
        let row = facts
            .rows
            .iter()
            .find(|r| source.get(r.callee.clone()) == Some("Sibling"))
            .ok_or_else(|| format!("missing call in {source}"))?;
        assert_eq!(row.state, State::Unresolved, "{source}");
        assert_eq!(row.origin, None);
    }
    Ok(())
}

#[test]
fn opaque_module_and_package_inputs_withhold_local_import_identity() -> Result<(), String> {
    let ordinary = snapshot(&files())?;
    for (path, contents) in [
        ("go.work", "go 1.22\nuse .\n"),
        ("nested/go.mod", "module example.test/other\n"),
        (
            "go.mod",
            "module example.test/root\nrequire example.test/other v1.0.0\n",
        ),
        (
            "go.mod",
            "module example.test/root\nreplace example.test/other => ./nested\n",
        ),
        ("vendor/dep/value.go", "package dep\n"),
        ("lib/entry.go", "package main\nfunc main(){}\n"),
        (
            "lib/generated.go",
            "// Code generated for a test; DO NOT EDIT.\npackage different\n",
        ),
        ("lib/broken.go", "not a Go package\n"),
    ] {
        let mut files = files();
        files.insert(path.into(), contents.as_bytes().to_vec());
        let facts = snapshot(&files)?;
        assert_ne!(ordinary.project_revision, facts.project_revision, "{path}");
        let row = facts
            .rows
            .iter()
            .find(|r| SUBJECT.get(r.callee.clone()) == Some("different.Value"))
            .ok_or_else(|| format!("missing selector for {path}"))?;
        assert_eq!(row.state, State::Unresolved, "{path}");
    }
    Ok(())
}
