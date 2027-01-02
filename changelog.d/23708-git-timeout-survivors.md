<!-- section: Fixed -->
- On Unix, a `git` session that ripr abandons on an error now also ends the
  processes behind a `git` wrapper script, as a timed-out Git call already
  did since the wrapper change for #20786 (#23708).
