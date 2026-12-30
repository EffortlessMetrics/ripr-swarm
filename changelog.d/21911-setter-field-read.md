<!-- section: Fixed -->
- A changed Rust setter line such as `self.name = name.trim().to_string();` no
  longer reads `exposed` because an assertion of the test spells the
  parameter's name. The assertion has to read a value that may hold the written
  field after the call: a read before the call, of another value, of a value
  written again or of a local with that name reads `weakly_exposed` (#21911).
