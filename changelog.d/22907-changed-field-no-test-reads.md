<!-- section: Fixed -->
- Rust: a line that changes two fields of a returned struct or error no longer reads
  `exposed` when the tests read only one of them. The finding names the changed field
  that no test reads (#22907).
