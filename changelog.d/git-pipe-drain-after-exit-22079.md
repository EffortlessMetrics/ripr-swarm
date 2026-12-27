<!-- section: Fixed -->
- A Git call that exited on its own no longer waits without limit when a helper
  still holds its output pipes. Post-exit draining now respects whatever remains
  of `--git-timeout`, so a wrapper that backgrounds a long sleep cannot stretch
  a check past the configured Git deadline (#22079).