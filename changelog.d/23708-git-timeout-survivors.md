<!-- section: Fixed -->
- A `git` session that ripr abandons on an error now also ends the processes
  behind a `git` wrapper script, and tests now require that `ripr doctor`,
  `ripr check` and an MCP refresh leave no Git process running after a
  timeout. The timeout itself was fixed by the wrapper change for #20786; a
  build without it leaves the blocked `git status` running for ever (#23708).
