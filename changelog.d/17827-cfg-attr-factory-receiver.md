<!-- section: Fixed -->
- A Rust constructor or method that carries a `cfg_attr` introducing only
  ordinary attributes (`#[cfg_attr(feature = "no-panic", no_panic)]`, as in
  itoa) no longer stops ripr from typing the receiver it builds:
  `let mut buffer = krate::Buffer::new(); buffer.format(0)` is a direct call
  of `Buffer::format` again instead of a weak name match. A plain `cfg`, and
  a `cfg_attr` that introduces a `cfg` not known to hold in both the test
  build and the plain build, still leave the receiver untyped (#17827).
