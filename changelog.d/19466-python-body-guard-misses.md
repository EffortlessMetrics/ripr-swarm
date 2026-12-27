<!-- section: Fixed -->
- Python: the body-guard reading no longer lets a guard through because the
  test sets its environment variable only after the guard, sets a different
  variable, asserts under `contextlib.suppress` before leaving, or asserts in
  only one path of a nested platform branch. Such a test no longer credits an
  edit as `exposed` on its own (#19466).
