<!-- section: Added -->
- `ripr check` lists the boundary cases of changed `<`, `<=`, `>` and `>=`
  comparisons whose tests it cannot judge, such as `age == max_age`, hidden
  findings included, and says how to check such a test by hand (#20297).
