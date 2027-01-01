<!-- section: Fixed -->
- Rust: when one line of a test calls the changed method twice
  (`assert_eq!((l.over(50), l.over(10)), (true, false))`), `ripr check` reads
  the input of each call. Before, it read only the first one and could ask for
  a boundary value that the test already had (#22962).
