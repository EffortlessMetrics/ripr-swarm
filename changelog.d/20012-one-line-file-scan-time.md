<!-- section: Fixed -->
- Rust: checking a file written on one very long line no longer slows down
  with the square of its length. A look-back for a `//` comment before each
  primitive type name (`u32`, `f32`) now stops after 1 KiB, so a 256 KiB
  one-line file checks in about 2.4 s in a debug build instead of about 28 s.
  A type name further than that along a single line keeps the answer
  undecided, as a comment there would (#20012).
