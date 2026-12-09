#[test]
fn selectors_bind_only_in_the_observed_package_and_lexical_scope() -> Result<(), String> {
    use super::super::bindings::{Origin, SCHEMA_VERSION, State};
    use std::collections::BTreeMap;
    use std::path::Path;

    // The same member F belongs to two different imported packages and to a
    // local receiver. The unqualified F is declared by a sibling source file.
    let source = "package main\nimport p \"example.org/main/dep\"\nimport q \"example.org/main/other\"\ntype R struct{}\nfunc (R) F(){}\nfunc Use(i interface{ F() }){p.F(); q.F(); F(); {p:=R{}; p.F()}; i.F(); v:=i.F; v()}\n";
    let peer = "package main\nfunc F(){}\n";
    let mut files = BTreeMap::from([
        ("go.mod".to_owned(), b"module example.org/main\n".to_vec()),
        ("main.go".to_owned(), source.as_bytes().to_vec()),
        ("peer.go".to_owned(), peer.as_bytes().to_vec()),
        (
            "dep/f.go".to_owned(),
            b"package first\nfunc F(){}\n".to_vec(),
        ),
        (
            "other/f.go".to_owned(),
            b"package second\nfunc F(){}\n".to_vec(),
        ),
    ]);
    let inspect = |files: &BTreeMap<String, Vec<u8>>| -> Result<super::FileBindings, String> {
        super::inspect_snapshot(files, None)
            .map_err(|e| format!("{e:?}"))?
            .remove(Path::new("main.go"))
            .and_then(|file| file.bindings.and_then(Result::ok))
            .ok_or_else(|| "missing current file binding facts".to_owned())
    };
    let before = inspect(&files)?;
    assert_eq!(before.schema_version, SCHEMA_VERSION);
    let rows = before
        .rows
        .iter()
        .map(|row| (&source[row.expression.clone()], row.state))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            ("p.F()", State::PackageSelector),
            ("q.F()", State::PackageSelector),
            ("F()", State::SamePackageFunction),
            ("p.F()", State::LocalReceiver),
            ("i.F()", State::DynamicReceiver),
            ("i.F", State::SelectorValue),
            ("v()", State::FunctionOrMethodValue),
        ]
    );
    for (index, path) in [(0, "example.org/main/dep"), (1, "example.org/main/other")] {
        let row = &before.rows[index];
        assert_eq!(row.member.as_ref().map(|r| &source[r.clone()]), Some("F"));
        assert!(
            matches!(&row.origin, Some(Origin::Import {path: target, declaration}) if target == path && source[declaration.clone()].contains(path))
        );
    }
    assert!(
        matches!(&before.rows[2].origin, Some(Origin::Declaration {file: Some(path), span, ..}) if path == "peer.go" && &peer[span.clone()] == "F")
    );
    assert!(
        matches!(&before.rows[3].origin, Some(Origin::Declaration {file: None, span, ..}) if span.start == source.find("p:=R").ok_or("shadow declaration")?)
    );
    files.insert(
        "go.mod".to_owned(),
        b"module example.org/main\nrequire example.org/main/dep v0.1.0\n".to_vec(),
    );
    let ambiguous = inspect(&files)?;
    assert_ne!(before.project_revision, ambiguous.project_revision);
    assert_eq!(before.source_digest, ambiguous.source_digest);
    assert_eq!(ambiguous.rows[0].state, State::Unresolved);
    assert!(ambiguous.rows[0].origin.is_none());
    Ok(())
}

#[test]
fn target_context_selects_the_sibling_declaration_and_bounds_file_rows() -> Result<(), String> {
    use super::super::{bindings::Origin, parser};
    use std::{collections::BTreeMap, path::Path};
    let files = BTreeMap::from([
        ("go.mod".to_string(), b"module example.org/p\n".to_vec()),
        ("use.go".into(), b"package p\nfunc Use(){F()}\n".to_vec()),
        ("f_linux.go".into(), b"package p\nfunc F(){}\n".to_vec()),
        ("f_windows.go".into(), b"package p\nfunc F(){}\n".to_vec()),
        (
            "many.go".into(),
            format!(
                "package p\nfunc Many(){{ {} }}\n",
                "F();".repeat(parser::MAX_REGIONS + 1)
            )
            .into_bytes(),
        ),
    ]);
    let read = |goos: &str| -> Result<String, String> {
        let context = crate::config::GoBuildContext {
            goos: goos.into(),
            goarch: "amd64".into(),
            tags: Default::default(),
        };
        let facts =
            super::inspect_snapshot(&files, Some(&context)).map_err(|e| format!("{e:?}"))?;
        let file = &facts[Path::new("use.go")];
        assert_eq!(
            file.role.disposition(),
            super::role::FileDisposition::Selected
        );
        let Some(Ok(bound)) = &file.bindings else {
            return Err(format!("failed to bind {goos}"));
        };
        assert!(
            matches!(&bound.rows[0].origin, Some(Origin::Declaration{file:Some(path),..}) if path == &format!("f_{goos}.go"))
        );
        assert!(matches!(
            &facts[Path::new("many.go")].bindings,
            Some(Err(parser::Limit::Regions))
        ));
        Ok(bound.project_revision.clone())
    };
    assert_ne!(read("linux")?, read("windows")?);
    Ok(())
}
