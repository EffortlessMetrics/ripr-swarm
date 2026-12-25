<!-- section: Fixed -->
- Python: an edit in a plain method, such as `x > self.limit` to
  `x >= self.limit`, no longer reads `exposed` when every tested object and
  argument gives the same result with both versions, as
  `assert Cart(1000).big(3) is False` does. ripr builds the object the way
  the test does and names the call (#21365).
