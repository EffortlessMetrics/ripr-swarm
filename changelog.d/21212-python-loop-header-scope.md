<!-- section: Fixed -->
- Python: when a change adds, removes or moves a `for` loop, a good test now
  counts for the other changed lines of that function. Before, every one of
  them read "cannot tell". A loop header that was replaced by another header
  keeps the old rule (#21212).
- Python: a test that passes an empty list through a local name no longer
  counts for lines inside a loop over that list (#21212).
