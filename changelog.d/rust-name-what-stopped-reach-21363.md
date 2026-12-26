<!-- section: Fixed -->
- Rust: more findings that say "No test is seen calling" now say what stopped
  RIPR and name a test to check first: a test that holds the iterator or the
  displayed value whose method changed, or a test that runs the package's
  program, also for lines RIPR cannot classify. A line behind a caller says
  which test file uses which function. No class changes. (#21363)
- Rust: tests written through a project's own wrapper around `quickcheck!` or
  `proptest!`, such as indexmap's `quickcheck_limit!`, are named as tests RIPR
  cannot read instead of "No test is seen calling". (#21352)
