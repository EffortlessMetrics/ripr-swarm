<!-- section: Fixed -->
- Python: a changed constructor argument in a function that returns a new
  object no longer reads `exposed` from an assertion on a method or
  attribute that never reads that argument (`user.label() == "Ann"` for a
  changed `role=`) (#20390).
