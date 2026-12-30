<!-- section: Fixed -->
- Python: keyword arguments a parametrized test passes as `**kwargs` from a
  column of dict literals are now read at a changed boundary, so a case such
  as `{"max_items": 1}` can earn `exposed` instead of `weakly_exposed`
  (#21647).
