<!-- section: Changed -->
- `ripr review-comments` and `ripr check` rank the tests related to a seam
  with less repeated work: whether a test's `assert_eq!` is a rebound macro
  is decided once per test assertion instead of once per seam, and the
  assertion's macro name is read without masking the whole assertion text
  when the text before `!` has no comment, string or attribute. On a 53-file
  ripr-swarm diff the changed-seam stage went from 95 s to 60 s of evidence
  work on a 4-core host; findings are unchanged (#16521).
