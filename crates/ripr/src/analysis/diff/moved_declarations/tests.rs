use super::MovedDeclarations;
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// The names moved when `old` becomes `new`, both given whole.
fn moved(path: &str, old: &str, new: &str) -> MovedDeclarations {
    let new_count = new.lines().count();
    let removed_lines = old
        .lines()
        .enumerate()
        .map(|(at, text)| ChangedLine {
            line: at + 1,
            new_side_line: 1,
            text: text.to_string(),
        })
        .collect();
    let added_lines = new
        .lines()
        .enumerate()
        .map(|(at, text)| ChangedLine {
            line: at + 1,
            new_side_line: at + 1,
            text: text.to_string(),
        })
        .collect();
    assert!(new_count > 0);
    let file = ChangedFile {
        path: path.into(),
        added_lines,
        removed_lines,
    };
    MovedDeclarations::read([&file], |_| Some(new.to_string()))
}

#[test]
fn a_changed_declaration_moves_and_an_added_one_does_not() {
    let both = moved(
        "src/lib.rs",
        "const WANT: bool = false;\npub fn same() -> u8 { 1 }\npub fn want() -> u8 { 1 }\n",
        "const WANT: bool = true;\n// moved\npub fn same() -> u8 {\n    1\n}\npub fn want() -> u8 { 2 }\npub const NEW: u8 = 1;\n",
    );
    assert!(both.item("WANT"));
    assert!(both.item("want"));
    assert!(!both.item("same"));
    assert!(!both.item("NEW"));
}

#[test]
fn associated_items_aliases_and_trait_impls_move_by_type() {
    let old = "impl Quota { pub const E: u8 = 1; }\nimpl A for Quota {}\ntype X = A;\ntrait T { const D: u8 = 1; }\n";
    let new = "impl Quota { pub const E: u8 = 2; }\nimpl A for Quota {}\ntype X = B;\ntrait T { const D: u8 = 2; }\n";
    let both = moved("src/lib.rs", old, new);
    assert!(both.associated("Quota", "E"));
    assert!(!both.associated("Other", "E"));
    assert!(both.associated("Other", "D"));
    assert!(both.associated("X", "ANY"));
    let swapped = moved(
        "src/lib.rs",
        "impl A for Quota {}\n",
        "impl B for Quota {}\n",
    );
    assert!(swapped.associated("Quota", "ANY"));
    let gained = moved(
        "src/lib.rs",
        "impl A for Quota {}\n",
        "impl A for Quota {}\nimpl B for Quota {}\n",
    );
    assert!(!gained.associated("Quota", "ANY"));
}

#[test]
fn a_reexport_moves_with_its_path() {
    let direct = moved("src/lib.rs", "pub use a::E;\n", "pub use b::E;\n");
    assert!(direct.item("E"));
    let behind = moved(
        "src/lib.rs",
        "use a as src;\npub use src::E;\n",
        "use b as src;\npub use src::E;\n",
    );
    assert!(behind.item("E"));
    let type_module = moved("src/lib.rs", "pub use a::Size;\n", "pub use b::Size;\n");
    assert!(!type_module.item("Size"));
    let private = moved("src/lib.rs", "use a::E;\n", "use b::E;\n");
    assert!(private.is_empty());
}

#[test]
fn a_constant_a_macro_writes_moves_with_the_macro() {
    let both = moved(
        "src/lib.rs",
        "macro_rules! k { () => { pub const E: u8 = 1; } }\n",
        "macro_rules! k { () => { pub const E: u8 = 2; } }\n",
    );
    assert!(both.item("E"));
    assert!(both.macro_rules("k"));
}

#[test]
fn tests_name_nothing() {
    let (old, new) = ("const WANT: u8 = 1;\n", "const WANT: u8 = 2;\n");
    assert!(moved("tests/t.rs", old, new).is_empty());
    let inline = |text: &str| format!("#[cfg(test)]\nmod tests {{\n    {text}}}\n");
    assert!(moved("src/lib.rs", &inline(old), &inline(new)).is_empty());
}
