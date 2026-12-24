<!-- section: Fixed -->
- Python: an exact boundary test now clears a changed condition that follows
  earlier `if ...: return` or `raise` guards when its arm reassigns the compared
  parameter, and a test away from the boundary, or one a guard sends away, no
  longer counts as testing it (#20517).
