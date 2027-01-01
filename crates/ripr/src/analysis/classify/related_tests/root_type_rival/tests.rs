use super::root_declares_rival_type;
use crate::analysis::syntax::parse_clean_source_file;

fn rival(source: &str) -> Result<bool, String> {
    let parse = parse_clean_source_file(source).ok_or("the source does not parse")?;
    Ok(root_declares_rival_type(&parse.tree(), "Wrap"))
}

#[test]
fn a_root_type_of_the_owners_name_is_a_rival() -> Result<(), String> {
    for source in [
        "pub struct Wrap(pub u32);\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n",
        "struct Wrap { n: u32 }\n",
        "enum Wrap { A }\n",
        "union Wrap { a: u32 }\n",
        "struct r#Wrap(u32);\n",
        // Another name's import does not speak for `Wrap`.
        "struct Wrap(u32);\nmod tests {\n    use crate::a::Other;\n}\n",
    ] {
        assert!(rival(source)?, "{source}");
    }
    Ok(())
}

#[test]
fn a_file_without_its_own_root_type_has_no_rival() -> Result<(), String> {
    for source in [
        "pub use crate::a::*;\n",
        "struct Wrapper(u32);\n",
        // Declared in a nested module or a function, not at the root.
        "mod inner {\n    pub struct Wrap(pub u32);\n}\n",
        "fn f() {\n    struct Wrap(u32);\n}\n",
        // A type alias or a function of the name is not a declared type.
        "type Wrap = u32;\n",
        "fn Wrap() {}\n",
        // A nested module imports the name, plainly or renamed.
        "struct Wrap(u32);\nmod tests {\n    use crate::a::Wrap;\n}\n",
        "struct Wrap(u32);\nmod tests {\n    use crate::a::{Other, Thing as Wrap};\n}\n",
    ] {
        assert!(!rival(source)?, "{source}");
    }
    Ok(())
}
