<!-- section: Fixed -->
- `ripr check` no longer loses all TypeScript findings to an internal error
  when a test uses a name with a non-English letter next to the checked value,
  such as `expect(total + größe)` (#21281).
- `ripr check` no longer stalls on Rust tests with deeply nested blocks around
  a `todo!()` or `exit`, or on TypeScript lines with a very long run of spaces
  (#11738).
