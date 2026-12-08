<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit from a call
  whose receiver ripr cannot follow to its value: a move chain longer than
  four hops, a block tail (`let t = { s };`), a clone (`s.clone()`,
  `Rc::clone(&s)`), a block initializer holding statements, or an indexed
  element, struct field or closure parameter in a test that names an
  overriding type. Tests that name only types keeping the default keep their
  credit (#15752).
