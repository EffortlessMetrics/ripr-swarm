<!-- section: Fixed -->
- A call or import spelled through the extern prelude
  (`::pricing::discount(5)`, `use ::pricing::discount;`) of a registry
  dependency, or of `std`, `core` or `alloc`, no longer relates the test to a
  same-named workspace function on edition 2018 and later packages. Edition
  2015 keeps the name-only relation (#16078).
