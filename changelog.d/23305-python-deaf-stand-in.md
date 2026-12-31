<!-- section: Fixed -->
- Python: a changed argument no longer reads as noticed when the test passes a
  mock, lambda or local function that gives the same answer whatever it is
  called with, or checks only that a mock was called (#23305, #23232).
