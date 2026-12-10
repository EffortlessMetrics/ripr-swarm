<!-- section: Internal / CI -->
- `cargo xtask mutation-spot-check` removes the test files a mutmut run left
  out with `--ignore=<path>` from the scratch copy ripr checks and records
  them as `mutation_tool.scratch_removed_tests`, so survivors are no longer
  scored against tests the run never executed. (#18926)
