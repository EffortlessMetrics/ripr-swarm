<!-- section: Fixed -->
- An `#[rstest]` table whose expected column is a string literal bound to
  a `&str` parameter (`#[case(100, "big")] fn t(#[case] n: i32, #[case]
  want: &str)`) is now read like an all-scalar table, so a row at the
  changed boundary is credited instead of reading `static_unknown`. A
  string column parsed into any other type through `FromStr` stays unread
  (#17461).
