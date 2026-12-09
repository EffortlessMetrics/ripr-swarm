<!-- section: Fixed -->
- A changed Rust trait default no longer gets `direct_owner_call` credit
  from a call on a library alias of the overriding type that the test
  reaches by path: a braced import (`use shapes::al::{Circle};`), a
  re-export through another module (`pub mod pre { pub use
  crate::al::Circle; }`), a fully qualified call
  (`shapes::al::Circle::new(3)`) or a module import (`use shapes::al;
  al::Circle::new(3)`). A path that names the real default type keeps its
  credit (#17315).
