<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit from a call
  that runs an override through a plain `Box::new(Square(..))` binding, a
  trait-qualified `Shape::area(&*s)` call, or a method-call factory
  (`factory.make()`) declared to return `dyn Shape` or `impl Shape`. The same
  shapes on a type that keeps the default keep their credit (#15752).
