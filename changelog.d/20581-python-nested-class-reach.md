<!-- section: Fixed -->
- Python: a method of a class written inside another class is no longer
  reported as having no test when a test builds the outer class, or calls one
  of its methods, and that runs the nested method. It reads `weakly_exposed`
  (#20581).
