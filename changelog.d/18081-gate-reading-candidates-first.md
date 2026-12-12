<!-- section: Fixed -->
- `ripr check` no longer walks every syntax node's ancestors when it reads module-declaration gates in changed Rust files; on a 20-commit bevy diff that step dropped from about 2.5 s to under 1 s with identical output (#18081).
