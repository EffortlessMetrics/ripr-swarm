<!-- section: Fixed -->
- A Rust function with a non-ASCII name (`fn prëis`) no longer loses its
  callers. A call such as `prëis(x)` was read as a call to `is`, so a test
  that reached the changed function through another function reported
  `no_static_path` (#18124).
