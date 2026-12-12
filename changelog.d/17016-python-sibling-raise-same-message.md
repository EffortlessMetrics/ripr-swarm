<!-- section: Fixed -->
- Python message-only edits to a `raise` no longer read `exposed` merely
  because a stale `assertRaisesRegex` / `match=` pattern can pass on an
  unchanged sibling raise that still carries the old message when the test is
  not statically established to reach the edited raise (#17016).
