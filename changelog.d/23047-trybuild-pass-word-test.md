<!-- section: Fixed -->
- Rust: a trybuild pass file that contains the word `test` anywhere (`let latest = ..`, a comment) no longer drops out of a diff check, which made the changed line read "no test reaches this" (#23047).
