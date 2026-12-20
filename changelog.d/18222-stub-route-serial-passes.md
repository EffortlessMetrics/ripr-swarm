<!-- section: Fixed -->
- `ripr check` no longer runs two whole-workspace passes on one thread: the
  identifier-mention count is built per file in parallel, and the owner-side
  non-returning macro scan is primed in parallel before classification
  instead of by the first worker that needs it while the others wait. A cold
  polkadot-sdk check dropped from about 40.3 s to 38.5 s, with identical
  output (#18222).
