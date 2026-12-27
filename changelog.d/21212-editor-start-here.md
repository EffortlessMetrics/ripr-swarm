<!-- section: Changed -->

- Editor: ripr now points at the same finding `ripr check` starts with. The note on a file with hidden findings sits on that line instead of the topmost changed line, the VS Code status says which file and line to look at first, and with `ripr.diagnosticProfile` set to `full`, findings about removed code no longer appear above current ones in the Problems list (#21212).
