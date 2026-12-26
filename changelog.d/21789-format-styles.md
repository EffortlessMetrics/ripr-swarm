<!-- section: Fixed -->
- Rust: an exact check of a `format!` text no longer counts on an input where both versions give the same text, whether it shows a decimal number, uses `{:.2}`, `{:x}`, `{:08b}`, `{:+}`, a fill or a width from an operand, names an operand, or shows a value with `{:?}` (#21789).
