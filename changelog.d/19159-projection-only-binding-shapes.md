<!-- section: Fixed -->
- Rust: a call that lends the receiver to code `ripr` cannot follow is no longer
  confirmed by an equality that reads one part of the receiver through a free
  helper (`history_of(&s)`), a shadowed `let`, or a tuple `let`. The same read
  written directly was already refused (#19159).
