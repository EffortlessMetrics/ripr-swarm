<!-- section: Fixed -->
- A Rust `match (a.1, b.1)` on positional fields of tuple parameters now reads each entry from a tuple-literal argument, so an exact test such as `f((3, None), (0, Some(0)))` confirms the arm `(None, Some(0)) =>` it selects (#17419).
