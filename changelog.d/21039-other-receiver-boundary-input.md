<!-- section: Fixed -->
- A Rust boundary change no longer reads `exposed` when the boundary value only reaches another type's method of the same name (`5u32.wrapping_add(5)` beside `real.wrapping_add(9)`). That call never runs the changed function, so it reads `weakly_exposed` and still names the missing boundary input (#21039).
