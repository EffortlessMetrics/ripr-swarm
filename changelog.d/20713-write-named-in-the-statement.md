<!-- section: Fixed -->
- Rust: a changed `self.log.push(value)` no longer reads `exposed` from a `{:?}` rendering of an unrelated object the test built from literals. The object the method ran on, and any value ripr cannot follow, keep their reading (#20713).
