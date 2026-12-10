<!-- section: Fixed -->
- The CI job summary and the PR summary comment now count only findings
  placed on a changed line as changed-behavior spots in the pull request.
  Before, they also counted spots in unchanged code and could print "...and
  N more" without naming the finding on the changed line. Findings in
  unchanged code are now counted separately as "Repository context outside
  the changed lines", and items without a verified changed-line placement
  are named as such instead of reading as a clean result. A changed-line
  finding that ripr withholds from automated repair as a static limitation
  appears as "Changed-line findings requiring manual review", and the CI
  packet emits a notice annotation at that line. For such a finding, or for
  review evidence that is unplaced or incomplete, `ripr first-pr` now says to
  inspect the changed behavior and its tests instead of reporting no
  actionable gap. In review-comments JSON, `suppressed[]` rows gain `owner`
  and `on_changed_line`, and every comment states `language_status:
  "advisory"` (a comment with related tests used to say `preview_advisory`)
  (#17330).
