<!-- section: Fixed -->
- Python: when the test a repair card suggests always leaves early before its assertion (`if not self.enabled: return` with `enabled = False`), the card and the next step now name that exit and say the assertions after it never run, instead of asking to strengthen an assertion the test already holds (#19498).
