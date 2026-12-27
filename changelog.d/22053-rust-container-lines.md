<!-- section: Fixed -->
- Rust: the header of a new `impl V {` block, and the `match self {` line of a new function whose arms are each reported, no longer get a finding of their own. No test could clear either one. A `match` that computes something, or whose subject changed in an existing function, keeps its finding (#22053, #22051).
