<!-- section: Fixed -->
- Rust: a private function that tests reach through two or more of its callers
  no longer reads "no static path". It reads `weakly_exposed`: the tests run
  it, but ripr does not say which caller's values they check. (#21212)
