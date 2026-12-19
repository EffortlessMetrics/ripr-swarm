<!-- section: Changed -->
- `Usage:` lines in command help wrap at 80 columns. About 60 forms (for
  example `ripr reports index`, `ripr policy readiness`, `ripr pr-review
  front-panel` and `ripr context`) ran up to 364 columns on one line; they now
  continue on indented lines under the command name. A line that is one
  bracketed choice group, such as `ripr pr-ledger record`'s `(--gate PATH|...)`,
  can still run past 80 columns. Typo suggestions, the `ripr help --json` flag
  lists and the per-leaf help pages read the wrapped lines (#17342).
