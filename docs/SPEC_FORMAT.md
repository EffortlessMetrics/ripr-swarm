# Spec Format

Specs are behavior contracts for humans, tests, tools, and future agents. They
should be consistent enough to parse mechanically.

## Status Values

Allowed statuses:

- `proposed`
- `planned`
- `accepted`
- `deprecated`

A spec status records the document's normative disposition. It does not claim
that runtime behavior is implemented, evidence is current or sufficient,
support is promoted, or work is active. Those states belong to implementation
claims and PR-local slices, traceability and evidence, support authorities, and
live GitHub/worktree state respectively.

The following authorities remain separate:

| Concern | Authority |
| --- | --- |
| Legacy document identity and disposition | This Markdown document and this format contract |
| Requirement lifecycle and ancestry | The v2 dialect defined by #1667 |
| One-PR implementation claim | `ImplementationSliceV1` |
| Evidence and proof currentness | Traceability/evidence edges and exact receipts |
| Support claim | `docs/status/SUPPORT_TIERS.md` |
| Live work | GitHub issues/PRs/checks/reviews and the local worktree |
| Maintenance attention | Advisory reports and content-bound review receipts |

Specs do not expire because time passes or because their files remain
unchanged. If a contract is wrong, rejected, replaced, or retired, update, supersede, or
deprecate it explicitly. Review dates may be useful descriptive context, but
they do not determine spec validity or merge eligibility.

## Required Sections

Every spec in `docs/specs/RIPR-SPEC-*.md` must include:

- `Status: ...`
- `## Problem`
- `## Behavior`
- `## Required Evidence`
- `## Non-Goals`
- `## Acceptance Examples`
- `## Test Mapping`
- `## Implementation Mapping`
- `## Metrics`

Accepted specs should have concrete acceptance examples and at least one current
or planned test mapping. Planned specs may point at planned tests and planned
modules, but they still need the same sections so agents can reason over the
gap.

An accepted contract may have no existing evidence yet. In that case, its
`## Test Mapping` can declare explicit obligations in the existing Markdown form:

```text
Planned tests:

- `boundary_disclosure_is_not_promoted`
```

`check-traceability` recognizes an unindented nonempty named bullet under an
unindented `Planned tests:` label
in that section as a planned mapping and reports it as advisory. Empty labels,
placeholder items (including generic instructions such as `Add tests`), comments,
and fenced or indented examples do not satisfy this obligation. A level-one or
level-two heading ends the `## Test Mapping` section.
Keep future references out of the manifest's current `tests` and `fixtures`
arrays until their files exist; all registered current paths still must exist,
and `::symbol` resolution remains advisory. This does not claim implementation,
execution, evidence sufficiency, or support promotion and adds no manifest field.
The maintenance report separately observes mapping-content presence; it is an
advisory attention reader, not the traceability gate's qualified recognizer.

## IDs

Spec filenames and titles use stable IDs:

```text
docs/specs/RIPR-SPEC-0004-predicate-boundary-activation.md
# RIPR-SPEC-0004: Predicate Boundary Activation
```

Use these IDs in tests, fixtures, traceability entries, metrics, and PR
summaries when behavior changes.

Before adding a new spec, ask the repo for the next live ID:

```bash
cargo xtask specs next
```

Spec IDs are source-of-truth identifiers, not generated runtime counts. The
helper only prevents stale numbering assumptions; humans still author the spec
contract.

## Addenda

A spec that many pull requests extend is a shared file. Each pull request that
appends a sentence to the same numbered rule conflicts with every other one
that does, although the rules they add are independent. In the measurement
recorded on #20594, `RIPR-SPEC-0238` was edited by 83 pull requests merged
between 2026-12-10 and 2026-12-24 and was the conflicting file in 48 merges of
`main`.

An addendum carries new rule text in a file of its own:

```text
docs/specs/RIPR-SPEC-NNNN.d/<pr-or-issue>-<slug>.md
```

- The directory is named after the spec it extends, and that spec must exist.
  Only addendum files go in it: no README, no subdirectory.
