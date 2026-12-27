<!-- section: Internal / CI -->
- CI: merge runs give up on a git download after 30 silent seconds and try again. Before, one hung download could fail a queued PR's required check and stop every merge run behind it (#17438).
