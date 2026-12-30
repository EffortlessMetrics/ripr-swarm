<!-- section: Fixed -->
- The pull request summary comment, the job summary and the inline review say
  how many findings RIPR left out at its item limit, and no longer present the
  ones they list as the total: the count reads "At least 10 changed-behavior
  spots" and one line adds "5 more findings" that are in no report. The inline
  review names the report files by their path in the `ripr-reports` artifact
  instead of the runner's `target/` path. `comment-publish-plan.json` gains the
  optional `summary.cap_omitted_seams` and `summary.unevaluated_seams` (#20325).
