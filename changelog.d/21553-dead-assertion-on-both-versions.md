<!-- section: Fixed -->
- Rust: an assertion that never runs, as in `if false { assert_eq!(..) }`, no longer decides whether a test fails on both versions of a change. A test whose live assertion notices the change keeps `exposed`, and one whose live assertions fail on both versions no longer earns it (#21553).
