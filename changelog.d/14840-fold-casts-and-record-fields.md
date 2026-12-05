<!-- section: Fixed -->
- Rust no longer reads a changed return value `exposed` when the only asserted input gives the same result on both versions through an integer `as` cast (`-a as i64` to `a as i64` asserted at `0`) or a record parameter's field (`-p.x` to `p.x` asserted with `P { x: 0 }`). Such a change now reads `weakly_exposed` (#14840).
