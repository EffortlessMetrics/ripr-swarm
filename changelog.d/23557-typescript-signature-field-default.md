<!-- section: Fixed -->
- TypeScript: after an edit of a default in a one-line signature such as
  `function f({ size = 12 }: Props) {`, a test that calls `f({})` and checks the
  result is credited, and a test that passes `size` is asked for a call without
  it (#23557).
