<!-- section: Fixed -->
- Rust: a changed `match` arm counts as noticed when an exact test keeps the input or the result in a plain local (`let got = rate(kind); assert_eq!(got, 2);`) or writes `assert!(rate(kind) == 2)` (#21775).