- The file name is the pull request or issue number, a hyphen and a short
  lowercase slug. Pick a slug no other pull request for that issue uses.
- The first line is `# RIPR-SPEC-NNNN addendum: <what changes>`.
- The body is normative and has the same force as the spec. Say which rule or
  section of the spec it adds to or narrows, by its number or heading, and
  cite the issue.
- An addendum has no `Status:` line and no required sections. It takes the
  status of its spec, and it is not listed in the spec index.

Use an addendum when a change adds a case to a rule of an existing spec or
narrows one. An addendum never contradicts the spec or another addendum: a
change that replaces or removes a rule edits the spec, and when two addenda
would disagree the later pull request edits the earlier addendum instead of
adding its own. A new behavior contract with its own acceptance examples is
still a new spec.

Acceptance examples, Test Mapping and Implementation Mapping stay in the spec
file. The verdict-corpus coverage report and `cargo xtask specs source-links`
read only that file, so an example written in an addendum is not counted.
Tests, fixtures and traceability entries cite the spec ID as before.

Read a spec together with the files in its `.d` directory. A spec review
(`cargo xtask specs close`, `specs maintenance`) digests the spec and its
addenda together, so adding or changing an addendum reopens a closed review of
that spec. When a spec is next revised as a whole, its addenda may be folded
into it and deleted in that same pull request.

## Checks

Run:

```bash
cargo xtask check-spec-format
cargo xtask check-spec-numbering
```

`check-spec-format` also refuses a malformed addendum: a directory under
`docs/specs` that is not `RIPR-SPEC-NNNN.d`, one whose spec does not exist, a
file name outside the pattern above, a first line that does not name the spec,
and an addendum with no text under its title.

The format check is a deterministic validation of the candidate repository
state. It verifies required sections, status values, and title/filename ID
consistency without consulting wall-clock time, filesystem modification time,
or Git history. The numbering guard verifies that every spec file appears in
the spec index (`docs/specs/README.md` or a row fragment under
`docs/spec-index.d/`) and that traceability/capability surfaces do not
reference missing spec IDs.

A PR that adds a spec puts its one index row in
`docs/spec-index.d/RIPR-SPEC-NNNN.md` (the same three-column row the README
table uses: spec link, status, topic) instead of appending to the README table,
so two PRs that each add a spec do not conflict on the README tail. The link
target is relative to the fragment, `../specs/<spec file>`. The file name must
be the spec ID, and the fragment may name only that ID; the numbering guard
fails a misnamed or mixed fragment.

A PR registers its tests, fixtures, code, outputs and metrics in a file of its
own under `.ripr/traceability.d/`. `[[extend]]` with a behavior `id` adds array
items to that behavior, and a `[[behavior]]` entry registers a new spec. The
checker folds the fragments into `.ripr/traceability.toml` before it validates,
and an `[[extend]]` that names no behavior fails. Fragments exist so parallel
PRs do not append to the same shared arrays and conflict.

For a spec-only registration, give each semantic example under `## Acceptance
Examples` a stable HTML anchor, such as `<a id="intent-negative-skipped-test"></a>`.
List each anchor and its state as a space-separated string in the behavior's
`semantic_intent` array. Positive and negative examples use `planned_fixture`,
explicit non-claims use `intent-non-claim-… not_proven`, and inapplicable cases
use `intent-not-applicable-… not_applicable`. The behavior ID and anchor identify
the case across file moves. Missing and stale mappings fail validation.

Keep current code and fixture arrays empty for these registrations. List any
document-format tests in both `tests` and `spec_format_only` so existing readers
retain their references. An `implemented_fixture` claim requires separate runtime
qualification. A registration cannot grant it.

A PR registers a new document artifact (spec, proposal, plan) in `policy/doc-artifacts.d/<id>.toml`, one or more `[[artifact]]` entries with the same fields as `policy/doc-artifacts.toml`. `check-doc-artifacts` reads the fragments after the main ledger, in file-name order, and names the fragment file in any violation. A fragment must not set `schema_version`, and only an absent directory is optional (#9859).
