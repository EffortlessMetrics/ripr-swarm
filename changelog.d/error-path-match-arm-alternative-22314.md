<!-- section: Fixed -->
- A Rust `error_path` probe on a `match` arm no longer reads `exposed` when the
  diff only adds a pattern alternative and a later arm would return the same
  error for the newly covered input. The arm selector that already withholds
  `match_arm` credit for that edit now gates the `error_path` reading as well
  (#22314). The shared-fallback reading applies only when the enclosing
  `match` sees a sole added/removed line in the diff; co-changing other arms
  keeps `error_path` at `exposed`. A binding-pattern catch-all (for example
  `_other`) terminates the fallback scan the same way as `_`.