<!-- section: Fixed -->
- Rust: a line RIPR cannot classify also names the test that runs the package's
  program, when no test is seen calling the line. A line behind a caller, when
  its related tests share only its file or a name, says which test file uses
  which function, and that RIPR matched the calls by name only. No class changes. (#21363)
- Rust: tests written through a wrapper in the same test file that hands them to
  `quickcheck!` or `proptest!`, such as indexmap's `quickcheck_limit!`, are named
  as tests RIPR cannot read. The finding reads `static_unknown` instead of
  `no_static_path`, as it does for the property macros themselves. (#21352)
