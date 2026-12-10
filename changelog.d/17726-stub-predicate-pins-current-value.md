<!-- section: Fixed -->
- `ripr agent stub` for a changed predicate now asks for the value the
  changed code returns now, the same rule as the repair card and the
  `ripr init --agents` block. It used to ask for the pre-change value, which
  makes the new test fail against the working tree. (#17726)
