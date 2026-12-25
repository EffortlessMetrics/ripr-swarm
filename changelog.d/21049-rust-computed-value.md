<!-- section: Fixed -->
- Rust: a test now earns `exposed` when the changed line reads a value the
  function computes itself, such as `let text = value.trim();` before
  `text.len() <= 3`, and an assertion states what only one of the two versions
  returns (#21049). ripr evaluates the old and the new function on the tested
  call to decide. A method, a loop or a call of another function keeps the
  class as it was.
