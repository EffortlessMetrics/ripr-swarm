use super::walk_use_items;

fn leaves(items: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    walk_use_items("", items, |prefix, item| {
        out.push((prefix.to_string(), item.to_string()));
        false
    });
    out
}

fn pair(prefix: &str, item: &str) -> (String, String) {
    (prefix.to_string(), item.to_string())
}

#[test]
fn brace_groups_expand_in_source_order() {
    assert_eq!(leaves(" a::b"), vec![pair("", "a::b")]);
    assert_eq!(
        leaves(" a::{b, c::{d as e, *}}, f"),
        vec![
            pair("a::", "b"),
            pair("a::c::", "d as e"),
            pair("a::c::", "*"),
            pair("", "f")
        ]
    );
    // Heads lose their whitespace; a leaf is only trimmed, and
    // `flatten_use_items` joins its words.
    assert_eq!(
        leaves(" std :: { io , fmt :: Debug }"),
        vec![pair("std::", "io"), pair("std::", "fmt :: Debug")]
    );
    let mut paths = Vec::new();
    super::super::flatten_use_items("", " std :: { io , fmt :: Debug as D }", &mut paths);
    let flat: Vec<(String, Option<String>)> = paths
        .into_iter()
        .map(|path| (path.path, path.alias))
        .collect();
    assert_eq!(
        flat,
        vec![
            ("std::io".to_string(), None),
            ("std::fmt::Debug".to_string(), Some("D".to_string()))
        ]
    );
    // Empty items and empty groups give nothing.
    assert_eq!(leaves(" a::{}, , b,"), vec![pair("", "b")]);
}

#[test]
fn an_unmatched_brace_skips_its_item_and_the_rest_of_the_list() {
    assert_eq!(leaves(" a, b::{c, d"), vec![pair("", "a")]);
    // Text after an item's group is ignored, as before.
    assert_eq!(
        leaves(" a::{b}::c, d"),
        vec![pair("a::", "b"), pair("", "d")]
    );
}

#[test]
fn a_stop_ends_the_walk() {
    let mut seen = Vec::new();
    let stopped = walk_use_items("", " a, b::{c, d}, e", |_, item| {
        seen.push(item.to_string());
        item == "c"
    });
    assert!(stopped);
    assert_eq!(seen, vec!["a", "c"]);
}

#[test]
fn a_deeply_nested_tree_is_read_without_recursion() {
    // #20789: 20 000 levels overflowed the recursive reader.
    let depth = 20_000;
    let bare = format!("{}b{}", "{".repeat(depth), "}".repeat(depth));
    assert_eq!(leaves(&bare), vec![pair("", "b")]);
    let named = format!("{}b{}", "a::{".repeat(depth), "}".repeat(depth));
    let found = leaves(&named);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, "b");
    assert_eq!(found[0].0, "a::".repeat(depth));
}
