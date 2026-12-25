<!-- section: Fixed -->
- Rust: a changed method of a trait that only a framework or a `dyn Trait`
  function runs no longer says just "No test is seen calling" when a test holds
  a value of the type or calls a method of that name on a value RIPR does not
  read. It names that test to check first. No class changes. (#21495)
