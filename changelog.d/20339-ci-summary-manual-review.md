<!-- section: Fixed -->
- The CI job summary no longer says `Start-here packet: blocked` when the
  analysis ran and no finding comes with a ready repair. It says
  `manual review needed`, gives the reason, and prints the command that the
  reason refers to. `blocked` stays for a packet that could not be composed
  (#20339).
