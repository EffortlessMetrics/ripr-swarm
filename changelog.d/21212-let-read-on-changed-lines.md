<!-- section: Changed -->
- A new or changed Rust `let` whose value is read only on changed lines that already have their own findings no longer adds a separate "cannot tell" finding. A `let` that also changes something else, such as `let last = items.pop();`, keeps it (#21212).
