<!-- section: Fixed -->
- Rust: a changed `self.log.push(value)` no longer reads `exposed` from a `{:?}` rendering of an unrelated object. The object the method ran on, compared whole, keeps `exposed` (#20713).
