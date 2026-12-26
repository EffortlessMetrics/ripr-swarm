<!-- section: Fixed -->
- The pull request summary comment and the job summary no longer count a
  changed line RIPR has no test to suggest for (a static limitation) as a
  "changed-behavior spot where the tests may not notice a wrong result", and no
  longer print a missing check for it. Those lines are counted apart
  ("RIPR has no test to suggest for N changed-behavior spots"), with the first
  one named, and the result is still not called clean (#20318).
- The pull request summary comment and the job summary say that a report
  "does not record whether the analysis completed", and name `--check-output`,
  when `ripr review-comments` ran without it. They used to say the analysis
  "did not complete or its report is unreadable", which was false. An analysis
  that did not complete and an unreadable report now each get their own
  sentence (#20520).
