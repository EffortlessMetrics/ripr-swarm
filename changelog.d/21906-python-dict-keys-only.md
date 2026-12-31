<!-- section: Fixed -->
- Python no longer reads a comparison of only the keys of a returned dict
  (`list(info(2))`, `set(info(2))`, `sorted(r)`, `info(2).keys()`) as
  `exposed` for a changed value (#21906).
