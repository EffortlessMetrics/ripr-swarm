<!-- section: Fixed -->
- The Rust source masker now reads a `\u{..}` character literal whose
  hex digits are padded with underscores, however long the escape is.
  It used to give up after 13 bytes, so the literal's braces leaked
  into the masked text that brace-tracking scanners read (#20160).
