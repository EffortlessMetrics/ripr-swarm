<!-- section: Fixed -->
- `ripr continue` (and `ripr agent repair --phase after`) run with no test
  edit in place no longer says "earlier edits did not move the gap, so the
  discriminator may be wrong", and the refusal that spends the retry budget no
  longer says to "set the failed edits aside". Both now say that the repository
  is as the before phase left it and that the edit comes first. The refusal
  still counts toward the five-refusal budget (#15266).
