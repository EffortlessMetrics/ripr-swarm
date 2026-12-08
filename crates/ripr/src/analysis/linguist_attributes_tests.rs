use super::{LinguistMark, parse_check_attr_z};
use std::path::PathBuf;

fn records(rows: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for (path, attribute, info) in rows {
        for field in [path, attribute, info] {
            bytes.extend_from_slice(field.as_bytes());
            bytes.push(0);
        }
    }
    bytes
}

#[test]
fn set_and_true_mark_a_path_and_everything_else_leaves_it_analyzed() {
    let output = records(&[
        ("src/pb/shop.rs", "linguist-generated", "set"),
        ("src/pb/shop.rs", "linguist-vendored", "unspecified"),
        ("web/gql.ts", "linguist-generated", "true"),
        ("web/gql.ts", "linguist-vendored", "unspecified"),
        ("third_party/lib.py", "linguist-generated", "unspecified"),
        ("third_party/lib.py", "linguist-vendored", "set"),
        ("src/kept.rs", "linguist-generated", "unset"),
        ("src/kept.rs", "linguist-vendored", "false"),
        ("src/plain.rs", "linguist-generated", "unspecified"),
        ("src/plain.rs", "linguist-vendored", "unspecified"),
    ]);

    assert_eq!(
        parse_check_attr_z(&output),
        vec![
            (PathBuf::from("src/pb/shop.rs"), LinguistMark::Generated),
            (PathBuf::from("web/gql.ts"), LinguistMark::Generated),
            (PathBuf::from("third_party/lib.py"), LinguistMark::Vendored),
        ]
    );
}

#[test]
fn a_path_with_both_marks_reports_generated_once() {
    let output = records(&[
        ("vendor/gen.rs", "linguist-vendored", "set"),
        ("vendor/gen.rs", "linguist-generated", "set"),
    ]);

    assert_eq!(
        parse_check_attr_z(&output),
        vec![(PathBuf::from("vendor/gen.rs"), LinguistMark::Generated)]
    );
}

#[test]
fn other_attributes_and_truncated_records_mark_nothing() {
    let mut output = records(&[("src/a.rs", "text", "set")]);
    output.extend_from_slice(b"src/b.rs\0linguist-generated\0");

    assert!(parse_check_attr_z(&output).is_empty());
}

#[test]
fn attribute_names_are_the_linguist_spellings() {
    assert_eq!(LinguistMark::Generated.attribute(), "linguist-generated");
    assert_eq!(LinguistMark::Vendored.attribute(), "linguist-vendored");
}
