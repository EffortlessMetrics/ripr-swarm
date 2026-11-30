<!-- section: Fixed -->
- `ripr pilot --format json` and the saved `pilot-summary.json` no longer give
  a runnable `next.repair_command` when that repair start would refuse because
  tracked production files, or the selected inline test target, are
  uncommitted. `next.repair_command` is then `null`. A new
  `next.repair_start_premise` object gives the `state`: `no_known_block`,
  `commit_required`, `path_commit_unsafe`, `start_withheld`,
  `premise_unknown` or `not_observed`. For `commit_required` it also lists the
  files, the shared `git -C <root> --literal-pathspecs commit ...` command and
  the withheld start. When a file that commit would name (the selected inline
  test target or another dirty production file) has staged changes its
  working copy does not carry (including a staged `--chmod`), or is
  untracked, no surface prints the commit (it would replace the staged
  changes, or fail) or a runnable start; pilot names the files and a
  read-only `git ... diff --cached` or `git ... status` instead. An
  intent-to-add file (`git add -N`) can still take the commit. The terminal,
  the Markdown summary and the JSON read one observation of the premise. A premise that could not be read is never
  reported as unblocked, and `no_known_block` is not a clean claim: dirty test
  files, symlinks, oversized and unreadable files are left to the start's own
  check. No-route and timeout summaries are byte-identical; a summary with a
  repair start gains the `next.repair_start_premise` object and otherwise
  keeps its fields. `ripr agent status` never offers a withheld start; it
  repeats pilot's reason instead. The schema version stays `0.4` (#16409).
