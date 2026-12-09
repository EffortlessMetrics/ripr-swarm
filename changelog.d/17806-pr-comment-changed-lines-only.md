<!-- section: Fixed -->
- The generated workflow's PR summary comment and the job-summary headline
  now judge only the changed lines. Seams in unchanged code near the change
  no longer make the comment appear or stop a clean result; when shown, they
  are one plain line after the findings ("RIPR also noted N spots in unchanged
  code near this change"). A review-comments item cap filled only by such
  seams is no longer reported as a bounded findings document:
  `analysis_scope.cap_omitted_seams_may_include_changed_lines` (new, present
  with a nonzero `cap_omitted_seams`) says whether the cap could have dropped a
  changed-line seam, and the incomplete-list note is reworded in plain terms
  (#17806).
