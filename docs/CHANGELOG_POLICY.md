# Changelog Policy

The root changelog records repository-level changes that future contributors,
users, and agents need to notice.

## Where Entries Go

Add one fragment file under `changelog.d/` per PR instead of editing
`CHANGELOG.md` directly. Many PRs adding an entry to the same `Unreleased`
section conflicted with each other on every merge; separate files do not.
`changelog.d/README.md` has the file name, format, and the fold step at the
release cut. Entries already in `CHANGELOG.md` stay there.

## What To Include

Add an entry for:

- user-visible CLI behavior
- JSON, context, GitHub, SARIF, or LSP output changes
- config changes
- release or packaging changes
- documentation-system changes
- architecture or roadmap decisions that affect future PRs
- known compatibility notes

Do not add entries for:

- purely mechanical formatting
- internal refactors with no behavior, API, output, or workflow impact
- dependency bumps with no user-visible effect, unless they affect MSRV,
  packaging, or security

## Sections

Use these headings when relevant:

- `Added`
- `Changed`
- `Deprecated`
- `Removed`
- `Fixed`
- `Security`
- `Docs`
- `Internal / CI`

`Internal / CI` is for contributor-only corpus case counts, xtask/CI plumbing,
and fixture-registry bookkeeping. Do not file that class under `Added`,
`Changed`, or `Fixed`. Analyzer behavior that a corpus case happens to exercise
stays in the user-facing section that describes the behavior. Generated
`ripr init --ci` workflow notes stay user-facing. At the release cut, fold
`Internal / CI` fragments into a short rolled-up summary under that heading
rather than one bullet per case batch.

`check-changelog-fragments` enforces two parts of this (#11815). An entry that
opens with a backticked `cargo xtask` command, `.github/` workflow, `policy/`
file, `AGENTS.md`, `CLAUDE.md`, or a maintainer doc (`docs/CI.md`,
`docs/CLIPPY_POLICY.md`, `docs/IMPLEMENTATION_PLAN.md`, `docs/MERGE_FLOW.md`,
`docs/POLICY_ALLOWLISTS.md`) belongs under `Internal / CI`, as do `Verdict
corpus:` and `Repo ops:` entries. And an entry whose text, with whitespace
collapsed, equals another fragment or Unreleased entry fails. Near duplicates
and superseded claims are not checked; a reviewer reads those.

## Retiring A `ripr.toml` Key

Teams commit `ripr.toml` as reviewed policy, and every config table rejects
unknown keys. A key that is renamed or removed without notice therefore turns
every existing config into a load failure on the first run after an upgrade.
Retire a key in this order (#7453):

1. In the release that renames a key within a table, register the exact table
   path, old and replacement spellings, and first deprecated and retired minor
   releases in `crates/ripr/src/config/deprecation.rs`. File the change under
   `Deprecated`.
2. Keep the old spelling working for at least one minor release. During that
   window the loader validates its value as the replacement key, and
   `ripr check`, `ripr config validate` and `ripr doctor` name the replacement and retirement release.
   If both spellings appear, the user must remove the old one. A key deprecated
   in `0.12.0` can be retired no earlier than `0.13.0`.
3. At retirement, keep the entry so the load error names the release and the
   replacement. For an outright removal the retirement entry tells the user
   to remove the key. File the retirement under `Removed`.

The shipped registry is empty. No released key has been renamed or removed.

## Static Language

Changelog entries for static analysis behavior should use conservative exposure
language. Do not describe static findings as proving tests, killing mutants, or
showing survivors.
