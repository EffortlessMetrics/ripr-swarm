# Placing a change so independent PRs do not conflict

Use this when a change adds a test, a helper, a table row, a spec rule or a
bookkeeping entry. A conflict with `main` costs a merge of `main`, a review of
the new head and another qualification run, and it removes a queued entry
from the merge queue.

The measurement behind these rules is in
[#20594](https://github.com/EffortlessMetrics/ripr-swarm/issues/20594): of the
1,030 pull requests merged between 2026-12-10 and 2026-12-24, 456 had to
resolve at least one conflicting merge of `main`. In a sample of 250 of those
merges, about four in ten of the conflicting hunks in Rust files were two pull
requests inserting at the same place, with nothing changed underneath.

GitHub's server-side merge ignores `.gitattributes` merge drivers, so
`merge=union` does not help
([#19099](https://github.com/EffortlessMetrics/ripr-swarm/issues/19099)).

## Do not insert where everyone inserts

- Do not add a test, a helper, a constant or a table row at the end of a
  shared file or list. Put it next to the item it is most closely related to:
  a test beside the other tests of the same function, a row beside the rows
  for the same construct. Two pull requests then conflict only when they
  touch the same neighbourhood, which is a real interaction.
- Declare a new module under the module that uses it, and a new module's
  tests in `<module>/tests.rs`, not in a language root's module list
  ([#19099](https://github.com/EffortlessMetrics/ripr-swarm/issues/19099)).
  A module that several siblings import through the root's re-exports still
  gets a root list line.
- In a spec, a case added to an existing rule, or a narrowing of one, goes in
  an addendum file (see the table below), not in the rule's own sentence.
  Extending the sentence re-wraps the paragraph, and every other pull request
  that edits that paragraph then conflicts on all of its lines. A change that
  replaces or removes a rule, or touches an acceptance example, still edits the
  spec. A new rule of an existing spec gets its own paragraph or subsection
  there; a new behaviour contract with its own acceptance examples is a new
  spec ([format](../SPEC_FORMAT.md#addenda)).
- Before adding a parameter to a function that many open pull requests call
  or extend, look for the argument struct it already takes and add a field
  there. Each pull request that appends a positional argument to the same
  signature conflicts with every other one at every call site.

## Entries that have their own file

Write each of these as a new file. Do not add to the shared file beside it.

| entry | where it goes | shared file to leave alone |
|---|---|---|
| reason for a golden bless | written by `cargo xtask goldens bless` to `fixtures/<name>/expected/bless-log/` | `fixtures/<name>/expected/CHANGELOG.md` |
| changelog entry | `changelog.d/<pr-or-issue>-<slug>.md`, with a slug no other pull request for that issue uses | `CHANGELOG.md` |
| honesty-corpus case | `fixtures/evidence-promotion-honesty-corpus/cases/<issue>-<slug>.json` | the `cases` array of `corpus.json` |
| case added to a spec rule | `docs/specs/RIPR-SPEC-NNNN.d/<pr-or-issue>-<slug>.md`, first line `# RIPR-SPEC-NNNN addendum: <what changes>` ([format](../SPEC_FORMAT.md#addenda)) | the rule's paragraph in `docs/specs/RIPR-SPEC-NNNN-*.md` |
| traceability entry | `.ripr/traceability.d/` | `.ripr/traceability.toml` |
| process-spawn allowance | `policy/process_allowlist.d/` | `policy/process_allowlist.txt` |
| Python repair-card pin | `fixtures/<name>/repair_cards.toml` | none |

When a merge of `main` conflicts in a legacy
`fixtures/<name>/expected/CHANGELOG.md`, take `main`'s side of that file and
of that fixture's blessed outputs, then run the bless again. The steps are in
[fixtures/README.md](../../fixtures/README.md).

## Numbers that do not need to move

- `PYTHON_FILE_FACT_SCHEMA_VERSION` and `TYPESCRIPT_FILE_FACT_SCHEMA_VERSION`
  stay as they are when a fact field is added, renamed or retyped. An entry is
  served only to a build with the same build identity. The comment on each
  constant says what does need a new number.
- A seam-cache generation (`CACHE_SCHEMA_VERSION` and its sharded twin) moves
  only when the on-disk shape changes, never for an extraction or
  classification change alone
  ([#6852](https://github.com/EffortlessMetrics/ripr-swarm/issues/6852)). When
  it must move, it moves one pull request at a time: take the next number from
  current `main` right before requesting qualification, and enqueue right
  after the final review of the green head.

## Before enqueueing

- When two of your own pull requests touch the same file, test-merge them
  (`git merge-tree --write-tree <head A> <head B>`). If they conflict, enqueue
  one and hold the other until it lands. A local merge applies the
  `merge=union` lines of `.gitattributes` and GitHub does not, so a clean
  local result for `CHANGELOG.md`, `docs/LEARNINGS.md` or
  `.ripr/traceability.toml` proves nothing: check those three by diff.
- A wording change that re-blesses many goldens goes stale when `main` adds a
  fixture printing the old wording. Search the merged head for the old text
  before every enqueue.
