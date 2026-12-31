<!-- section: Fixed -->
- Rust: a very long line of names or strings, as in a generated table, no longer
  makes `ripr check` slow. 25,000 strings on one line took 7 seconds, and the
  same number of names in a comment over 12 (#23384).
