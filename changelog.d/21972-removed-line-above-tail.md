<!-- section: Fixed -->
- Rust: a changed returned value no longer reads `exposed` under a test that
  passes on both versions when the same diff removes a comment, a blank line,
  a print or an unused `let` above it. The old and new values are compared
  again, as they are without the removed line (#21972).
