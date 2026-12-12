<!-- section: Fixed -->
- TypeScript and Python preview findings whose only related test is a
  heuristic match no longer say "no related test reaches
  the changed owner". The reach stage now carries the
  `heuristic_related_test_only` cap, "the related-test link is heuristic
  only", in JSON, `Why capped` text and the evidence stage rows.
  Classifications are unchanged (#16963).
