<!-- section: Changed -->
- In a GitLab merge-request pipeline, a bare `ripr check` whose default base is
  not the merge request's target branch (`CI_MERGE_REQUEST_TARGET_BRANCH_NAME`)
  now prints the same stderr note as a GitHub Actions pull-request job, naming
  `ripr check --base origin/<branch>`. The default base itself is unchanged
  (#18115).
