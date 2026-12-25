<!-- section: Changed -->
- A new or changed Rust `let` whose value is read only on changed lines that already have their own findings no longer adds a separate "cannot tell" finding. On ten real merged pull requests this removed 15 of 152 Rust findings and none of the gaps worth acting on (#21212).
