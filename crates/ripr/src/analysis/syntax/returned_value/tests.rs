#![cfg(not(ripr_lib_test_skip = "analysis::syntax"))]
use super::item_level_fn_returns_a_value;

/// The reading of `fn w`, given as `definition` inside `before` and `after`.
fn reads(before: &str, definition: &str, after: &str) -> bool {
    let source = format!("{before}{definition}{after}");
    let line = before.matches('\n').count() + 1;
    item_level_fn_returns_a_value(&source, definition, line, "w")
}

#[test]
fn the_functions_own_return_type_decides() {
    for signature in [
        "fn w(x: u32) -> u32",
        "pub fn w(f: impl Fn()) -> bool",
        "fn w<const N: usize>(x: [u8; { 2 + 2 }]) -> usize",
        "fn w(x: u32 /* { */) -> u32",
        "fn w() -> fn() -> ()",
        "fn w<T>(x: T) -> u32 where T: Fn() -> ()",
    ] {
        assert!(
            reads("", &format!("{signature} {{ v }}"), "\n"),
            "{signature}"
        );
    }
    for signature in [
        "fn w(x: u32)",
        "fn w() -> ()",
        "fn w() -> !",
        "pub fn w(f: impl Fn() -> u32)",
        "fn w<F: Fn() -> u32>(f: F)",
        "fn w<F>(f: F)\nwhere\n    F: Fn() -> u32,\n",
        "fn w(f: fn() -> u32)",
        "fn w() -> ()\nwhere\n    u32: Copy,\n",
        "fn w() -> () // nothing\n",
        "fn w() // old -> u32\n",
    ] {
        assert!(
            !reads("", &format!("{signature} {{ v }}"), "\n"),
            "{signature}"
        );
    }
}

#[test]
fn a_function_inside_a_block_is_out_of_reach() {
    const W: &str = "fn w(n: u32) -> u32 { n * 5 }";
    assert!(reads("impl S {\n    ", W, "\n}\n"));
    assert!(reads("mod m {\n    impl S { ", W, " }\n}\n"));
    assert!(!reads("fn outer() {\n    ", W, "\n}\n"));
    assert!(!reads("fn outer() {\n    impl S { ", W, " }\n}\n"));
    assert!(!reads("const K: u32 = {\n    const ", W, "\n    3\n};\n"));
    assert!(!reads("fn broken( {\n", W, "\n"));
}
