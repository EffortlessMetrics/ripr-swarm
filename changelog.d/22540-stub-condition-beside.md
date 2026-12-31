<!-- section: Fixed -->
- A Rust test stub for one part of a longer condition now says what the rest of it must be. With `a || b` changed in `a || b || c` it asks for a `c` that is false, because a true one hides the change (#22540).
