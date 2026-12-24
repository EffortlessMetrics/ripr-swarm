<!-- section: Fixed -->
- `repo-sarif` and `repo-sarif-compact` now say when a root without Rust source
  holds TypeScript, JavaScript or Python files that repo formats do not analyze.
  The run carries a warning notification and a limitation with the command that
  does analyze them. Code scanning used to show such a root as a clean run.
  (#20511)
