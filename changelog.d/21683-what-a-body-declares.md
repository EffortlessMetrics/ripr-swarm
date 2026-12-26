<!-- section: Fixed -->
- Rust: a changed line that calls a closure held in a local or a function declared in the body, or that uses `from_str_radix`, `overflowing_add`, `rotate_left`, `next_multiple_of`, `replacen`, `split_inclusive`, `Ordering::is_lt` or a pattern such as `char::is_numeric`, no longer reads `exposed` when every related test passes on both versions (#21683).
