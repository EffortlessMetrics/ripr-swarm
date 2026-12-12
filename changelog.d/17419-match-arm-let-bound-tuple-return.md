<!-- section: Fixed -->
- A Rust match arm whose value is bound with `let hi = match ..;` and returned unchanged inside the tail tuple, such as `(0, hi)`, is now confirmed by an exact test on the whole returned tuple instead of staying `weakly_exposed`; a tuple that computes from the binding keeps the earlier reading (#17419).
