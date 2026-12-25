<!-- section: Fixed -->
- Rust: a changed function that takes a struct (`f(&c)`, `f(&mut c)` or `f(c)`)
  no longer reads `exposed` from a test that passes on both versions. For
  example, `c.k * 2` changed to `c.k + 2` reads `weakly_exposed` beside
  `assert_eq!(f(&C { k: 2 }), 4)`; with `k: 5` it keeps `exposed` (#21261).
