<!-- section: Fixed -->
- VS Code: commands run at the cursor now answer truthfully. `Copy Context` on a
  line with no finding names the lines that have one, with a button to go there,
  instead of "ripr context failed". `Copy Repair Packet at Cursor` names the
  "Start repair: copy repair command" action when the line offers it. The
  targeted-test, agent and related-test commands run what the cursor line's
  Quick Fix or CodeLens offers, or say that the line offers none (#20417).
