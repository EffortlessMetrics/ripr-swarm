<!-- section: Fixed -->

- Python: a changed line after `if num > top: return 0` no longer reads `exposed` from calls that all leave at that `if`, when a `match top:`, `if top:` or `while not top:` stands before it. ripr took the colon of such a header for an annotation that gives `top` a new value, and then did not read the `if` (#22125).
