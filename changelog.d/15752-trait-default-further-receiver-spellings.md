<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit from a call
  that reaches an override through an annotated `let s: Box<Square>` (or
  `Box<_>`), `std::boxed::Box::new`, `Box::<Square>::new`, `Rc::new` or
  `Arc::new`, a block initializer, a moved (`let t = s`) or borrowed
  (`let r = &b`) local, or the qualified calls `<dyn Shape>::area(&*s)`,
  `Shape::area(s.as_ref())` and `Shape::area(&*v[0])`. The same spellings on
  a type that keeps the default keep their credit (#15752).
