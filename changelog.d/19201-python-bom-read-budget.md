<!-- section: Fixed -->
- Python: a byte-order mark now counts against the workspace read budget, so
  BOM-prefixed files can no longer push the total read past it (#19201).
