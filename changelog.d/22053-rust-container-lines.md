<!-- section: Fixed -->
- Rust: the header of a new `impl V {` block, and the opening `match self {` of a new function whose arms are each reported, no longer get a finding of their own. A `match` that computes something, one in a function whose name the file already had, and anything done with the result after the last arm (`?`, a comparison, a call) keep their findings (#22053, #22051).
