<!-- section: Changed -->
- `commands.md`, the workflow file that `ripr repair` and `ripr agent start` write for an agent, no longer prints every command a second time under `Missing Inputs`. Each file that did not exist yet now names the step above that writes it, and the list says it dates from when `commands.md` was written (#20589).
- The human repair brief states its limits in plain words instead of internal ones, and `ripr agent review-summary` says once, not three times, that there is nothing to review yet. JSON is unchanged (#20589).
