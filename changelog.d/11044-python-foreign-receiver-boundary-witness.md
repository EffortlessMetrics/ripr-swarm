<!-- section: Fixed -->
- Python: a test that passes the changed boundary value to a same-named method
  of another class (`Other().check(3)`) no longer makes the owner's boundary
  change read `exposed`. That call never runs the owner, so the finding stays
  `weakly_exposed` and names the missing owner input (#11044).
