<!-- section: Fixed -->
- A Rust test module that imports a unit struct by name (`use
  super::Large;`) instead of by glob now links `Large.size(100)` to
  `Large::size`. Before, the import made ripr drop the link, so a test
  that catches the change read as a gap (`reachable_unrevealed`) when
  another type had a method of the same name (#17538).
