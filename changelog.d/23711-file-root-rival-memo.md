<!-- section: Fixed -->
- `ripr check` no longer scans every function of a large Rust workspace once
  per related test when it checks whether a test file declares its own
  function named like the changed one: the answer is kept per test file and
  name and read from the functions of that name. Results are unchanged
  (#23711, #23783).
