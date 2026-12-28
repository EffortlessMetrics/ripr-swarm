<!-- section: Fixed -->
- Python: when a comparison is reversed (`n < 5` to `n >= 5`) above an arm that
  reassigns `n`, below no guard or guards the analysis can follow, a call whose
  result no exact assertion checks no longer counts as testing it, and a table
  passed as `f(*args)` that catches the edit clears the finding again (#22123).
