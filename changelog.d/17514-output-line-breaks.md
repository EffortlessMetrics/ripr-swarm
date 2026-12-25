<!-- section: Security -->
- A line break or other control character in a file name or test title no
  longer starts a new line in `ripr check`, `explain`, `repair`, `continue`,
  `status` or `pilot` reports, or in printed commands. Finding and gap ids
  percent-encode such a character from the path (`%0A`), so ids for these files
  change; ids for ordinary names do not (#17514).
