<!-- section: Fixed -->
- Rust: a returned comparison written with its literal on the left
  (`10 < input`) is now read as `input > 10`, so a far-input assertion such
  as `assert_eq!(gate(100), true)`, which holds under both versions, no
  longer marks the returned value as noticed (#19481).
