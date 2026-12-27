<!-- section: Fixed -->
- Rust: the header of a new `impl V {` block, and a `match self {` line of a new function whose arms are each reported, no longer get a finding of their own. A `match` that computes something or whose value is used on the spot (`total += match k {`, `let x = match k {`, `match k { .. }?`), and one in a function the file already had, keep theirs (#22053, #22051).
