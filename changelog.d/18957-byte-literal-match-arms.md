<!-- section: Fixed -->
- A changed Rust `match` arm whose patterns are byte literals
  (`b'$' | b'\\' => false`) is now credited to a test that calls the
  function with one of those bytes and checks the result. Before, such a
  test left the finding `weakly_exposed`, so an agent could not finish
  (#18957).
