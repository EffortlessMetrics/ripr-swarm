<!-- section: Fixed -->
- Rust: a changed part of a returned value no longer reads `exposed` when the
  test compares only another part, as in `Shape::new(5, 2).grown().height`
  beside a changed width in `Shape::new(self.width * 2, self.height)`. The
  constructor name in the test's own input was taken as a sight of the changed
  line. Struct literals, tuples, tuple structs and plain setters are read the
  same way. The finding now reads `weakly_exposed`; a check of the changed part
  or of the whole value keeps `exposed` (#22068).
