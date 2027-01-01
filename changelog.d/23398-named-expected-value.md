<!-- section: Fixed -->
- Rust: an exact test that names the value it expects (`let want = 9;
  assert_eq!(cut(6), want)`, or a constant) is credited for a function that
  leaves early, as one that writes the value out already was (#23398).
