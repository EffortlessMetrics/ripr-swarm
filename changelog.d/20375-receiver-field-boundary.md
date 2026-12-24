<!-- section: Fixed -->
- Rust: a changed boundary on a struct field (`n > self.limit` to `n >= self.limit`) now reads `exposed` when a test builds the value on that boundary and asserts the result. The value may be a struct literal or a plain constructor call, bound with `let` or not. Before, no test cleared such a finding unless the type was a one-field tuple struct built inline (#20375).
