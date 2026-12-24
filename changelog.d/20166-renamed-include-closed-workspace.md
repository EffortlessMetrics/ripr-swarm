<!-- section: Fixed -->
- Rust: credit that depends on reading every workspace source is now
  withheld when `include!`, `include_str!` or `include_bytes!` is imported
  under another name, spelled as a raw identifier or written inside a
  macro's tokens, or when a macro's tokens declare a `mod` (#20154, #20166).
