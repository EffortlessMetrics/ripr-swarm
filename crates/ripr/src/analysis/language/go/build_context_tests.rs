use super::super::parser;
use super::*;
use std::collections::BTreeSet;

#[test]
fn files_use_explicit_context_and_parser_confirmed_constraints() -> Result<(), &'static str> {
    let context = GoBuildContext {
        goos: "android".into(),
        goarch: "amd64".into(),
        tags: BTreeSet::from(["fast".into()]),
    };
    let cfg = Some(&context);
    for (name, source, selected, expected) in [
        ("a_linux.gen.go", "package p", cfg, Ok(())),
        (
            "a_windows.gen.go",
            "package p",
            cfg,
            Err(BuildLimit::Excluded),
        ),
        ("a.gen_windows.go", "package p", None, Ok(())),
        ("linux.go", "package p", None, Ok(())),
        (
            "a.go",
            "/* license */\n// +build windows\n\npackage p",
            cfg,
            Err(BuildLimit::Misplaced),
        ),
        (
            "a.go",
            "// +build android\n\n/* license */\npackage p",
            cfg,
            Ok(()),
        ),
        (
            "p_linux.go",
            "//go:build !linux\n\npackage p",
            None,
            Err(BuildLimit::Expression(Error::Contradictory)),
        ),
        ("p_linux.go", "//go:build android\n\npackage p", cfg, Ok(())),
        (
            "a.go",
            "/*\n//go:build windows\n\n*/\npackage p",
            None,
            Ok(()),
        ),
        (
            "a.go",
            "//go:build linux && unix && fast\n\npackage p",
            cfg,
            Ok(()),
        ),
        (
            "a.go",
            "//go:build go1.27\n\npackage p",
            cfg,
            Err(BuildLimit::Unresolved),
        ),
        (
            "a.go",
            "//go:build linux\n// +build windows\n\npackage p",
            cfg,
            Err(BuildLimit::Expression(Error::Mismatch)),
        ),
        (
            "a.go",
            "//go:build linux\npackage p",
            cfg,
            Err(BuildLimit::Misplaced),
        ),
        (
            "a.go",
            "//go:build linux\n//go:build linux\n\npackage p",
            cfg,
            Err(BuildLimit::DuplicateModern),
        ),
        (
            "a.go",
            "package p\nimport (\n\talias \"C\"\n)",
            None,
            Err(BuildLimit::Unresolved),
        ),
        (
            "a.go",
            "package p\nimport \"C\"",
            cfg,
            Err(BuildLimit::Excluded),
        ),
    ] {
        let header = parser::file_header(source, &|| false)
            .map_err(|_| "parser failed")?
            .ok_or("missing package")?;
        assert_eq!(select(name, &header, selected), expected, "{name} {source}");
    }
    Ok(())
}
