<!-- section: Changed -->
- On a Python, TypeScript or JavaScript finding with no repair start,
  `ripr check` no longer says the spot list "covers Rust files only" and
  calls it a terminal state. Those languages can start from a gap
  (`ripr agent repair --gap-id`), so the line now says ripr has no startable
  repair packet for the finding yet and points to the manual route (#17401).
