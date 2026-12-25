<!-- section: Fixed -->
- Rust: a test is credited when it passes on one version of a changed function
  and fails on the other, also for functions over lists, maps, `Option`,
  `Result` and simple structs. `assert_eq!(big(&[10, 20]), vec![20])` now counts
  for `x > 10` changed to `x >= 10` inside `filter`, and so does a test that
  calls a method and then reads the field it changed. RIPR follows the test's
  own inputs through both versions, through a table the test loops over and a
  helper that holds the assertion too. (#21440, #21436, #21437, #21439, #21476)
- Rust: a test whose inputs give the same result on both versions is no longer
  credited in these functions, for example `slug(" 123 ")` for `to_lowercase`
  changed to `to_uppercase`. (#21440)
