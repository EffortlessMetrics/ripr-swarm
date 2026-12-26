# Release

This document is the release checklist for publishing `ripr`.

## Release identity (read this first)

Two repositories, two different authorities (#24, #2025):

```text
ripr-swarm              = development trunk and no-publish rehearsal authority
EffortlessMetrics/ripr  = public release and distribution authority
```

- Public tags and GitHub Releases (v0.8.0 and later) live **only** in
  `EffortlessMetrics/ripr`. Do not create mirror tags in ripr-swarm for a
  public release; temporary mirror tags once created were removed (see the
  corrections on #1947 and #1959).
- A swarm `CHANGELOG.md` entry may describe a published release; it must not
  imply the corresponding public tag lives in this repository.
- Swarm rehearsal (proof packs, manifest generation, smoke) is a separate
  state from source publication (#1882): rehearsal artifacts are local
  evidence, never release proof, and "zero swarm tag-trigger runs" means
  rehearsal stayed read-only, not that a public release is missing.

For every public version claim, record the boundary explicitly:
`rehearsal | promoted | tagged | published`, with the source SHA, the public
tag/release URL in `EffortlessMetrics/ripr`, and the promotion evidence.

## Live-history release train

Use the [live-history release transaction runbook](RELEASE_TRANSACTION.md) as
the canonical operator sequence. This checklist remains the release-surface
and packaging reference; the runbook owns exact pins, return/back-sync guards,
receipts, invalidation, publication authorization, and cleanup.

Before selecting a 0.11 prerelease ref, read the
[RC authority reconciliation](release/0.11.0/rc-authority-reconciliation.md).
It separates dated public inventory, historical conditional `rc.1` authority,
tentative next-placement intent, and the still-unselected frozen subject.
Refresh live inventory and controller rulings before execution; this packet
does not authorize a cut or qualify a package.

For the 0.11.0 release train, and as the standard two-repository pattern for
future releases, use the `#2379` **public → swarm → public** authority sequence
(see also [the 0.11.0 cut checklist](releases/0.11.0-cut-checklist.md#02-phase-vocabulary)):

```text
admit and perform inbound public → swarm integration (ripr#1627 → ripr#1768/#1769/#1770; reconciled by ripr#1762)
→ finish selected pre-cut product work in ripr-swarm (#2766, #3920, #3921, platform/quality owners)
→ close finite selection at observed O and land selection-only M (#2766)
→ activate the separate packet-only freeze C (#5114/#5391)
→ finish the reduced audit and complete ledger on M before pinning (#3807/#2768)
→ create an immutable swarm pin (#1609) and qualify that exact swarm candidate (#2769)
→ admit qualification and verify the staged public return S/K/A (ripr#1771 → ripr#1772/#1773)
→ establish final source metadata/artifacts and produce the immutable ship packet (ripr#1466/#1467 → #1578/#1468/#1469)
→ run the exact public RC and independent verification/stable decision (ripr#1632/#1634 → #1635 → #1637)
→ explicitly authorize stable channels (ripr#1470), publish, and independently verify each channel (ripr#1479–#1481)
→ ancestry-preserving post-release source-to-swarm back-sync K (#3419 → #3313)
→ re-baseline the next release and resume rolling swarm development (#3420)
```

Inbound public-history integration (`ripr#1627` → `ripr#1768`/`#1769`/`#1770`,
reconciled by `ripr#1762`) precedes final swarm convergence, freeze,
denominator, and pin; the guarded return to public (`ripr#1771` →
`ripr#1772`/`#1773`) follows swarm qualification (`#2769`). The older sequence
that postponed the entire source sync until after the swarm cut is historical.
Reordering the runbook does not invent transport authority, waive a protected
check, select an RC ordinal, or authorize publication.

The selected swarm head includes all history reachable from that exact commit,
including the inbound public-history merge (`ripr#1627` →
`ripr#1768`/`#1769`/`#1770`, carried by `ripr-swarm#16016`, successor to
`#13325`). Preserve that ancestry through the source-owned staged route
(`ripr#1627`, `#1771`–`#1773` and `#1893`; see the source
[staged-integration guide](https://github.com/EffortlessMetrics/ripr/blob/main/docs/SOURCE_PROMOTION.md#staged-integration)).
Do not squash, rebase, cherry-pick, reconstruct a tree-equivalent source join,
or add a wrapper commit to satisfy a historical direct-J mode. The exact
selected swarm head is the return PR head `S`; the staged preview and actual
public result are separate subjects below. The post-release back-sync must
also preserve source ancestry through an explicitly permitted route. Ordinary
queue squash behavior does not establish either history-preserving operation.

After the swarm pin, later `ripr-swarm/main` merges are outside the release and
must not move the pin. Development may continue on branches, but no main merge
enters the release until source publication and the back-sync complete. Repin
only for an exact-candidate semantic or policy failure, or a source-preflight
failure that prevents a required survivor or release contract. Main movement
alone never repins.

The ship packet is evidence, not authorization. GitHub-only public RC authority
must instantiate the exact source `#1606` owner ruling through the canonical
`#1651/#1652` packet/event path consumed by `#1632/#1634`; the prose ruling is
policy, not runtime workflow input. A different ref requires a new explicit
ruling. Source issue `#1470` separately owns stable channel and secret
authorization. Neither grants authority for a cut or a different channel by
implication. Re-baseline 0.11.1 only after 0.11.0 publication and closeout;
merged current-head work belongs to 0.11.0 rather than 0.11.1.

The release claims must be regenerated from the selected tree. Distinguish
commands actually executed, evidence emitted, and any `RepairReceiptV2`
issuance. Never copy a historical blanket no-execution sentence, and never
claim correctness, test adequacy, mutation adequacy, requirement satisfaction,
or merge safety.

The staged public return (`ripr#1627`, `#1771`–`#1773`, `#1893`) distinguishes
the selected head, merge preview and actual public result:

```text
P = exact current public parent; P is an ancestor of S
S = exact qualified swarm candidate and public return PR head
T = accepted candidate tree; S^{tree} = T
K = staged public return preview; K.parents = [P, S]; K^{tree} = T
A = observed public result, independently verified under ripr#1773
```

The trusted source consumer must admit the complete native qualification and
map it to the actual public obligations (`#1627`/`#1771`). Effective required
checks and current-base enforcement belong to `#1893`; `#1773` verifies the
actual `A`, its accepted tree and both histories. A preview, source review or
successful receipt parse does not establish that landing. Changed public `P`
requires a new import and affected proof; an appended repair changes frozen
`S` and requires the owning successor-candidate transaction.

After terminal `ripr#1481` verification, the separate back-sync receipt also
uses the letter `K`, with ordered parents `[exact swarm main before back-sync,
exact released source main]`. This is a later transaction, not the staged
return preview above. Review and transport it under an expected-head guard.
Any necessary merge-method exception needs its exact owner authorization,
settings readback and restoration receipt. See the runbook and
[`swarm-development.md`](swarm-development.md#promotion-back-to-source) for
the source-owned commands and distinct proof boundaries.

The selected npm and PyPI alpha adapters still owe exact-candidate
qualification under #2769; their prerelease publisher limits do not remove
them from release scope. The optional repair cohort is outside the mandatory
RC path. Stable requires the transaction and authorization machinery recorded
in #16012, while the other accepted Path A+ deferrals retain their scope.

## Preparing a version bump

From a clean checkout, set `VERSION` to the intended new version and run:

```bash
cargo xtask bump-version "${VERSION:?set VERSION to the intended release version}"
```

If the workspace already has that version, skip the bump. The command updates
the workspace version, both exact `ripr-contract` dependency requirements in
`crates/ripr/Cargo.toml`, the VS Code manifest and lockfile, and the npm launcher
manifest. Cargo resolves the local crate pair and refreshes `Cargo.lock` offline.
Review and commit those files together. If a write or dependency resolution
fails, the command restores the original files.

## Checking release state (audit contract)

Any release or status audit must name the repository it queries and fail
closed on ambiguity — never silently query the current checkout for public
release state:

```bash
# Public releases and tags (authoritative):
gh release list --repo EffortlessMetrics/ripr --limit 5
gh api repos/EffortlessMetrics/ripr/tags --paginate -q '.[].name'

# Swarm side (development/rehearsal only — mirror tags must not exist):
gh api repos/EffortlessMetrics/ripr-swarm/tags --paginate -q '.[].name'
```

- A public tag existing in the source repo but not in swarm is the expected
  state, not a defect.
- A swarm rehearsal without a public release is rehearsal, not a release.
- A changelog version without a source release is an unpublished draft, and
  is named that way. 0.8.0, 0.9.0 and 0.10.0 were published from
  `EffortlessMetrics/ripr` (GitHub Releases on 2026-06-02, 2026-06-11 and
  2026-06-15, with matching crates.io versions). The staged 0.10.1 was never
  published.
- The VS Code downloader and default install documentation resolve release
  assets from `EffortlessMetrics/ripr` only
  (`editors/vscode/src/downloader.ts` builds URLs against that repository).


Run the [Release copy checklist](RELEASE_COPY_CHECKLIST.md) before finalizing
the GitHub Release body, triggering `publish-extension.yml`, or running
`cargo publish`. It captures the public-surface rules (release body vs.
process narrative, marketplace metadata, install truth, badge freshness,
public vocabulary, asset verification) that the v0.5.0 release surfaced.

## Preconditions

- The release branch has been reviewed and merged.
- The version in the root `Cargo.toml` `[workspace.package]` is correct. This is
  the single release-version source; `crates/ripr/Cargo.toml` inherits it with
  `version.workspace = true` and declares no version of its own (#2711).
- `editors/vscode/package.json` and its `package-lock.json` match that version.
  `cargo xtask release-readiness` checks this as `extension-version-match`; a
  mismatch fails the marketplace publish (#1283). The check compares all four
  declarations — `[workspace.package] version`, `package.json`, and both places
  `package-lock.json` records the version — against the `--version` you pass, so
  running it before the bump lands is a hard fail rather than a pass.
- For the defaults-first public install line, the version is newer than
  `0.3.0`; `0.3.0` predates `ripr pilot` and `ripr outcome`.
- The root workspace uses Rust edition `2024`.
- The root workspace `rust-version` is `1.95`.
- The build/release compiler in `rust-toolchain.toml` is `1.100.0`; compiler
  identity and matching LLVM evidence follow [the upgrade guide](ci/rust-1.100-upgrade.md).
- `repository` points at `https://github.com/EffortlessMetrics/ripr/`, and no
  `homepage` repeats it: cargo 1.100's `redundant_homepage` lint warns when the
  two are identical.
- The README says `ripr` is alpha software and does not claim mutation execution.

## Local Gates

On native Windows, run `cargo xtask precommit` from the repository root. It
checks formatting in bounded rustfmt batches before running other gates. On
Unix, `cargo fmt --check` runs the formatting check alone. Run the remaining gates from the repository root.

```bash
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo doc --workspace --no-deps
cargo xtask check-product-copy
cargo xtask check-packaged-readme
cargo xtask check-generated-clean
cargo xtask release-readiness --version 0.11.0   # the version you are cutting
cargo xtask release-negative-corpus --version 0.11.0   # readiness-chain authority negatives (#2824)
cargo package -p ripr-contract --list
cargo package -p ripr --list
cargo xtask publish-dry-run   # packages from the publish stage; see Crate tarball contents
```

`ripr` depends on `ripr-contract = "=<version>"` (ADR 0027), so a bare
`cargo publish -p ripr --dry-run` fails pre-publish until `ripr-contract` exists
on crates.io. `cargo xtask publish-dry-run` is the canonical lockstep rehearsal
(`cargo publish -p ripr-contract --dry-run`, native two-package Cargo rehearsal, and
unlocked check against the packaged `ripr-contract`).

For the #1609-qualified path, the existing corpus also accepts the complete
`--controller-root`, `--candidate-source-root`, `--candidate-artifact` group.
Add `--candidate-manifest-sha256 <accepted-raw-sha256>` only for direct
schema-1.1 live-head admission. Its digest comes from the trusted release
operator's reviewed #1609 handoff, never from the candidate document or an
auto-discovered adjacent file. Without that flag the group keeps historical
registry mode; without the entire group the command is unqualified smoke.
Refused or partial inputs do not fall back. See SPEC-0144 and the transaction
runbook for accepted prerequisite packets and the no-predicted-SOURCE_PARENT
boundary. An identity hash check alone does not establish owner acceptance.
The direct adapter recomputes source-promotion-style ordered Git range digests,
keeps record-set adjudication with #2768, and caps retained inputs at 64 proof
references, 16 MiB per file and 64 MiB total. SPEC-0144 names its three supported
origin spellings and the limits of unlocked file snapshots.
Source custody separately caps 16,384 ordinary blobs, 16 MiB per blob and
128 MiB retained blob bytes, with bounded Git metadata/batch output and exact
checkout reads. SPEC-0134 defines these limits and the shared no-replacement
Git-object contract.

The version-only invocation above remains legacy smoke. In both explicit
qualification modes canonical source/controller roots must not be equal or
nested; separate worktrees may share the same repository.
The package producer uses that source root and retains archive/executable byte
custody for the installed doctor and authentic corpus chain. Ordinary archive
entries must match raw committed source blobs; transformed/sparse checkouts and
unsupported generated entries refuse. These unlocked checks do not authenticate
provenance, select a release pin, or complete the full qualification matrix.
Archive, extracted-input and executable rereads are bounded by their admitted
byte lengths and require ordinary files. Initial archive/executable capture and
archive decompression retain their separate, currently unbounded memory surface;
the reread bound is not a total package/install memory or storage budget.

The [0.11 preparation packet at observed d7c3](handoffs/2026-10-04-0.11-candidate-preparation-d7c3.md)
retains the complete Git range, current PR snapshot, proposed engineering
dispositions and missing acceptance/execution inputs for #2766/#2768/#3807.
It is inactive review input: no candidate, accepted record-set digest, pin,
admission generation or qualification is established by that packet.

For `0.11.0`, the Rust gap-repair support claim remains `usable alpha`.
Fixture, installed-package, packaged-editor, bounded test-only transaction, and
before/after receipt paths are proved when a valid route exists. The governed
real-repository corpus currently has zero eligible attempts, so release copy
must not imply measured route yield or ordinary-user success. Run `cargo xtask
rust-repair-trust-report` and `cargo xtask check-support-tiers`; the latter
requires the unique canonical row and hard-caps it at `usable alpha` until one
promotion decision covers both the full governed corpus and the installed
CLI/packaged VS Code pilot (#3076 and #1702). A complete report with real
movement cannot promote the release claim by itself.

### Crate tarball contents

The published source distribution carries what a build of `ripr` reads and
the sample workspace (`examples/*/example.diff`, `examples/*/src/**`,
`examples/*/tests/**`, and the examples' shared `examples/support/*.rs`). It
carries no development tests (#15216).

The rendered-help harness (`tests/cli_help_hierarchy.rs` with
`tests/common/help_contract.rs` and `tests/common/help_workspace.rs`) is a
development test too. `cargo test -p ripr` runs it against the checkout
binary. Qualification runs it against the release candidate itself: the
qualified `release-negative-corpus` compiles the admitted commit's copy of the
harness with `rustc --test`, binds `CARGO_BIN_EXE_ripr` to the executable
installed from the qualified archive, and requires every declared case to be
listed and pass (`candidate_harness/archive/help_contract.rs`). The result is
recorded as `installed_help_contract` in the corpus report's qualification
custody.

Test-only sources are not packaged. crates.io rejects a `.crate` above its
default 10 MiB (10,485,760 byte) upload limit unless its team has raised the
limit for that crate, and with every test source included the `ripr` crate
packaged from main on 2026-11-11 was 14,306,810 bytes (#14071). The `include`
list in `crates/ripr/Cargo.toml` therefore leaves out:

- out-of-line unit-test modules under `src/`: `tests.rs`, anything under a
  `tests/` directory, and `*_tests.rs`. Each is declared under `#[cfg(test)]`,
  so a build or install never reads it. Eight production modules have names
  ending in `_tests.rs`; the manifest lists them again after the exclusion. A
  new production module with such a name must be added there, or the packaged
  crate does not compile (the publish rehearsal and the `package-install`
  check build the packaged crate and catch that);
- all of `tests/`.

That list alone was not enough. Packaged straight from the checkout, the
crate measured 10,285,280 bytes on 2026-11-15 and 10,838,401 bytes on
2026-11-19 (main `5b9c56a4`, over the limit), because about a third of the
remaining source is inline `#[cfg(test)] mod tests { .. }` blocks and every new
test adds to them (#14198).

The publish stage below is a **temporary uploadability bridge** (#14198): it
gets the source package under the upload limit, and it does not separate
development tests from what customers download. It strips only inline modules
marked exactly `#[cfg(test)]` under `crates/ripr/src`. Other test cfgs (for
example `#[cfg(all(test, not(windows)))]`), test-only items outside such
modules, out-of-line test support not matched by the `include` exclusions, the
`ripr-contract` tests and the packaged CLI help harness all stay in the source
packages. Native executables already omit test code, because they come from an
ordinary non-test `cargo build`. The intended layout puts tests in owner-local
test files that Cargo's package rules exclude, for both crates, enforced by
package-content checks. Once that lands, the strip has nothing left to remove,
and the stage can be retired.

Until then, `ripr` is packaged from a **publish stage**, never straight from
the checkout. `cargo xtask publish-dry-run` makes the stage as a sparse local
clone of the workspace checked out at `HEAD` (the workspace members, the root
files and `.cargo/`; uncommitted edits are not staged) and, in
`crates/ripr/src` only, removes every inline module whose attributes include
exactly `#[cfg(test)]`, with its attributes and doc comments
(`xtask/src/publish_stage.rs`). A build without `cfg(test)` never compiles
those modules, so the library, binary and feature builds are unchanged; the
repository checkout keeps every test. The strip parses each file with the
Rust parser before and after the edit and stops the rehearsal on any parse
error or when nothing was stripped, and the rehearsal then compiles the
packaged crate. Out-of-line `#[cfg(test)] mod name;` declarations stay; their
files are left out by the `include` list above. The rehearsal fails when a
packaged crate is over the limit.

Since #20334 the stage also blanks comments in `crates/ripr/src`
(`xtask/src/publish_stage/comments.rs`). By 2026-12-24 every inline test
module had moved out of line, so the strip removed nothing, and the crate
packaged from main `8d8c9cb1` was 10,336,417 bytes: 149,343 bytes under the
limit and growing about 130 KB a day. Comment-only lines were 26.8% of the
packaged source. The stage blanks every ordinary comment, and each doc comment
on an item or field that is not plainly `pub`. It keeps module documentation
(`//!`), the documentation of `pub` items, enum variants and their fields,
trait items and trait implementations, anything inside a macro invocation, and
the documentation of any item carrying a derive or attribute outside a short
list known not to read documentation. docs.rs therefore renders the same
public API pages. Every line break is kept, so a line number in the published
source is the same line in the repository at the recorded commit. The crate
packaged from the stage measured 6,793,444 bytes on 2026-12-24 (64.8% of the
limit).

`cargo xtask check-package-content`, which `cargo xtask precommit` runs on
every merge, builds the same archive in memory and fails when its size is
above 9,437,184 bytes, the point 10% below the limit
(`xtask/src/policy/package_content/upload_size.rs`). That figure is an
estimate that omits the small files Cargo generates; the rehearsal remains
the exact measurement. A passing rehearsal leaves the stage at
`target/publish-stage`, and the real publish runs from there (see
[Publish](#publish)).

Because the stage is a Git checkout of `HEAD`, the packaged
`.cargo_vcs_info.json` still names the source commit, marked `"dirty": true`
by the strip. The stage also writes `crates/ripr/.ripr-publish-stage`, which
holds that commit and is packaged. A dirty record whose commit equals the
marker's is identified as that commit, clean, by `build.rs` (so
`ripr --version` prints the plain commit) and by the `package-install`
identity check; any other dirty record stays dirty
(`crates/ripr/src/build_commit_record.rs`).

The #1609-qualified producer (`release-negative-corpus` with the
`--candidate-*` group, `candidate_harness/archive.rs`) packages from a publish
stage of the admitted commit too (#15204), with `ripr` and its exact-version
path dependencies (`ripr-contract`) in one multi-package `cargo package`. The
product archive inventory accepts an ordinary entry only when it is the
committed blob or, under `crates/ripr/src`, exactly the publish-stage
transform of that blob; it accepts a dirty Cargo VCS record only together with the marker
naming the admitted commit and at least one stripped entry. A companion package
outside that strip root carries no marker or strip evidence, but its ordinary
entries must still be the committed blobs and its Cargo VCS record must name the
same admitted commit. The qualified installer retains and revalidates both
archives, extracts them under its owned boundary outside the checkout, and uses
an owned Cargo `[patch.crates-io]` entry for the extracted packaged contract;
it does not edit the extracted manifests, drop the lockfile, resolve a public
registry version, or substitute the workspace sibling. Cargo compiler-artifact
evidence must show the dependency built from that extracted manifest before the
installed executable is attributed. The companion's direct or committed
workspace-inherited version must equal the selected release, and its declared
requirement must pin that exact version. Qualification custody renders both
archive and inventory hashes with the installed executable and toolchain
identity; both retained extractions are revalidated before installed or frozen
reference execution (#16567). Each extraction retains its original canonical
root and exact regular-file set and bytes. Only the parent directories required
by those files are allowed: extra files, empty unlisted directories, symlinks,
special entries and a relocated root or ancestor are refused. Both inventory
receipt hashes are checked against the retained tar entries in the real pair
fixture. Cargo's intermediate `build.build-dir` is explicitly pinned to the
same owned target as `--target-dir` through the owned `--config` file, including
when the environment sets `CARGO_BUILD_BUILD_DIR` elsewhere.

The selected pair uses `ripr-contract` as an unconditional normal dependency;
the installer requires one non-test library artifact per companion. Acceptance
of future target-conditional or split-feature package graphs is outside this
qualification claim, and the artifact checks may conservatively refuse them.

From the stage the crate measured 7,384,939 bytes on 2026-11-19 (3,100,821
bytes, about 29.6%, under the limit; 728 inline test modules, 19,361,471
bytes, stripped from 616 files), via `cargo xtask publish-dry-run`. The
stage differed from `HEAD` only by those 616 files and the marker.

Neither `cargo package` nor `cargo publish --dry-run` applies the registry
limit. The `package-upload-size` check of `cargo xtask release-readiness`
measures the two archives the publish rehearsal just wrote to `target/package`:
a crate over the limit is a required failure, and a crate within 10% of it is a
`warn` that names the remaining bytes. The check is `not_run` when the
rehearsal did not pass in the same run, so an archive left by an earlier run is
never measured.

Unit tests and the other integration targets still run from the repository
checkout; they are not runnable from the published crate. This does not change
the installed binary or library API. Changing the list is a release-contract
change that must be reviewed against `cargo package -p ripr --list`, the
measured `.crate` size and this document.

The `cli_help_hierarchy` target is not published. It needs no
repository-root documentation, so it compiles standalone from its three files.
It keeps the rendered help and synthetic-document cases. Seven live
repository-guide audits belong to the unpublished `xtask` target
`ripr_public_guide_contract`. That target also checks that a real Cargo
archive carries no `tests/`, compiles the help target standalone against the
checkout candidate, and rejects removal of the shared test helper:

```bash
cargo test -p ripr --test cli_help_hierarchy
cargo test -p xtask --test ripr_public_guide_contract
```

Release qualification runs the same cases against the installed candidate (see
above).

The example paths are enumerated rather than globbed as `examples/**` on
purpose. `ripr` runs against the sample workspace during tests and writes a
fact cache into `crates/ripr/examples/sample/target/`. That directory is
gitignored, but a wildcard include still pulls it into the package, and
`cargo package` then fails its uncommitted-files check after any test run.
Widening the glob reintroduces that failure; add new example subdirectories to
the list instead.

For the defaults-first install path, also run the local install proof from
[Installation verification](INSTALLATION_VERIFICATION.md).

For 0.8.x release claims about evidence-to-repair readiness, runtime
completeness, or actionability projection, also run the Lane 1 evidence
reports:

```bash
cargo xtask lane1-evidence-audit
cargo xtask evidence-quality-scorecard
```

The release claim is supported only when the Lane 1 audit coverage section
reports zero `static_unknown` items without named limitations, zero actionable
canonical items without repair routes, and zero actionable canonical items
without verify commands. Raw finding counts are diagnostic context; actionable
aligned items are the user-facing work count.

## Runtime Smoke

```bash
cargo run -p ripr -- --version
cargo run -p ripr -- doctor
cargo run -p ripr -- pilot --root fixtures/boundary_gap/input --out target/ripr/release-smoke/pilot
cargo run -p ripr -- outcome --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
cargo run -p ripr -- check --diff crates/ripr/examples/sample/example.diff
cargo run -p ripr -- check --diff crates/ripr/examples/sample/example.diff --json
cargo run -p ripr -- explain --diff crates/ripr/examples/sample/example.diff probe:crates_ripr_examples_sample_src_lib.rs:error_path:c1a03250
cargo run -p ripr -- context --diff crates/ripr/examples/sample/example.diff --at probe:crates_ripr_examples_sample_src_lib.rs:error_path:c1a03250 --json
```

The version smoke must print exactly `ripr <CARGO_PKG_VERSION> (<commit>)`
with one trailing newline, exit 0, and leave stderr empty; `<commit>` is the
full commit the candidate was built or packaged from (see
[installation verification](INSTALLATION_VERIFICATION.md)). `--version`/`-V` is a
side-effect-free identity query and takes precedence over help, JSON, and
verbose-looking flags; it must not emit the help screen or write analysis
artifacts. Command-local version routes such as `ripr lsp --version` retain
their existing output contract.

## Install And Release Proof

Before calling an install or release-path PR complete, verify the crate package,
the local install path, the extension package, and the published server assets:

```bash
cargo package -p ripr-contract --list
cargo package -p ripr --list
cargo xtask publish-dry-run
cargo install --path crates/ripr --locked --force --root target/ripr/install-smoke
target/ripr/install-smoke/bin/ripr --version
target/ripr/install-smoke/bin/ripr first-pr --help
target/ripr/install-smoke/bin/ripr doctor
target/ripr/install-smoke/bin/ripr pilot --root fixtures/boundary_gap/input --out target/ripr/install-smoke/pilot
target/ripr/install-smoke/bin/ripr outcome --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
npm --prefix editors/vscode ci
npm --prefix editors/vscode run compile
npm --prefix editors/vscode run package
```

For first-run adoption releases, also confirm the generated GitHub workflow
summary includes `#### First-run status`, the `missing_start_here` recovery
state, and the `target/ripr/reports/start-here.md` front door. Confirm
`editors/vscode/package.json` contributes `ripr: Start Current Repair` so the
installed editor path exposes the same repair loop.

For a published release, confirm that GitHub Releases contains the VSIX, server
manifest, server archives, and checksums:

```bash
gh release list --repo EffortlessMetrics/ripr --limit 5
gh release view v0.11.0 --repo EffortlessMetrics/ripr --json name,tagName,publishedAt,assets,url,isDraft,isPrerelease
gh release download v0.11.0 --repo EffortlessMetrics/ripr --pattern 'ripr-server-v0.11.0-x86_64-pc-windows-msvc.zip' --pattern 'ripr-server-manifest-v0.11.0.json' --dir target/ripr/release-smoke --clobber
```

The GitHub Release must have the VSIX, server manifest, per-target server
archives, checksums, and a server archive whose manifest checksum matches the
downloaded archive. The extracted server must run `ripr --version`,
`ripr lsp --version`, `ripr pilot`, `ripr outcome`, and one real repair, which
runs `ripr agent verify` and `ripr agent receipt`.

## Name Gate

Immediately before the first real publish, verify crates.io ownership, name
availability, and existing-version metadata for both `ripr-contract` and
`ripr`:

```bash
cargo search ripr-contract --limit 5
cargo search ripr --limit 5
```

Then check the crates.io API for both crates:

```bash
curl -i https://crates.io/api/v1/crates/ripr-contract
curl -i https://crates.io/api/v1/crates/ripr
```

If either `ripr-contract` or `ripr` is owned by an unexpected publisher, or if
`ripr-contract` at the target version already exists with different bytes or
metadata than the rehearsed receipt, stop. Do not publish under a fallback name
without a naming decision, and do not try to overwrite an immutable version.

## Publish

Both `cargo publish -p ripr-contract` and `cargo publish -p ripr` require the
exact qualified ship packet (`cargo xtask release-readiness --version <version>`
and `cargo xtask publish-dry-run` receipt recording both `.crate` filenames,
versions, SHA-256 checksums, source commit, the retained stage's commit and
strip counts, and the `verification` it passed) plus explicit per-channel
authorization. The receipt is written last, after the stage is retained: a
receipt exists only for a pair that passed the packaged check and a stage that
was kept, so a failed rehearsal or a failed retention leaves none.

Publish from the stage the rehearsal just packaged and measured, not from the
checkout: the checkout's `ripr` package is over the crates.io upload limit
(see [Crate tarball contents](#crate-tarball-contents)).

Run the rehearsal immediately before publishing, on the release commit, and
check that the kept stage is that commit
(`git -C target/publish-stage rev-parse HEAD`): `cargo publish` packages the
stage again rather than uploading the rehearsed `.crate`, so a stage left by
an earlier rehearsal would publish that earlier commit. `--allow-dirty` is
required because the strip modifies the checked-out `ripr` sources. The
rehearsal verifies, after staging, after packaging, and again after retaining
the stage, that the stage differs from `HEAD` only by the marker and by `.rs`
files under `crates/ripr/src` that are exactly their `HEAD` content with
inline test modules stripped and unpublished comments blanked, and fails
otherwise. The receipt records a
digest of that exact stripped path/content set, so a stripped file restored
byte-for-byte to `HEAD` — which Git stops reporting as modified — is refused
rather than accepted with its inline tests back.

1. Publish `ripr-contract` first:

```bash
cargo login
(
  cd target/publish-stage || exit 1
  cargo publish --allow-dirty -p ripr-contract
)
```

2. Read back the exact public `ripr-contract` version, checksum, and metadata
from crates.io under a bounded polling/timeout policy and verify the published
checksum matches the repository root's `target/package/publish-receipt.json`
and that the receipt's `verification` is `packaged-check-passed` before
attempting `ripr`. Use the bounded readback commands in
[the release transaction](RELEASE_TRANSACTION.md).

A transient index delay is not a product failure, but an unavailable or
mismatched `ripr-contract` dependency is not permission to publish `ripr`
around the edge.

3. Prove the bytes about to be uploaded are the rehearsed ones, then publish
   `ripr` against that exact `=<version>` dependency. `cargo publish` repacks
   the stage, so the pre-upload check packages `ripr` again in registry mode
   from the retained stage and refuses unless the fresh archive's SHA-256
   equals the receipt's `ripr_sha256`:

```bash
cargo xtask publish-precheck && (
  cd target/publish-stage || exit 1
  cargo publish --allow-dirty -p ripr
)
```

4. Read back the public `ripr` checksum and compare it to the receipt's
   `ripr_sha256`; a mismatch means the uploaded bytes are not the qualified
   ones, so stop and follow partial-publication recovery. Then verify `ripr`
   from public bytes in a clean environment without path or vendor
   substitution (`cargo install ripr --version <version> --locked --root
   target/ripr/install-smoke-cratesio --force`, then run `ripr --version` as shown
   in [Post-Publish](#post-publish)). The clean install is separate evidence:
   it proves the published crate builds, not that its bytes match the receipt.

### Partial-publication recovery

- **Contract-only / `ripr` failed**: if `ripr-contract` is public and its
  version/checksum matches the receipt, retain the exact `ripr-contract`
  receipt, diagnose the `ripr` failure, and retry only the unchanged authorized
  `ripr` package where registry policy permits.
- **Mismatched existing `ripr-contract` bytes or metadata**: stop. Published
  bytes for a crate version on crates.io are immutable. Select a new coordinated
  version for both `ripr-contract` and `ripr`; never silently weaken `ripr`'s
  `=<version>` dependency or auto-yank as recovery.
- **Registry propagation timeout**: stop and re-check the sparse index and
  crates.io API before attempting `ripr`.
- **Cross-channel partial completion**: if `ripr` publishes to crates.io but a
  later channel fails, preserve the successful Cargo publication as an immutable
  fact and follow the cross-channel recovery/authorization record; do not treat
  the release as atomic across registries.

## Post-Publish

The release commit bumps the package version and
`LATEST_RELEASED_VERSION` in `crates/ripr/src/cli/commands/init_workflow.rs`
together to the release version, and publication runs from that commit —
never for a release candidate (#5208). The constant must travel with the
version it names: `init --ci github` self-pins generators at or below it,
so a constant bumped only after publication would make the just-published
generator pin its predecessor with a spurious "not released" warning, on
every release, permanently. The first post-release commit moves the package
version to the next development version while the constant stays. Between
the release commit and verified publication, a dev-built generator self-pins
a version whose archive is not up yet.

Keep the working CI workflow until the matching CLI release and tagged
`ripr-check` Action are published and verified. For example, a workflow
generated by ripr 0.10.0 installs the CLI with `cargo install ripr --locked`.
To keep using 0.10.0 during the cut, pin that step to
`cargo install ripr --version 0.10.0 --locked`. After verification, use the
released CLI to preview the replacement with `ripr init --ci github --force --dry-run`.

The generated workflow
installs through `EffortlessMetrics/ripr/.github/actions/ripr-check@v<version>`
(#5409), so the source repository's `v<version>` tag must carry
`.github/actions/ripr-check/action.yml` with its `install-only` input; after
tagging, confirm that path resolves at the tag before announcing the release.
`cargo xtask release-readiness
--version <version>` checks the constant as `init-pin-version`. Once CHANGELOG.md has
the `## <version>` heading the cut's fold writes, a stable release fails until
the constant equals the version; before the fold, the lag is the normal
development state and the check warns, so main's push CI stays green, but a
constant already at or past the version fails because development generators
would pin an unpublished release. An unreadable CHANGELOG.md fails. A release
candidate fails unless the constant names a release older than its stable
target.

```bash
cargo install ripr --version 0.11.0 --locked --root target/ripr/install-smoke-cratesio --force
target/ripr/install-smoke-cratesio/bin/ripr --version
target/ripr/install-smoke-cratesio/bin/ripr first-pr --help
target/ripr/install-smoke-cratesio/bin/ripr doctor
target/ripr/install-smoke-cratesio/bin/ripr pilot --root fixtures/boundary_gap/input --out target/ripr/install-smoke-cratesio/pilot
target/ripr/install-smoke-cratesio/bin/ripr outcome --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
```

`ripr agent verify` and `ripr agent receipt` refuse the checked calibration
snapshots, which predate the producer record. Exercise them through a real
repair as [installation verification](INSTALLATION_VERIFICATION.md#pre-publish-local-proof)
describes.

Tag the release — in a checkout of the **source** repository
(`EffortlessMetrics/ripr`), never in ripr-swarm (#2025):

```bash
# Run inside an EffortlessMetrics/ripr checkout; fetch AND push URLs must be that repo.
git remote get-url origin        # expect github.com/EffortlessMetrics/ripr(.git)?
git remote get-url --push origin # pushurl must also resolve to EffortlessMetrics/ripr (#2193 review)
git tag v0.11.0
git push origin v0.11.0
```

Pushing the tag publishes nothing by itself. The release workflows run only by
`workflow_dispatch`, one channel at a time, in the order and with the receipts
that [RELEASE_TRANSACTION.md](RELEASE_TRANSACTION.md) gives: create the GitHub
Release, then dispatch `release-server-binaries.yml`, then
`publish-extension.yml` on the tag (`--ref v0.11.0`) with exactly one of
`publish_vs_marketplace=true` or `publish_open_vsx=true`; the workflow refuses
zero or two channels. The extension workflow attaches its VSIX to the existing
`v<version>` Release without creating or replacing it.

Update docs or release notes if the install command or package metadata changed.

## Public-Surface Copy

Before publishing, run the
[Release copy checklist](RELEASE_COPY_CHECKLIST.md). It covers the GitHub
Release body, marketplace metadata, README install commands, badge freshness
disclosure, public vocabulary, and asset/dependent-channel verification.
Also compare GitHub About and repository topics with the current
release-readiness handoff before changing repository metadata. Repository
metadata should describe static mutation-exposure analysis for test-gap review
without implying runtime mutation execution, generated tests, provider-backed
analysis, default blocking, or stable preview-language gate authority.

## Recovery

The following recipe records historical stable-release recovery (including
`v0.5.0`); it is not the public-RC resume contract. For an RC, preserve the
exact tag and all published subject bytes. A candidate or subject change
requires fresh qualification/ship evidence and a separately authorized exact
RC ref through #1634; never rebuild mutable `main` into an existing RC or
overlay its assets. A same-ref retry may proceed only when the existing
transaction owner establishes unchanged candidate, authority, workflow and
subject bytes under its reviewed resume contract. See the
[RC reconciliation](release/0.11.0/rc-authority-reconciliation.md) and canonical
transaction runbook before recovery.

If a release workflow fails after the tag has been pushed, prefer
fix-forward over retagging. Workflow reruns (`gh workflow run ...`) also
belong to the source repository: run them with `--repo EffortlessMetrics/ripr`
from anywhere else, or from a source checkout. The tag is the release-prep snapshot; the
release workflows can be rerun against `main` (or any commit that contains
the fix) using `workflow_dispatch`, and uploaded assets attach to the
existing GitHub Release rather than replacing it.

1. Open a focused fix PR on `main` that reproduces the failure as a test
   and fixes only the broken path. Merge it.
2. Rerun the failed workflow via `workflow_dispatch` with the same
   `version` input as the tag, for example
   `gh workflow run release-server-binaries.yml --repo EffortlessMetrics/ripr -f version=0.11.0`. The
   asset names continue to use the original version, so they overlay
   correctly on the existing Release.
3. After server assets are present and verified, rerun any downstream
   workflow that was gated on them, for example
   `publish-extension.yml`. Its dispatch requires `source_sha` (the full 40-hex
   release head the `v<version>` tag peels to) and `manifest_sha256` (the raw-byte
   digest of the published server manifest) besides `version`, and the run
   must be dispatched at `source_sha`; the second channel also needs
   `vsix_sha256`. Exactly one channel (`publish_vs_marketplace` or
   `publish_open_vsx`) may be `true` per dispatch; the workflow refuses zero or
   two. Use the exact commands in
   [RELEASE_TRANSACTION.md](RELEASE_TRANSACTION.md) section 6 rather than
   composing the inputs by hand. The VSIX attaches to the `v<version>` Release
   named by `version`.
4. Do not retag and do not delete the GitHub Release. Leave the tag at
   the release-prep commit; the fix-forward commit is on `main` and any
   subsequent point release will include it.
5. Update the GitHub Release body to document the recovery if the failure
   was user-visible. crates.io publish remains a manual step and should
   only run once asset verification is complete.

This pattern is what the `v0.5.0` release used after the initial Windows
server-archive failure; see CHANGELOG `Release recovery (v0.5.0)` for the
record.
