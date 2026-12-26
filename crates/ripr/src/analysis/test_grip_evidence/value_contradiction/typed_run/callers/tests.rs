use super::holders_of;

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
