<!-- section: Fixed -->
- Python: a clamp such as `if n > top: return top` no longer asks for a test at `n == top`, and `ripr continue` no longer calls its gap closed because of one. Both sides return the same number there, so the test passes with or without the clamp (#21910).
