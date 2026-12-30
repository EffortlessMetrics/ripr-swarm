<!-- section: Fixed -->
- With the `full` diagnostic profile, the editor shows the findings `ripr check`
  puts first when a change has more than fit, and room for about 200 instead of
  25. Before, an internal id decided, so the top finding could be missing.
- On a change too large for one run, `ripr: Show Status` in VS Code names the
  finding to look at first, as it does on other changes.
