use super::{macro_generated_owner, macro_generated_owner_before};
use std::path::Path;

const SOURCE: &str = "macro_rules! def_add {\n    ($name:ident, $n:expr) => {\n        pub fn $name(x: u32) -> u32 {\n            x + $n\n        }\n    };\n}\n\ndef_add!(add_five, 2 + 3);\n";

#[test]
fn the_generated_owner_is_pinned_to_the_invocation_line() -> Result<(), String> {
    let owner = macro_generated_owner(Path::new("src/hostile.rs"), SOURCE, 9)
        .ok_or("the corpus generator should expand")?;
    assert_eq!(owner.macro_name, "def_add");
    assert_eq!(owner.function.name, "add_five");
    assert_eq!((owner.function.start_line, owner.function.end_line), (9, 9));
    assert_eq!(owner.function.file, Path::new("src/hostile.rs"));
    assert!(owner.function.body.contains("x + (2 + 3)"));
    assert!(owner.function.item.has_body);
    assert!(
        owner
            .function
            .returns
            .iter()
            .all(|returned| returned.line == 9)
    );
    assert!(
        owner
            .function
            .literals
            .iter()
            .all(|literal| literal.line == 9)
    );
    assert!(owner.function.calls.iter().all(|call| call.line == 9));
    Ok(())
}

#[test]
fn the_old_side_reads_the_before_text() {
    let owner = macro_generated_owner_before(
        Path::new("src/hostile.rs"),
        SOURCE,
        9,
        "def_add!(add_five, 5);",
    );
    assert_eq!(
        owner.map(|owner| owner.function.body.contains("x + 5")),
        Some(true)
    );
}

#[test]
fn a_line_that_is_not_an_expandable_invocation_has_no_generated_owner() {
    assert_eq!(
        macro_generated_owner(Path::new("src/hostile.rs"), SOURCE, 4),
        None
    );
    let exported = format!("#[macro_export]\n{SOURCE}");
    assert_eq!(
        macro_generated_owner(Path::new("src/hostile.rs"), &exported, 10),
        None
    );
}
