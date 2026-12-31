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

#[test]
fn any_other_path_settles_nothing() {
    for source in [
        "#[path = \"../b.rs\"]\nmod a;\n",
        "#[path = \"/b.rs\"]\nmod a;\n",
        "#[cfg_attr(unix, path = \"b.rs\")]\nmod a;\n",
        "#[path = \"b.rs\"]\nmod a;\n#[cfg(unix)]\nmod a;\n",
        "#[path = \"b\"]\nmod a {\n    mod c;\n}\n",
        "mod outer {\n    #[path = \"b.rs\"]\n    mod a;\n}\n",
        "wrap! {\n    #[path = \"b.rs\"]\n    mod a;\n}\n",
    ] {
        assert_eq!(moves(source), None, "{source}");
    }
}
