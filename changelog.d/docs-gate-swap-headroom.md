<!-- section: Internal / CI -->
- The docs-only queue job adds the same 8 GB swap file as the other `ripr` test
  builds before it compiles anything. Three docs-only queue entries lost their
  hosted runner in that compile on 2026-12-25 and 2026-12-26 (#15935).
