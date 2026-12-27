<!-- section: Internal / CI -->
- A change that extends a rule of an existing spec can go in a file of its
  own, `docs/specs/RIPR-SPEC-NNNN.d/<pr-or-issue>-<slug>.md`, so independent
  pull requests stop conflicting on the same spec paragraph;
  `check-spec-format` checks the shape (#20594).
