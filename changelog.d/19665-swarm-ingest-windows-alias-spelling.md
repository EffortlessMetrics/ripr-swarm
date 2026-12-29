<!-- section: Fixed -->
- `ripr swarm ingest` resolves an existing absolute edited path against the
  filesystem on Windows as well: the canonical form `canonicalize` returns
  there carries the verbatim prefix with backslash separators, which the guard
  read as no absolute path and replaced with the typed spelling, so an edit to
  a forbidden file spelled through an 8.3 short name, a junction or a trailing
  dot passed as outside the root instead of as a forbidden edit (#19665).
