<!-- section: Fixed -->
- Rust: a test that calls a macro ripr does not expand (`let x = five!();`) no longer turns its exact assertion into a reported gap. When neither the call nor a definition in the test's file spells an exit such as `return` or `?`, the finding is now an unknown that names the macro (#20465).
