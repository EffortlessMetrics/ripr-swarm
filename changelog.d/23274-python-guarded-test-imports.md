<!-- section: Fixed -->
- A Python test file that imports the changed module inside `try`, `if` or
  `with` (`try: from pkg import core` / `except ImportError: core = None`) now
  counts like one with a plain import, instead of "no test path". (#23274)
