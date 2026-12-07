<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit when the
  test's call may run an override through a factory declared to return
  `Box<dyn Trait>` or `impl Trait` (`let s = mk();`), or through a same-file
  assertion helper (`fn check(s: &dyn Shape)` or `fn check(s: &Square)`). A
  call on a concrete binding that a later `dyn` binding shadows keeps its
  credit, and so does a helper call on a type that keeps the default (#15752).
