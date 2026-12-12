<!-- section: Fixed -->
- `ripr check` now refuses a repeated `--base`, `--diff`,
  `--candidate-tree`, `--candidate-base`, `--gap-ledger`, `--perl-facts`,
  `--suppression-policy` or `--write-artifact` with a different value
  (exit 2, naming both values) instead of silently using the last one, the
  rule `--root` already follows. An identical repeat is still accepted, and
  `--mode`, `--timeout` and `--git-timeout` keep last-wins (#17579).
