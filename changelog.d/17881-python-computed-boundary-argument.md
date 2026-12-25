<!-- section: Fixed -->
- Python: an argument a test computes from its own integer locals, such as
  `clamp(x - 2)` after `x = 1`, is now read as its value. A computed input on
  the changed boundary reads `exposed`, as the spelled-out value does, and one
  off the boundary is named in the finding (#17881).
