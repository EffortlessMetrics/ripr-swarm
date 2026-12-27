<!-- section: Fixed -->
- Rust: wrapping code in a new block (`if ready {`) or unwrapping it reports the block header, not every line it re-indented. A line that moved between blocks, into a block with no finding of its own, or inside a multi-line string keeps its finding (#21334).
