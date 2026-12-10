<!-- section: Fixed -->
- The `ripr-check` Action no longer fails a manual (`workflow_dispatch`) or
  scheduled run on a feature branch, or a `merge_group` run, with "could not
  resolve a default base" after the default shallow checkout. A run on any
  ref other than the default branch with no pull request base now compares
  with the default branch, fetched and deepened as for a push to that
  branch (#17884).
