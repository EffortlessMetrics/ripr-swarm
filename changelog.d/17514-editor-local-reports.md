<!-- section: Fixed -->
- The editor server uses a saved report only when a command in this checkout
  wrote it. A gap report or first-action report that Git tracks adds no
  diagnostic, hover or repair packet; the server names the reason,
  `tracked_by_git`, and the command that stops tracking it (#17514).
