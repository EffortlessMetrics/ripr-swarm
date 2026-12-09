#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::moved_item_lines;
use crate::analysis::diff::{ChangedFile, ChangedLine};

/// `old` with the lines `first..=last` (1-based) moved to just before
/// old line `before`, and the diff git would write for that move.
fn moved(old: &str, first: usize, last: usize, before: usize) -> (String, ChangedFile) {
    let lines: Vec<&str> = old.lines().collect();
    let block = &lines[first - 1..last];
    let mut new_lines = Vec::new();
    let mut changed = ChangedFile::default();
    for (at, line) in lines.iter().enumerate() {
        let number = at + 1;
        if number == before {
            for text in block {
                new_lines.push(*text);
                changed.added_lines.push(ChangedLine {
                    line: new_lines.len(),
                    new_side_line: new_lines.len(),
                    text: (*text).to_string(),
                });
            }
        }
        if (first..=last).contains(&number) {
            changed.removed_lines.push(ChangedLine {
                line: number,
                new_side_line: new_lines.len() + 1,
                text: (*line).to_string(),
            });
        } else {
            new_lines.push(*line);
        }
    }
    (format!("{}\n", new_lines.join("\n")), changed)
}

fn counts(old: &str, new: &str, changed: &ChangedFile) -> (usize, usize) {
    let lines = moved_item_lines(changed, new, old);
    (lines.added.len(), lines.removed.len())
}

const TOP_LEVEL: &str = "pub fn discount(total: u32) -> u32 {\n    if total > 100 {\n        total - 10\n    } else {\n        total\n    }\n}\n\npub fn tax(total: u32) -> u32 {\n    total / 10\n}\n\n#[cfg(test)]\nmod tests {\n    fn helper() {}\n}\n";

#[test]
fn a_complete_item_moved_in_its_owner_is_neutral() {
    // `discount` plus its blank line moves below `tax`.
    let (new, changed) = moved(TOP_LEVEL, 1, 8, 13);
    assert_eq!(counts(TOP_LEVEL, &new, &changed), (7, 7));

    // A method moved inside one `impl`, with its attribute.
    let old = "struct S;\n\nimpl S {\n    #[inline]\n    fn a(&self) -> u8 {\n        1\n    }\n\n    fn b(&self) -> u8 {\n        2\n    }\n\n    fn c(&self) {}\n}\n";
    let (new, changed) = moved(old, 4, 8, 13);
    assert_eq!(counts(old, &new, &changed), (4, 4));
}

#[test]
fn a_move_that_can_change_meaning_stays_probed() {
    // Statements inside a function body: order is behavior.
    let old = "fn f() {\n    first();\n    second();\n    third();\n}\n";
    let (new, changed) = moved(old, 2, 2, 4);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // An `enum` variant: order sets discriminants.
    let old = "enum E {\n    A,\n    B,\n    C,\n}\n";
    let (new, changed) = moved(old, 2, 2, 4);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // Out of one `impl` into another.
    let old = "impl A {\n    fn one(&self) {}\n\n    fn two(&self) {}\n}\n\nimpl B {\n    fn three(&self) {}\n}\n";
    let (new, changed) = moved(old, 2, 3, 8);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // Between two blocks whose headers differ only in a string.
    let old = "#[cfg(feature = \"a\")]\nmod m {\n    fn one() {}\n\n    fn two() {}\n}\n\n#[cfg(feature = \"b\")]\nmod m {\n    fn three() {}\n}\n";
    let (new, changed) = moved(old, 3, 4, 10);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // A fragment: the body without its signature.
    let (new, changed) = moved(TOP_LEVEL, 2, 6, 10);
    assert_eq!(counts(TOP_LEVEL, &new, &changed), (0, 0));

    // An item that leaves its attribute behind.
    let old = "#[inline]\nfn a() {}\n\nfn b() {}\n\nfn c() {}\n";
    let (new, changed) = moved(old, 2, 3, 6);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // Textual macro scope anywhere in the file.
    let old = format!("macro_rules! m {{ () => {{}} }}\n\n{TOP_LEVEL}");
    let (new, changed) = moved(&old, 3, 10, 15);
    assert_eq!(counts(&old, &new, &changed), (0, 0));

    // A source position macro in an unchanged item the move passes: its
    // line number shifts with no line of it in the diff.
    let old = "fn a() {}\n\nfn where_am_i() -> u32 {\n    line!()\n}\n\nfn last() {}\n";
    let (new, changed) = moved(old, 1, 2, 7);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // A source position macro inside the block.
    for invocation in [
        "line!()",
        "line !()",
        "line /* here */ !()",
        "column\n    !()",
    ] {
        let old = format!(
            "fn where_am_i() -> u32 {{\n    {invocation}\n}}\n\nfn other() {{}}\n\nfn last() {{}}\n"
        );
        let last = old.lines().count();
        let (new, changed) = moved(&old, 1, last - 3, last);
        assert_eq!(counts(&old, &new, &changed), (0, 0), "{invocation}");
    }
    // A name that only ends in `line`, and a negated `line`, are not it.
    let old = "fn f(line: bool, outline: bool) -> bool {\n    line != outline\n}\n\nfn other() {}\n\nfn last() {}\n";
    let (new, changed) = moved(old, 1, 4, 7);
    assert_eq!(counts(old, &new, &changed), (3, 3));

    // A position macro imported under another name, the caller-location
    // API, and a macro that may record its call site.
    for observer in [
        "use std::line as source_line;\n\nfn early() -> u32 {\n    source_line!()\n}\n",
        "use std::{column as here};\n\nfn early() {}\n",
        "fn early() -> u32 {\n    std::panic::Location::caller().line()\n}\n",
        "fn early() {\n    tracing::info!(\"start\");\n}\n",
        "fn early() {\n    dbg!(1);\n}\n",
    ] {
        let old = format!("{observer}\nfn a() {{}}\n\nfn b() {{}}\n\nfn c() {{}}\n");
        let first = observer.lines().count() + 2;
        let (new, changed) = moved(&old, first, first + 1, first + 4);
        assert_eq!(counts(&old, &new, &changed), (0, 0), "{observer}");
    }
    // Standard position-free macros, negation and a negative impl do not
    // block a neutral move.
    let old = "fn early(done: bool) -> bool {\n    assert!(true);\n    println!(\"{}\", vec![1].len());\n    return !done;\n}\n\nfn a() {}\n\nfn b() {}\n\nfn c() {}\n";
    let (new, changed) = moved(old, 7, 8, 11);
    assert_eq!(counts(old, &new, &changed), (1, 1));
}

