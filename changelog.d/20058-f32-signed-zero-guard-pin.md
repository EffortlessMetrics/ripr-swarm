<!-- section: Fixed -->
- Rust: the `f32`-width check on guarded early-return float pins folds the sign of zero, so a literal too small for `f32` (which rounds to `-0.0` there) and `0.0` count as one value and the change keeps its earlier reading instead of `exposed` (#20058).
