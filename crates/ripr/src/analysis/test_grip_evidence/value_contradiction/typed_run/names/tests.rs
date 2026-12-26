//! What a file says of the names that a run takes by their spelling.

use super::{Items, Spelled, needs_its_file};

#[test]
fn a_path_is_read_whole_in_code_and_in_a_macro() {
    let source = "use a::Row; fn f() { v2::Row::new(); eq!(b::Row { n: c::N }, Row::new()); }";
    let chains = Spelled::of(source).map(|spelled| spelled.chains.clone());
    let expected = [
        vec!["v2", "Row", "new"],
        vec!["b", "Row"],
        vec!["c", "N"],
        vec!["Row", "new"],
    ];
    assert_eq!(
        chains,
        Some(
            expected
                .map(|chain| chain.into_iter().map(String::from).collect())
                .to_vec()
        )
    );
}

#[test]
fn a_name_that_an_import_gives_is_not_taken_for_granted() {
    for (text, needs) in [
        ("fn f(a: i32) -> i32 { cmp::max(a, 3) }", true),
        (
            "fn f(a: u64) -> u64 { Duration::from_secs(a).as_secs() }",
            true,
        ),
        ("fn f(a: i32) -> i32 { std::cmp::max(a, 3) }", false),
        (
            "fn f(a: i32) -> i32 { let p: Pct = 1; i32::from(p) * a }",
            true,
        ),
        ("fn f(a: i32) -> bool { a.cmp(&3).is_lt() }", false),
    ] {
        assert_eq!(needs_its_file(text), needs, "{text}");
    }
}

#[test]
fn the_items_of_an_inline_module_are_found() {
    let source = "mod m { type P = u8; trait T { fn first(&self); } impl T for [i32] { fn first(&self) {} } }";
    let items = Items::of(source);
    let found = items.map(|items| {
        let traits = items.traits.iter().map(|held| held.functions.concat());
        let of_a_slice = items.blocks.iter().all(|block| block.of.is_none());
        (
            items.aliases.clone(),
            traits.collect::<String>(),
            of_a_slice,
        )
    });
    let aliases = vec![("P".to_string(), "u8".to_string())];
    assert_eq!(found, Some((aliases, "first".to_string(), true)));
}
