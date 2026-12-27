<!-- section: Fixed -->
- `ripr review-comments` reads `--base` and `--head` once, when the run
  starts, and uses those commits for the diff, the changed-test reading, the
  run receipt and the canonical-delta check. A branch that moves during the
  run no longer gives guidance for one commit the causal fields of a delta
  recorded for another (#18667).
