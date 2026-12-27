<!-- section: Fixed -->
- A Rust test with `#[cfg_attr(miri, ignore)]` or `#[cfg(not(miri))]` keeps its
  credit. Only the Miri interpreter sets `miri`, so `cargo test` runs the test
  as usual. A test under `#[cfg(miri)]` earns none (#17332).
