<!-- section: Fixed -->
- Rust: when a package's integration tests run its built program, a finding now
  says so in more cases, instead of asking for a test or pointing at an
  unrelated one: beside a test elsewhere that only has the changed function's
  name in its own name, for a changed `const`, and where only a chain of
  same-named functions leads to the change. (#21526)
