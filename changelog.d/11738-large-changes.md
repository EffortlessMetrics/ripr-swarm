<!-- section: Fixed -->
- `ripr check` is faster on a change of hundreds of lines in one Python file or
  one TypeScript function (#11738).
- `ripr check` no longer overlooks a later `raise` in a Python function whose
  last word ends in a letter such as `é` (#11738).
