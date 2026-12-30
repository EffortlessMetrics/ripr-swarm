<!-- section: Fixed -->
- `ripr check` no longer loses all TypeScript findings to an internal error
  when a changed function logs or writes something and its test uses a name
  with a non-English letter, such as `expect(total + größe)` (#21281).
- `ripr check` no longer stalls on Rust tests with deeply nested blocks around
  a `todo!()` or `exit`, or on TypeScript lines with a very long run of spaces
  (#11738).
