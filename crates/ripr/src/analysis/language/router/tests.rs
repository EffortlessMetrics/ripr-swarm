use super::*;

#[test]
fn unanalyzed_source_language_names_code_no_adapter_reads() {
    let cases = [
        ("pkg/calc.go", Some("Go")),
        ("src/main/java/ex/Calc.java", Some("Java")),
        ("calc.c", Some("C")),
        ("include/calc.h", Some("C")),
        ("src/calc.cpp", Some("C++")),
        ("scripts/build.sh", Some("Shell")),
        ("legacy/B.C", Some("C")),
        ("src/Main.JAVA", Some("Java")),
        ("web/App.vue", Some("Vue")),
        // Routed sources belong to an adapter, not to this list.
        ("src/lib.rs", None),
        ("web/app.ts", None),
        ("calc.py", None),
        ("lib/My/App.pm", None),
        // Documentation, configuration and data are not source.
        ("README.md", None),
        ("go.mod", None),
        ("pom.xml", None),
        ("Makefile", None),
        ("Cargo.toml", None),
        ("data.json", None),
    ];
    for (path, expected) in cases {
        assert_eq!(
            unanalyzed_source_language(Path::new(path)),
            expected,
            "{path}"
        );
    }
}

#[test]
fn script_languages_are_the_shell_and_powershell_entries() {
    for language in ["Shell", "PowerShell"] {
        assert!(is_script_language(language), "{language}");
    }
    for language in ["Go", "Java", "C", "C++", "Ruby", "Vue"] {
        assert!(!is_script_language(language), "{language}");
    }
    // Every script language names a real table entry.
    for language in SCRIPT_LANGUAGES {
        assert!(
            UNANALYZED_SOURCE_LANGUAGES
                .iter()
                .any(|(_, name)| name == language),
            "{language}"
        );
    }
}

#[test]
fn route_rust_and_preview_languages_by_extension() {
    let cases = [
        ("src/lib.rs", LanguageId::Rust),
        ("web/app.ts", LanguageId::TypeScript),
        ("web/app.tsx", LanguageId::TypeScript),
        ("web/app.js", LanguageId::TypeScript),
        ("web/app.jsx", LanguageId::TypeScript),
        ("web/app.mts", LanguageId::TypeScript),
        ("web/app.cts", LanguageId::TypeScript),
        ("web/app.mjs", LanguageId::TypeScript),
        ("web/app.cjs", LanguageId::TypeScript),
        // `.d.ts` declarations keep routing via "ts" (`Path::extension`
        // of `foo.d.ts` is "ts") and must remain accepted.
        ("web/app.d.ts", LanguageId::TypeScript),
        ("tests/test_retry.py", LanguageId::Python),
    ];

    for (path, expected) in cases {
        assert_eq!(route(Path::new(path)), Some(expected));
    }
}

#[test]
fn route_perl_extensions_regardless_of_adapter_availability() {
    assert_eq!(route(Path::new("lib/My/App.pm")), Some(LanguageId::Perl));
    assert_eq!(route(Path::new("script/run.pl")), Some(LanguageId::Perl));
    assert_eq!(route(Path::new("t/app.t")), Some(LanguageId::Perl));
    assert_eq!(route(Path::new("app.psgi")), Some(LanguageId::Perl));
}

#[test]
fn route_ignores_unknown_or_extensionless_paths() {
    assert_eq!(route(Path::new("README.md")), None);
    assert_eq!(route(Path::new("Makefile")), None);
}

#[test]
fn go_selection_is_case_sensitive_and_does_not_grant_stable_routing() {
    for (path, accepted, unsupported) in [
        ("pkg/file.go", true, Some("Go")),
        ("pkg/file.GO", false, Some("Go")),
        ("pkg/file.Go", false, Some("Go")),
        ("pkg/file.go.txt", false, None),
    ] {
        let path = Path::new(path);
        assert_eq!(is_go_source_path(path), accepted);
        assert_eq!(unanalyzed_source_language(path), unsupported);
        assert_eq!(route(path), None);
    }
}
