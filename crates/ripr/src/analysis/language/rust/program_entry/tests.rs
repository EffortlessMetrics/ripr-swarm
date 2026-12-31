use super::is_program_entry;
use std::path::Path;

#[test]
fn only_the_crate_level_main_of_a_binary_is_the_program_entry() {
    for (owner, path, expected) in [
        ("src/main.rs::main", "src/main.rs", true),
        ("crates/a/src/main.rs::main", "crates/a/src/main.rs", true),
        ("src/bin/tool.rs::main", "src/bin/tool.rs", true),
        ("src/bin/tool/main.rs::main", "src/bin/tool/main.rs", true),
        ("src/main.rs::run", "src/main.rs", false),
        ("src/main.rs::App::main", "src/main.rs", false),
        ("src/lib.rs::main", "src/lib.rs", false),
        (
            "src/bin/tool/parse.rs::main",
            "src/bin/tool/parse.rs",
            false,
        ),
    ] {
        assert_eq!(
            is_program_entry(owner, Path::new(path)),
            expected,
            "{owner}"
        );
    }
}
