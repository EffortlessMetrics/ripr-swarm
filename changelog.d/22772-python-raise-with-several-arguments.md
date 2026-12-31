<!-- section: Fixed -->
- Python: a changed message of a `raise` with several arguments
  (`raise ValueError("invalid statement", text)`) no longer reads `exposed`
  when the test's `match=` or `assertRaisesRegex` pattern fits the old and the
  new message alike (#22772).
