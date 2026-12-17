<!-- section: Fixed -->
- A Rust `match (a, b)` on a tuple of the owner's parameters is now read component by component, so an exact test such as `f(None, Some(0))` confirms the arm `(None, Some(0)) =>` it selects, and a call an earlier tuple arm takes is named as selecting another arm instead of an unconfirmed test gap (#17419).
