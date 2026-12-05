<!-- section: Fixed -->
- `ripr repair` and `ripr agent repair --phase before` no longer tell an agent
  to extend or strengthen an existing test in a Rust integration test file. The
  edit cage for that file admits only newly added test functions, so the brief
  now labels the anchor "Nearby test (left unchanged)" and says to add one new
  test function and leave existing tests unchanged. Python targets still
  strengthen the named test (#17030).
