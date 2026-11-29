<!-- section: Internal / CI -->
- `cargo xtask` now reports the workspace version, routes catalog-known
  command informational requests to help before command bodies execute while
  preserving richer command-owned help, and rejects trailing arguments on the
  no-argument publish commands instead of touching publish receipts (#16549,
  #16559, #16566).
