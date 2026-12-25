<!-- section: Fixed -->
- Python: changing an error message kept in a local (`msg = "..."`, then
  `raise ValueError(msg)`) is no longer `exposed` because a test checks a
  returned value. The finding asks for an assertion on the exception, without
  a repair card (#20284).
