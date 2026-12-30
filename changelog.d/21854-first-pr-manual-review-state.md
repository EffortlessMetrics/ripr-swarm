<!-- section: Fixed -->

- `ripr first-pr` records `manual_review` / `manual_review_needed` when a finished chain only needs a person to inspect a changed-line finding with no machine repair start; `first-pr --check` succeeds for that state instead of treating it as missing artifacts, and the VS Code status shows the finding and the next command (#21854).
