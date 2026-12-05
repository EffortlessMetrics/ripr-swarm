<!-- section: Fixed -->
- Python message-only edits to a `raise` no longer read `exposed` because an
  `assertRaisesRegex` / `match=` pattern pins a different raise of the same
  function: a literal pattern that matches neither the old nor the new
  message no longer credits the edit (#16972).
