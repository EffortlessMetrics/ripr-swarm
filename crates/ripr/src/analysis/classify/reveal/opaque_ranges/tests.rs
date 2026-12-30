use super::OpaqueRanges;

fn opaque_text(text: &str) -> String {
    let mut ranges = OpaqueRanges::of(text);
    text.char_indices()
        .map(|(index, ch)| if ranges.covers(index) { '.' } else { ch })
        .collect()
}

#[test]
fn covers_strings_literals_and_comments_only() {
    assert_eq!(
        opaque_text("f(\"(\", ')', r#\")\"#) /* ( */ + 1 // )"),
        "f(..., ..., ......) ....... + 1 ...."
    );
    assert_eq!(opaque_text("f(1)"), "f(1)");
    assert_eq!(opaque_text("a \"open"), "a .....");
}

#[test]
fn a_whole_scan_passes_each_range_once() {
    let literals = 2_000;
    let text = "f(\"a\", 'b') ".repeat(literals / 2);
    let mut ranges = OpaqueRanges::of(&text);
    assert_eq!(ranges.ranges.len(), literals);
    let covered = (0..text.len())
        .filter(|index| ranges.covers(*index))
        .count();
    assert_eq!(covered, literals * 3);
    assert!(
        ranges.steps <= text.len() + literals,
        "{} steps for {} characters",
        ranges.steps,
        text.len()
    );
}