#[test]
fn owner_qualifiers_and_inner_attributes() {
    // Two `impl S` blocks gated by different inner attributes.
    let old = "struct S;\n\nimpl S {\n    #![cfg(feature = \"a\")]\n    fn moved(&self) {}\n\n    fn anchor_a(&self) {}\n}\n\nimpl S {\n    #![cfg(feature = \"b\")]\n    fn anchor_b(&self) {}\n}\n";
    let (new, changed) = moved(old, 5, 6, 13);
    assert_eq!(counts(old, &new, &changed), (0, 0));

    // A crate-level inner attribute before the first item is not part
    // of that item.
    let old = "#![forbid(unsafe_code)]\npub fn a(n: u32) -> bool {\n    n > 10\n}\n\npub fn b() {}\n\npub fn c() {}\n";
    let (new, changed) = moved(old, 2, 5, 8);
    assert_eq!(counts(old, &new, &changed), (3, 3));

    // A module with restricted visibility is still a module.
    let old = "mod outer {\n    pub(in crate::outer) mod m {\n        fn a() {}\n\n        fn b() {}\n\n        fn c() {}\n    }\n}\n";
    let (new, changed) = moved(old, 3, 4, 7);
    assert_eq!(counts(old, &new, &changed), (1, 1));
}

#[test]
fn a_multibyte_character_before_a_macro_name_is_read_whole() {
    // `\u{85}` is a blank to `trim_end`; `\u{301}` is a combining mark.
    // Both are two bytes, so the name starts past the whole character.
    for (source, observes) in [
        ("let s = \u{85}stringify!(x);", false),
        ("let s = stringify\u{85}!(x);", false),
        ("e\u{301}assert!(x);", false),
        ("let s = \u{85}tracing_info!(x);", true),
    ] {
        assert_eq!(
            super::observes_source_position(source),
            observes,
            "{source:?}"
        );
    }
}

#[test]
fn a_move_with_an_edit_or_into_a_comment_stays_probed() {
    // The moved copy changes one comparison.
    let (new, mut changed) = moved(TOP_LEVEL, 1, 8, 13);
    let edited = new.replacen("total > 100", "total >= 100", 1);
    for line in &mut changed.added_lines {
        line.text = line.text.replace("total > 100", "total >= 100");
    }
    assert_eq!(counts(TOP_LEVEL, &edited, &changed), (0, 0));

    // The moved copy lands inside a block comment.
    let old = "fn a() {}\n\nfn b() {}\n\n/*\n*/\n";
    let (new, changed) = moved(old, 1, 2, 6);
    assert_eq!(counts(old, &new, &changed), (0, 0));
}
