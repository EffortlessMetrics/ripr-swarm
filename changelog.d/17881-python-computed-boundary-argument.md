<!-- section: Fixed -->
- Python: an argument a test computes from integers it spells out, such as
  `clamp(x + 2)` after `x = 3`, is now read as its value. A changed boundary
  the computed input never reaches no longer reads `exposed` while the test
  still passes, and a computed input that sits on the boundary keeps its
  credit (#17881).
