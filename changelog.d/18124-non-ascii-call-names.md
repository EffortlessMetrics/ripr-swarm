<!-- section: Fixed -->
- A Rust function with a non-ASCII name (`fn prëis`) no longer loses its
  callers. A call such as `prëis(x)` was read as a call to `is`, so a test
  that reached the changed function through another function reported
  `no_static_path` (#18124).
  Rust's non-ASCII whitespace (U+0085, U+2028 and others) still ends a
  call name, so `return<U+0085>price(1)` keeps its call to `price`.
