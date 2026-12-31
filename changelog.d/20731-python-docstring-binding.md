<!-- section: Fixed -->
- Python: a docstring line such as `depth : Optional[int]` is no longer read
  as an assignment to the parameter, which could turn a changed boundary no
  test reaches into `exposed` (#20731).
