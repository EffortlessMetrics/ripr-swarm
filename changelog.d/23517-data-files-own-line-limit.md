<!-- section: Fixed -->
- `ripr check` no longer refuses a small source change because the same diff changes more than 100,000 lines of JSON, lockfiles or other files it does not analyze. Those files now share a limit of their own, 10 times `RIPR_MAX_DIFF_CHANGED_LINES` (#23517).
