<!-- section: Fixed -->
- Rust Draft and Fast checks with named dependent scope now account for a
  literal module mount of a dependent library when evaluating an assertion.
  A separate library with the same filename keeps its own macro scope (#6919).
