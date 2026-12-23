<!-- section: Fixed -->
- A test that calls `b::C::check(..)` is credited again for a change in
  `a::C::check` when the body of `b::C::check` only passes its arguments on to
  the changed method (#19948).
