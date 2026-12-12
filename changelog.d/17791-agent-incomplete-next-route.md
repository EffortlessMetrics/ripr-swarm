<!-- section: Fixed -->
- `ripr check --format agent` on a partial (incomplete) run, for example a diff over the line budget,
  now prints `next=` with the `ripr explain` drill-in for the same finding the
  human `Next:` and the JSON `canonical_next_action` name, instead of ending
  at `stop=analysis incomplete` with no route (#17791).
