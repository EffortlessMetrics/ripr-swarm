use super::{file_converts_unnamed, holders_of};

#[test]
fn a_mention_behind_a_type_names_its_holder() {
    for (body, holders) in [
        ("Row::from(1)", Some(vec!["Row"])),
        (
            "a::Row::from(1); from_here(2); i64::from(3)",
            Some(vec!["Row", "i64"]),
        ),
        ("let refrom = 1;", Some(vec![])),
        ("from(1)", None),
        ("row.from(1)", None),
        ("<Row as From<i32>>::from(1)", None),
        ("Vec::<i32>::from(row)", None),
        ("Row :: from(1)", None),
    ] {
        assert_eq!(holders_of(body, "from"), holders, "{body}");
    }
}

#[test]
fn code_that_may_convert_without_the_name_is_found() {
    for (source, found) in [
        (
            "impl From<i32> for Row { fn from(a: i32) -> Row { Row(a) } }",
            false,
        ),
        ("fn f() { Row::from(1); String::from(\"into\"); }", false),
        (
            "fn f(a: i64) -> Option<u8> { let b = g(a)?; u8::try_from(b).ok() }",
            false,
        ),
        ("fn f() -> Result<(), String> { g()?; Ok(()) }", false),
        (
            "fn f() -> Result<(), Box<dyn std::error::Error>> { g()?; Ok(()) }",
            false,
        ),
        ("fn f<T: ?Sized>(a: &T) {}", false),
        ("fn f() { let row: Row = 1.into(); }", true),
        ("fn f() { check!(1.into()); }", true),
        ("#[serde(from = \"i32\")]\nstruct Row(i32);", true),
        (
            "impl TryFrom<i32> for Id { fn try_from(n: i32) -> E {} }",
            false,
        ),
        ("fn f(row: impl Into<Row>) {}", true),
        ("fn f<T: From<i32>>() -> T { make(1) }", true),
        ("fn f() { [1].map(From::from); }", true),
        ("fn f() { Row::try_from(1); }", true),
        ("fn f() -> Result<(), Row> { g()?; Ok(()) }", true),
        ("fn f() -> Result<(), Self> { g()?; Ok(()) }", true),
        ("fn f() -> Result<(), Alias> { g()?; Ok(()) }", true),
        ("fn f() -> io::Result<()> { g()?; Ok(()) }", true),
        (
            "fn f() -> Result<(), String> { let h = || { g()?; Err(Row(1)) }; Ok(()) }",
            true,
        ),
        ("fn f() -> Result<(), Row> { check!(g()?); Ok(()) }", true),
        ("fn f( {", true),
    ] {
        assert_eq!(file_converts_unnamed("Row", source), found, "{source}");
    }
}
