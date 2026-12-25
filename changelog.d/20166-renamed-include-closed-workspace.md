<!-- section: Fixed -->
- Rust: credit that depends on reading every workspace source is now also
  withheld when the workspace calls `include_str!` or `include_bytes!`,
  imports an include macro, spells one as a raw identifier, or names
  `include_str!` or `include_bytes!` or declares a `mod` inside a macro's
  tokens (#20154, #20166).
