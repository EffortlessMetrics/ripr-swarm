<!-- section: Fixed -->
- Python: a changed error message no longer reads `exposed` when the `match=`
  or `assertRaisesRegex` pattern comes from a parametrize column, a local or a
  module constant and fits the old and the new message alike (#21881). A table
  with a row that tells the two messages apart keeps the credit.
