<!-- section: Fixed -->
- Rust checks no longer credit a field comparison whose two sides are wrapped alike in `format!("{:?}", ..)`, `format!("{}", ..)` or `.as_slice()` when the expected side wraps a helper that runs the same changed method (#19582).
