<!-- section: Added -->
- When ripr cannot tell whether a test reaches the boundary of a changed `<`,
  `<=`, `>` or `>=` comparison, the top finding of `ripr check` names the case,
  such as `age == max_age`, and how to check a test for it by hand (#20297).
