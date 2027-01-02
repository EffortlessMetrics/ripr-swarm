<!-- section: Fixed -->
- A Rust boundary change no longer reads `exposed` when the boundary value only reaches another type's method through a borrow in brackets (`(&flag).discount(100)`), or when the method is named `read` (#21739).
