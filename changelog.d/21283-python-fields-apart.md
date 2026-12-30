<!-- section: Fixed -->
- Python: a changed constructor argument no longer reads `exposed` because a
  test checks another field of the object, one that a later line sets or that
  the class fills from something else. An assertion on the field the argument
  decides keeps its credit (#21283).
