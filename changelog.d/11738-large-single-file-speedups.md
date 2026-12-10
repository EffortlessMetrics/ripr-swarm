<!-- section: Fixed -->
- `ripr check` no longer slows quadratically on a small change in one large
  Rust file. A one-line change in a file of 5,000 small functions took 41 s
  and now takes 2 s; one changed arm of a 20,000-arm `match` took about 60 s
  and now takes under 1 s; a file of 15,000 calls of one local
  `macro_rules!` wrapper took 80 s and now takes under 1 s. Findings are
  unchanged (#11738).
