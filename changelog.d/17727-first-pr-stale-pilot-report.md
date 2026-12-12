<!-- section: Fixed -->
- `ripr first-pr` no longer builds the gap ledger from a `ripr pilot` report
  written for an earlier commit. After `pilot`, a repair and a commit, it
  named pilot's pre-repair `target/ripr/pilot/repo-exposure.json` as the
  ledger input, so the ledger listed the repaired gap as repairable. The
  pilot report is now reused only while the commit it recorded is the current
  `HEAD`; otherwise first-pr asks for a fresh repo-exposure report (#17727).
