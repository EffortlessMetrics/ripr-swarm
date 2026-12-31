#![cfg(not(ripr_lib_test_skip = "analysis::classify::call_identity"))]

use super::*;

fn moves(source: &str) -> Option<Vec<(String, PathBuf)>> {
    module_moves(Path::new("src/index.rs"), source).map(|moves| {
        moves
            .into_iter()
            .map(|ModuleMove { name, target }| (name, target))
            .collect()
    })
}

#[test]
fn a_plain_literal_names_the_file_beside_its_declaration() {
    assert_eq!(
        moves("mod a;\n#[cfg(test)]\n#[path = \"t/index_tests.rs\"]\nmod tests;\n"),
        Some(vec![(
            "tests".to_string(),
            PathBuf::from("src/t/index_tests.rs")
        )])
    );
}

/// One `mod` a platform, each with its own file.
#[test]
fn a_name_declared_once_a_platform_names_every_file() {
    let platform = |system: &str| {
        format!("#[cfg(target_os = \"{system}\")]\n#[path = \"os/{system}.rs\"]\nmod os;\n")
    };
    let named = |system: &str| {
        let target = Path::new("src/os").join(system).with_extension("rs");
        ("os".to_string(), target)
    };
    let both = [platform("linux"), platform("macos")].concat();
    assert_eq!(moves(&both), Some(vec![named("linux"), named("macos")]));
    // One of them at the default place is no choice between named files.
    assert_eq!(moves(&format!("{both}#[cfg(windows)]\nmod os;\n")), None);
}

#[test]
fn a_file_name_keeps_its_spaces_and_escapes() {
    for (literal, name) in [("a b.rs", "a b.rs"), (r"a\nb.rs", "a\nb.rs")] {
        assert_eq!(
            moves(&format!("#[path = \"{literal}\"]\nmod x;\n")),
            Some(vec![("x".to_string(), Path::new("src").join(name))])
        );
    }
}

#[test]
fn any_other_path_settles_nothing() {
    for source in [
        "#[path = \"../b.rs\"]\nmod a;\n",
        "#[path = \"/b.rs\"]\nmod a;\n",
        "#[path = \"t\\\\b.rs\"]\nmod a;\n",
        "#[cfg_attr(unix, path = \"b.rs\")]\nmod a;\n",
        "#[path = \"b.rs\"]\nmod a;\n#[cfg(unix)]\nmod a;\n",
        "#[path = \"b\"]\nmod a {\n    mod c;\n}\n",
        "mod outer {\n    #[path = \"b.rs\"]\n    mod a;\n}\n",
        "wrap! {\n    #[path = \"b.rs\"]\n    mod a;\n}\n",
    ] {
        assert_eq!(moves(source), None, "{source}");
    }
}

#[test]
fn an_inline_module_without_modules_loads_no_file() {
    for (source, loads) in [
        ("pub mod a {\n    fn f() { if x { } }\n}\nmod b;\n", false),
        ("mod b;\n", false),
        ("mod a;\n", true),
        ("mod a { mod c; }\n", true),
        ("mod a { fn f() {} }\nmod a;\n", true),
        ("mod a { fn f() {}\n", true),
        ("mod r#a;\n", true),
    ] {
        assert_eq!(super::may_load_module(source, "a"), loads, "{source}");
    }
}
