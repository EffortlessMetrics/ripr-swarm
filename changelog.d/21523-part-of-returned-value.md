<!-- section: Fixed -->
- Rust: a changed comparison no longer reads `exposed` from an assertion on a part of the returned list or text that both versions share, such as `list(5).get(0)` when they return `[7]` and `[7, 1]`, a slice, `next()`, `as_bytes()[0]` or `find(..)`. A part only one version returns keeps `exposed` (#21523).
