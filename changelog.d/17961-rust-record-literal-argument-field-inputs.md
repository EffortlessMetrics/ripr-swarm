<!-- section: Fixed -->
- Rust: a record literal passed to an owner that reads only some of its fields
  no longer supplies a boundary input from a field the owner never reads. A
  test calling `adult(&P { age: 40, score: 18 })` for `p.age > 18` changed to
  `p.age >= 18` passes for either version, and its `return_value` finding now
  reads `weakly_exposed` instead of `exposed` (#17961). A boundary literal on
  the read field keeps its credit, and an owner that passes the record on keeps
  the previous reading.
