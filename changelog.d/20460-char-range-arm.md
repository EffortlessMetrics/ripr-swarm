<!-- section: Fixed -->
- Rust: a match arm with a `char` range (`'a'..='f' => 10`) is now selected by a test that passes a character inside it, as a single character and an integer or byte range already were. A character outside the range selects another arm (#20460).
