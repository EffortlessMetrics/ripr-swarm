<!-- section: Fixed -->
- A JavaScript or TypeScript change inside a `catch` arm that guards only
  `JSON.parse(param)` no longer reads `exposed` when every related test passes
  valid JSON text, since the arm never runs. It reads `weakly_exposed` and
  asks for a test that passes text that is not JSON. The `catch` rule also
  finds a `try` written without semicolons, and a bare `catch {` no longer
  hides the owner's parameters from the value readers (#17777).
