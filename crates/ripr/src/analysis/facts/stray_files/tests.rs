#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

#[test]
fn stray_shape_excludes_target_directories_and_root_files() {
    assert!(is_stray_shape(Path::new(
        "benchmarks/haystacks/code/rust-library.rs"
    )));
    assert!(is_stray_shape(Path::new("scripts/tool.rs")));
    for kept in [
        "src/lib.rs",
        "src/deep/mod.rs",
        "tests/it.rs",
        "benches/b.rs",
        "examples/e/main.rs",
        "build.rs",
        "benchmarks/readme.md",
    ] {
        assert!(!is_stray_shape(Path::new(kept)), "{kept}");
    }
}

#[test]
fn referenced_names_match_inside_any_literal_or_path() {
    let candidates: BTreeSet<String> = ["x.rs", "my hay.rs", "a(1).rs", "it's.rs", "bench-main.rs"]
        .map(String::from)
        .into();
    let mut names = BTreeSet::new();
    collect_referenced_file_names(
        &"#[path = \"../benchmarks/x.rs\"] mod a; \
              #[path = \"../my hay.rs\"] mod b; #[path=\"a(1).rs\"] mod c; \
              #[path = \"it's.rs\"] mod d; [[bench]]\npath = \"z/Bench-Main.rs\""
            .to_ascii_lowercase(),
        &candidates,
        &mut names,
    );
    assert_eq!(names.len(), candidates.len(), "{names:?}");
}

#[test]
fn escaped_path_operands_are_doubt() {
    for doubt in [
        "#[path = \"\\u{72}ust.rs\"] mod m;",
        "path = \"benchmarks\\hay.rs\"",
        "#[path = \"../rust-\\\n  library.rs\"] mod m;",
        "#[path = \"../rust-library\\x2ers\"] mod m;",
        "#[path = \"../rust-library\\u{2e}rs\"] mod m;",
        "include!(\"gen\\x2ers\");",
    ] {
        assert!(spells_a_path_with_escapes(doubt), "{doubt}");
    }
    assert!(!spells_a_path_with_escapes(
        "#[path = \"../hay.rs\"] mod m; // \\n"
    ));
    assert!(!spells_a_path_with_escapes(
        "let s = \"a\\n\";\nmod m; // x.rs"
    ));
}

#[test]
fn declared_modules_ignore_longer_identifiers() {
    let mut modules = BTreeSet::new();
    collect_declared_modules(
        "mod real;\nfn submod x() {}\npub mod other {}\n",
        &mut modules,
    );
    assert!(modules.contains("real"));
    assert!(modules.contains("other"));
    assert!(!modules.contains("x"));
}

#[test]
fn module_tokens_survive_newlines_and_comments() {
    let mut modules = BTreeSet::new();
    collect_declared_modules("mod\nnl;\nmod/*c*/cm;\nmodule x;\n", &mut modules);
    assert!(modules.contains("nl"), "{modules:?}");
    assert!(modules.contains("cm"), "{modules:?}");
    assert!(!modules.contains("ule"));
    collect_declared_modules("mod /* /* */ */ nested;\nmod r#raw;\n", &mut modules);
    assert!(modules.contains("nested"), "{modules:?}");
    assert!(modules.contains("raw"), "{modules:?}");
}

#[test]
fn metavariable_module_operands_survive_trivia() {
    for source in [
        "m!{ ($n:ident) => { mod $n; } }",
        "m!{ ($n:ident) => { mod\n$n; } }",
        "m!{ ($n:ident) => { mod/*c*/$n; } }",
        "m!{ ($n:ident) => { include!\n($n); } }",
    ] {
        assert!(may_build_mount_operands(source), "{source}");
    }
    for source in [
        "m!{ ($n:ident) => { mod /* /* */ */ $n; } }",
        "const A: &str = \"/*\";\nm!{ ($n:ident) => { mod $n; } }",
        "include!(concat!(\"hay\", \".rs\"));",
        "include!(env!(\"X\"));",
    ] {
        assert!(may_build_mount_operands(source), "{source}");
    }
    assert!(!may_build_mount_operands("mod plain;\n// mod\nfn f() {}"));
    assert!(!may_build_mount_operands("include!(\"gen.rs\");"));
}

#[test]
fn a_module_file_is_spelled_beside_it_or_by_its_file_name() {
    for (source, stem, beside) in [
        ("load!(case);", "case", true),
        ("load!(r#case);", "case", true),
        ("t.compile_fail(\"ui/crate.rs\")", "crate", false),
        ("load!(\"ui/my-case\")", "my-case", false),
        ("load!(\"case.rs\")", "case", false),
    ] {
        assert!(spells_a_module_file(source, stem, beside), "{source}");
    }
    for (source, stem, beside) in [
        ("use crate::showcase;", "crate", true),
        ("path.is_ident(\"crate\")", "crate", true),
        ("let cases = lower_case();", "case", true),
        ("#[ignore]\nfn slow() {}", "ignore", false),
        ("token == \"ignore\"", "ignore", false),
        ("// like `no-case.rs`", "case", false),
    ] {
        assert!(!spells_a_module_file(source, stem, beside), "{source}");
    }
    let directory = Some(Path::new("a/tests/ui"));
    for (path, source) in [
        ("a/tests/ui/mod.rs", ""),
        ("a/tests/ui.rs", ""),
        ("a/tests/all.rs", "mod ui { load!(case); }"),
    ] {
        assert!(may_declare_modules_in(Path::new(path), source, directory));
    }
    let elsewhere = Path::new("a/src/lib.rs");
    for source in ["load!(case);", "fn build() { require(guide); }"] {
        assert!(!may_declare_modules_in(elsewhere, source, directory));
    }
}
