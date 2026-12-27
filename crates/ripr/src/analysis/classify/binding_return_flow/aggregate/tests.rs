use super::{name_redeclared, struct_declaration, test_reads_file_items};
use crate::analysis::classify::const_flow::expr::Ty;
use crate::analysis::diff::{ChangedFile, ChangedLine};

const PAIR: &str = "#[derive(Debug, PartialEq)]\npub struct Pair {\n    /// The high nibble.\n    pub high: u8,\n    low: bool,\n}\n";

fn declared(source: &str) -> Option<Vec<(String, Ty)>> {
    struct_declaration(source, "Pair", &ChangedFile::default())
}

#[test]
fn a_derived_plain_struct_is_read_field_by_field() {
    let u8_ty = Ty::Int { min: 0, max: 255 };
    assert_eq!(
        declared(PAIR),
        Some(vec![
            ("high".to_string(), u8_ty),
            ("low".to_string(), Ty::Bool)
        ])
    );
    assert_eq!(
        declared("#[derive(PartialEq)]\nstruct Pair { high: u8, name: &'static str }\n"),
        Some(vec![
            ("high".to_string(), u8_ty),
            ("name".to_string(), Ty::Str)
        ])
    );
}

#[test]
fn a_struct_whose_equality_is_not_plain_field_equality_is_not_read() {
    for (name, source) in [
        (
            "a hand-written PartialEq",
            "#[derive(Debug)]\npub struct Pair {\n    pub high: u8,\n}\n\nimpl PartialEq for Pair {\n    fn eq(&self, _: &Self) -> bool {\n        true\n    }\n}\n",
        ),
        (
            "a conditional derive",
            "#[cfg_attr(test, derive(PartialEq))]\npub struct Pair {\n    pub high: u8,\n}\n",
        ),
        (
            "a derive separated from the struct",
            "#[derive(PartialEq)]\n\npub struct Pair {\n    pub high: u8,\n}\n",
        ),
        (
            "an imported derive named PartialEq",
            "use other::PartialEq;\n\n#[derive(PartialEq)]\npub struct Pair {\n    pub high: u8,\n}\n",
        ),
        (
            "a generic struct",
            "#[derive(PartialEq)]\npub struct Pair<T> {\n    pub high: T,\n}\n",
        ),
        (
            "a tuple struct",
            "#[derive(PartialEq)]\npub struct Pair(u8, u8);\n",
        ),
        (
            "a field of another type",
            "#[derive(PartialEq)]\npub struct Pair {\n    pub high: f32,\n}\n",
        ),
        (
            "a field attribute",
            "#[derive(PartialEq)]\npub struct Pair {\n    #[cfg(test)]\n    pub high: u8,\n}\n",
        ),
        (
            "a second declaration in a module",
            "#[derive(PartialEq)]\npub struct Pair {\n    pub high: u8,\n}\n\nmod tests {\n    #[derive(PartialEq)]\n    struct Pair {\n        high: u8,\n    }\n}\n",
        ),
        (
            "a nested declaration only",
            "mod inner {\n    #[derive(PartialEq)]\n    pub struct Pair {\n        pub high: u8,\n    }\n}\n",
        ),
        (
            "an import of the same name",
            "use other::Pair;\n\n#[derive(PartialEq)]\npub struct Pair {\n    pub high: u8,\n}\n",
        ),
        (
            "a declaration only inside a comment",
            "// #[derive(PartialEq)]\n// pub struct Pair { high: u8 }\n",
        ),
    ] {
        assert_eq!(declared(source), None, "{name}");
    }
}

#[test]
fn a_diff_that_touches_the_declaration_is_not_read() {
    for line in 1..=6 {
        let changed_line = ChangedLine {
            line,
            text: String::new(),
            new_side_line: line,
        };
        let added = ChangedFile {
            added_lines: vec![changed_line.clone()],
            ..ChangedFile::default()
        };
        let removed = ChangedFile {
            removed_lines: vec![changed_line],
            ..ChangedFile::default()
        };
        assert_eq!(struct_declaration(PAIR, "Pair", &added), None, "{line}");
        assert_eq!(struct_declaration(PAIR, "Pair", &removed), None, "{line}");
    }
    let below = ChangedFile {
        added_lines: vec![ChangedLine {
            line: 7,
            text: String::new(),
            new_side_line: 7,
        }],
        ..ChangedFile::default()
    };
    assert!(struct_declaration(PAIR, "Pair", &below).is_some());
}

#[test]
fn another_item_or_import_of_a_name_redeclares_it() {
    let table = "const TABLE: &[u8; 2] = b\"01\";\n";
    for (name, rest) in [
        (
            "a module constant",
            "mod tests {\n    const TABLE: &[u8; 2] = b\"10\";\n}\n",
        ),
        (
            "a static in a function",
            "fn t() {\n    static TABLE: u8 = 1;\n}\n",
        ),
        (
            "a single-line import",
            "mod tests {\n    use crate::other::TABLE;\n}\n",
        ),
        (
            "a multi-line import",
            "mod tests {\n    use crate::other::{\n        TABLE,\n    };\n}\n",
        ),
        ("a public import", "pub(crate) use other::TABLE;\n"),
        ("a function of that name", "fn TABLE() {}\n"),
        ("a unit struct of that name", "pub struct TABLE;\n"),
    ] {
        let source = format!("{table}{rest}");
        assert!(name_redeclared(&source, "TABLE", 1), "{name}");
    }
    for (name, rest) in [
        ("a read", "fn f() -> u8 {\n    TABLE[0]\n}\n"),
        ("a constant that reads it", "const FIRST: u8 = TABLE[0];\n"),
        (
            "a longer name",
            "const TABLE_2: u8 = 1;\nuse other::MY_TABLE;\n",
        ),
        (
            "an import after a finished import",
            "use a::{\n    b,\n};\nfn g() -> u8 {\n    TABLE[1]\n}\n",
        ),
    ] {
        let source = format!("{table}{rest}");
        assert!(!name_redeclared(&source, "TABLE", 1), "{name}");
    }
}

#[test]
fn only_a_test_that_sees_the_files_own_items_reads_them() {
    let top = "#[test]\nfn t() {}\n";
    assert!(test_reads_file_items(top, 2));
    let child = "mod tests {\n    use super::*;\n\n    #[test]\n    fn t() {}\n}\n";
    assert!(test_reads_file_items(child, 4));
    assert!(test_reads_file_items(child, 5));
    for (name, source, line) in [
        (
            "no glob import of the parent",
            "mod tests {\n    use super::split;\n\n    #[test]\n    fn t() {}\n}\n",
            5,
        ),
        (
            "the glob import is in another module",
            "mod a {\n    use super::*;\n}\nmod tests {\n    #[test]\n    fn t() {}\n}\n",
            6,
        ),
        (
            "a module two levels down",
            "mod tests {\n    use super::*;\n    mod inner {\n        use super::*;\n        #[test]\n        fn t() {}\n    }\n}\n",
            6,
        ),
        (
            "a function nested in a function",
            "fn outer() {\n    fn t() {}\n}\n",
            2,
        ),
        ("a line past the file", top, 40),
    ] {
        assert!(!test_reads_file_items(source, line), "{name}");
    }
}
