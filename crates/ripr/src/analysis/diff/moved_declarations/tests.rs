#![cfg(not(ripr_lib_test_skip = "analysis::diff"))]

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
    assert!(!swapped.associated("Quota", "ANY"));
    let swapped_from = moved(
        "src/lib.rs",
        "impl From<u8> for Quota {}\n",
        "impl From<u16> for Quota {}\n",
    );
    assert!(!swapped_from.associated("Quota", "ANY"));
    let swapped_eq = moved(
        "src/lib.rs",
        "impl PartialEq for Quota { fn eq(&self, other: &Self) -> bool { true } }\n",
        "impl PartialEq for Quota { fn eq(&self, other: &Self) -> bool { false } }\n",
    );
    assert!(swapped_eq.associated("Quota", "ANY"));
    let qualified_partial_eq = moved(
        "src/lib.rs",
        "impl PartialEq for Error { fn eq(&self, other: &Self) -> bool { true } }\n",
        "impl std::cmp::PartialEq for Error { fn eq(&self, other: &Self) -> bool { false } }\n",
    );
    assert!(qualified_partial_eq.associated("Error", "ANY"));
    let from_debug_info = moved(
        "src/lib.rs",
        "struct DebugInfo;\nimpl From<DebugInfo> for Quota {}\n",
        "struct DebugInfo;\nimpl From<EqKey> for Quota {}\n",
    );
    assert!(!from_debug_info.associated("Quota", "ANY"));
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

/// A file that only adds, or only removes, lines `at` of `text`.
fn one_sided(text: &str, at: &[usize], adds: bool) -> MovedDeclarations {
    let changed: Vec<ChangedLine> = text
        .lines()
        .enumerate()
        .filter(|(line, _)| at.contains(&(line + 1)))
        .map(|(line, text)| ChangedLine {
            line: line + 1,
            new_side_line: line + 1,
            text: text.to_string(),
        })
        .collect();
    let rest: String = text
        .lines()
        .enumerate()
        .filter(|(line, _)| !at.contains(&(line + 1)))
        .map(|(_, text)| format!("{text}\n"))
        .collect();
    let (added_lines, removed_lines, new) = if adds {
        (changed, Vec::new(), text.to_string())
    } else {
        (Vec::new(), changed, rest)
    };
    let file = ChangedFile {
        path: "src/lib.rs".into(),
        added_lines,
        removed_lines,
    };
    MovedDeclarations::read([&file], |_| Some(new.clone()))
}

#[test]
fn a_line_inserted_into_or_taken_from_a_declaration_moves_it() {
    let text = "pub fn want() -> usize {\n    let mut n = 1;\n    n += 1;\n    n\n}\npub const NEW: u8 = 1;\n";
    for adds in [true, false] {
        let found = one_sided(text, &[3], adds);
        assert!(found.item("want"), "adds {adds}");
        assert!(!found.item("NEW"), "adds {adds}");
        // A declaration on one side only is an addition or a removal.
        assert!(one_sided(text, &[6], adds).is_empty(), "adds {adds}");
        assert!(
            one_sided(text, &[1, 2, 3, 4, 5, 6], adds).is_empty(),
            "adds {adds}"
        );
    }
}

#[test]
fn many_changed_files_are_read_off_the_calling_thread() {
    let files: Vec<ChangedFile> = (0..8)
        .map(|n| ChangedFile {
            path: format!("src/m{n}.rs").into(),
            added_lines: vec![ChangedLine {
                line: 1,
                new_side_line: 1,
                text: format!("pub const WANT{n}: u8 = 2;"),
            }],
            removed_lines: vec![ChangedLine {
                line: 1,
                new_side_line: 1,
                text: format!("pub const WANT{n}: u8 = 1;"),
            }],
        })
        .collect();
    let caller = std::thread::current().id();
    let on_caller = std::sync::atomic::AtomicUsize::new(0);
    let read = MovedDeclarations::read(&files, |path| {
        if std::thread::current().id() == caller {
            on_caller.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let n = path
            .file_stem()?
            .to_str()?
            .trim_start_matches('m')
            .to_string();
        Some(format!("pub const WANT{n}: u8 = 2;\n"))
    });
    for n in 0..8 {
        assert!(read.item(&format!("WANT{n}")), "WANT{n}");
    }
    assert_eq!(on_caller.into_inner(), 0);
}
