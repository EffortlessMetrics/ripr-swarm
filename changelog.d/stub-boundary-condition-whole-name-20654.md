<!-- section: Fixed -->
- `ripr agent stub` attaches a boundary condition (``choose `x` so that
  ...``) only to an input the boundary names as a whole identifier. A
  parameter whose name is merely a substring of the boundary text (`n` in
  `bound`) or equals a field after `.` (`cfg.limit`) now gets the plain
  ``choose `x` `` fill-in (#20654).
