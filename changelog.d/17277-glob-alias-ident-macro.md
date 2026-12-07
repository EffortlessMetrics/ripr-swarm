<!-- section: Fixed -->
- A dependency alias of a std collection brought in by a glob import (`use dep::*;`) and passed to a
  local `$name:ident` impl macro keeps the trait-default relation for a test that calls it, instead of
  reading name-only. Real bitflags still reads name-only for its unrelated `Vec::contains` test (#17277).
