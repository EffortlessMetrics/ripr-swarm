#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

#[test]
fn a_poetry_path_dependency_is_installed_in_the_root_venv() {
    for (manifest, expected) in [
        (
            "[tool.poetry.dependencies]\ninv = {path = \"apps/inv\", develop = true}\n",
            true,
        ),
        (
            "[tool.poetry.dependencies]\ninv = {path = \"./apps/inv/\"}\n",
            true,
        ),
        (
            "[tool.poetry.dev-dependencies]\ninv = {path = \"apps/inv\"}\n",
            true,
        ),
        (
            "[tool.poetry.group.test.dependencies]\ninv = {path = \"apps/inv\"}\n",
            true,
        ),
        (
            "[tool.poetry.dependencies]\ninv = [{version = \"1\", python = \"<3.9\"}, {path = \"apps/inv\"}]\n",
            true,
        ),
        (
            "[tool.poetry.dependencies]\ninv = {path = \"apps/other\"}\n",
            false,
        ),
        (
            "[tool.poetry.dependencies]\ninv = {path = \"apps\"}\n",
            false,
        ),
        ("[tool.poetry.dependencies]\ninv = \"^1.0\"\n", false),
        (
            "[tool.poetry.dependencies]\ninv = {path = \"apps/inv\", optional = true}\n",
            false,
        ),
        (
            "[tool.poetry.group.x]\noptional = true\n[tool.poetry.group.x.dependencies]\ninv = {path = \"apps/inv\"}\n",
            false,
        ),
        ("[project]\nname = \"root\"\n", false),
    ] {
        let read = toml::from_str::<toml::Value>(manifest)
            .map(|document| is_poetry_path_dependency(&document, "apps/inv"));
        assert_eq!(read, Ok(expected), "{manifest}");
    }
}
