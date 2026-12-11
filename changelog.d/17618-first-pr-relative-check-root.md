<!-- section: Fixed -->
- `ripr first-pr --check-output` given a check JSON written by plain
  `ripr check --format json` (root recorded as `.`) now says the root is
  relative and prints a recovery that works: a fresh `ripr check` with the
  absolute root, written into first-pr's output directory, then the same
  first-pr on it. It used to print a `--format human-full` command, which
  cannot be passed back to `--check-output` (#17618).
