<!-- section: Fixed -->
- The canonical PR comparison no longer reads `weakened_by_change` (or any
  other oracle-strength relation) from a seam whose `related_tests` list was
  capped with no strong row visible. A strong test past the cap is not in the
  snapshot, so the row is `comparison_unknown` (#19196).
