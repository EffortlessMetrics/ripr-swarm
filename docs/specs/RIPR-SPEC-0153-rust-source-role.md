# RIPR-SPEC-0153: Rust producer-owned source role

Status: accepted

Ratified 2026-09-01: the #3534 conformance corpus and
`cargo xtask check-rust-source-role-authority` passed on #3618 after
the implementation train (#3499, #3519 disposition, #3530-#3534) merged.

Reworked 2026-09-03 (#3634): the harness-target validation sources
workspace membership and the test-target inventory from `cargo
metadata` itself, replacing the bounded manifest TOML emulation.

Reworked 2026-09-04 (#3631): the authority gate's cfg-test regions are
derived from the real grammar (`ra_ap_syntax`) instead of a hand-written
depth-tracking scanner, eliminating the scanner's documented edge cases
(else-if initializer chains, multi-line attribute/doc trim gaps, braced
const-generic arguments) and a differential-run finding where escaped
character literals leaked whole cfg-test modules into scans. Files that
do not parse cleanly are scanned verbatim (over-catch only) and the
fallback is disclosed in `source-role-authority.md`.

Issue: #3283 (parent #3213; builds on #3273 and #3286)

## Problem

Source role was derived independently by each consumer from path
fragments: `rust_index::is_test_file` covered `tests/**` for the diff
path, `workspace::is_production_rust_path` excluded `benches/` and
`examples/` for the repo path, and Cargo target declarations were never
read at all. A changed Cargo bench seeded production probes for harness
plumbing (`criterion_group!`, `criterion_main!`), an explicit `[[test]]`
target outside `tests/` could not confirm evidence role, and a confirmed
`*_test.rs` filename convention was indistinguishable from an ordinary
production file.

## Behavior

One typed, producer-owned role model (`SourceRole` in
`analysis/workspace/source_role.rs`) classifies each Rust file:

```text
production_subject                ordinary production: seeds probes/seams
test_evidence                     tests/** layout or declared [[test]] target
bench_evidence                    benches/** layout or declared [[bench]] target
example_evidence                  examples/** cargo-discoverable shapes
fixture_or_receipt_evidence       fixtures/, target/, .git/, .ripr/, ...
production_like_test_infrastructure  explicit opt-in target
unknown_role                      reserved for ambiguous inputs; test-only
```

Role is derived from authoritative context in priority order:

1. the `[analysis] production_like_targets` opt-in in `ripr.toml`
   (workspace-relative paths; absolute or backslashed values fail closed
   at parse time) — restores ordinary production analysis for the
   selected target only;
2. declared Cargo targets: explicit `path = ...` entries on `[[test]]`
   and `[[bench]]` confirm evidence role outside the default layouts.
   Autodiscovered targets live under `tests/`/`benches/` by construction,
   so `autotests = false` / `autobenches = false` need no separate
   handling; malformed manifests yield no targets and layout keeps
   applying (fail-closed toward production).
   A changed `src/` module at or below the directory of a `[[bench]]` root
   its own package declares there is `bench_evidence` too when only that
   package's evidence roots compile it (#21212). The package's module walk
   must be complete and must not reach the module from a library or binary
   root, no other package may reach it through a `#[path]` or `include!`
   edge ripr can resolve, and the package must have no build script and no
   `[[test]]` root in that directory. Anything else keeps the layout rule.
   A file that a package below an `examples/` folder owns (or a package in
   that folder itself, `examples/src/bin/client.rs`) is `example_evidence`
   too, in place of a production or declared-root role (#23450). The package
   must hold no `tests/` folder, no `[[test]]` target, no test attribute or
   macro and no doc example; no manifest outside the folder and no demo with
   a test may name a path into it, also not through further demos; no source
   outside the package may name one of its files (`#[path]`, `include!`);
   and some package must stand outside the folder. A link in the package to a
   folder or to Rust code, or a manifest or source ripr cannot read, keeps
   the layout rule;
3. package layout: `tests/` anywhere and a `tests.rs` stem (matching
   the pre-existing contracts); `xtask/`, non-source directories, and
   files without a `src` component (the full pre-#3283 repo production
   contract — routing the repo set through the role cannot widen it);
   `benches/` and `examples/` only in Cargo-autodiscovery shapes
   (`<dir>/<name>.rs`, `<dir>/<name>/main.rs`) — nested src layouts like
   `examples/sample/src/lib.rs` are NOT discoverable targets, and their
   place alone leaves them production subjects (rule 2 reads the package);
   a cargo-fuzz harness (`fuzz/fuzz_targets/**`, consecutive `fuzz` then
   `fuzz_targets` components) is `test_evidence` even when its package
   declares it as a `[[bin]]` root, so it seeds no production findings
   (#11293). The pair must precede any `src` component: an ordinary
   library module at `<pkg>/src/fuzz/fuzz_targets/**` is a production
   subject and keeps its findings. Harness layouts outside
   `fuzz/fuzz_targets/` are not guessed from the name; register them as
   test harnesses in configuration;
4. everything else is a production subject. A filename convention alone
   (`*_test.rs`, `test_*.rs`) never classifies.

Both diff probe seeding and the repo seam-inventory production set route
through `classify_with`; `benches/**`/`examples/**` harness plumbing no
longer seeds production obligations, closing the diff gap while the repo
exclusion stays consistent. One diff-only exemption applies: a changed
file under the root `xtask/` directory whose resolved role is the `xtask`
catch-all, and whose path inside `xtask/` the layout would treat as
production, still seeds diff probes. Repository automation changes are
reviewed behavior, and without the exemption a 329-line `xtask/` diff
(the 0.11 Rust challenge case p1745) counted as changed Rust files yet
yielded zero candidate lines and no disclosure. `xtask/tests/**`,
`tests.rs` stems, benches, examples, non-`src` files, and `xtask`
segments nested under other directories keep their evidence role, and
repo-mode seam inventory still excludes `xtask/`. A changed Cargo build
script seeds too, outside any non-source directory (`xtask/build.rs`
included): Cargo compiles it, and skipping it produced the same silent
zero. The build script comes from the owning package manifest, not the
file name: `build.rs` by default, the path `package.build` names, nothing
under `build = false`, and nothing for a virtual workspace or a directory
with no manifest. Diff seeding and the LSP out-of-scope partition share one
changed-file rule, `seeds_diff_probes`, so the editor keeps every finding
the CLI reports. Other loose non-`src` files (panel subjects under
`metrics/`) are data Cargo never compiles and stay evidence.

Repo mode lists the spots of a crate root a manifest declares outside `src/`
(`[lib] path = "source/entry.rs"`, a `[[bin]] path`) and of the modules that
root owns, through `seeds_repo_seams` (#16045). Such a root is a library or
binary target like `src/lib.rs`, its seams are repairable from the package's
tests, and `ripr check` offers a repair start only for a spot the repo
inventory lists, so leaving it out produced a weak finding with no start.
For a library beside its manifest (`[lib] path = "lib.rs"`), the inventory
follows out-of-line `mod` declarations among the same package's discovered
files, including unambiguous literal `#[path]` declarations on ordinary and
inline modules. Each enclosing declaration must be available in a non-test
build without assuming a target or feature. An uncertain path, a directory
alias, or an unreferenced neighbor grants no repair spot (#16093).
A symlinked `src` directory or `src/lib.rs` (and the declared roots) is read
where the link lands inside the workspace: Git reports the change at the link
target, and that target is declared as the root and its directory as the
module directory. Only a root Cargo builds is resolved, by the module walk's
target rules: a link at an `autobins = false` `src/main.rs`, or at a
`src/lib.rs` a `[lib] path` replaces, declares nothing. The classified seam
cache keys on where each built root lands, since a link can move with no
manifest or Rust file changing. Such a root is no diff-only shape, so pilot
ranks it rather than naming it as left out. A link that leaves the workspace
declares nothing, and a
copy of the library nothing names (`real/lib.rs` beside a plain `src/lib.rs`)
stays evidence with no start. Build scripts and `xtask/` stay out of the repo
inventory, since no test target exercises them.

`seeds_diff_probes` also consults module-tree evidence (#4435). A changed
file seeds only when a Cargo target's module tree reaches it through
`mod`, `#[path]` or literal `include!` edges, walked from every target
root (a declared `[lib] path` replaces `src/lib.rs`). A `#[path]` file owns
its directory, as in rustc: its `mod child;` resolves to `child.rs` or
`child/mod.rs` beside it, never under its stem directory (#15877). `autobins = false`
drops the undiscovered `src/main.rs` and `src/bin/*` roots, and
`autolib = false` drops `src/lib.rs` unless a `[lib]` table remains; a
path-less declaration keeps its default path, including edition 2015's
`src/<name>.rs`, `src/main.rs` and `src/bin/main.rs` fallback (#15877).
Edition 2015 (an explicit `"2015"` or no `edition` key) turns discovery of
one kind off when the manifest declares any `[[bin]]`, `[[test]]`,
`[[bench]]` or `[[example]]` of that kind and leaves its `auto*` key unset;
an inherited edition keeps discovery on. A
`mod` item behind a `#[cfg]` no build satisfies (`any()`, `not(all())`),
directly or through an enclosing inline module, declares no edge, because
rustc strips it before loading a file for it; a feature, target or `test`
gate keeps the edge (#15877). A
manifest that leaves no library or binary target (`autobins = false`, no
`[[bin]]` or `[lib]`, no discoverable `src/lib.rs`) lets a completed walk of
its test, bench and example roots judge the package. The modules of an
external root (`[lib] path = "../shared/lib.rs"`) seed, and every member
package that compiles that root keeps its tests in Draft scope. A file
outside the layout directories that the owning package's production root
mounts (`#[path = "../impl/price.rs"]` from `src/lib.rs`) seeds too (#15264);
one only a test, bench or example root mounts stays evidence. A changed
file no target reaches seeds nothing; when the layout rule would have
seeded it, the run records one `language_scope_unsupported` limitation
naming it, but only when every
Rust file in the workspace scans completely: a macro call other than a
std macro that cannot emit items (at item level, inside a body, or nested
in a std macro's arguments), a declaration inside a macro token tree, a
dynamic or `cfg_attr` `#[path]`, a non-literal `include!`, or a parse
error anywhere keeps the layout rule, since such a file could reach the
changed one. A changed file no resolved edge reaches, but that an
out-of-line `mod` with an unresolved `#[path]` names (a target spelled in
its `cfg_attr`, a child of one, or its default resolution when every path
is inside `cfg_attr`), still seeds; when it produces a finding, the run
records one `language_scope_unsupported` limitation naming the file and
that declaration, since ripr composes no module context for it.

A diff keeps one kind of file the test-credit walk below cannot reach
(#23047): a `tests/ui/` file that a trybuild runner of the same package
selects with a literal `.pass(..)`. trybuild builds and runs that file's `main`, so the word `test`
in it (`let latest = ..`, a comment) says nothing about tests Cargo skips. The
file is dropped like any other when its runner is dropped, when only
`.compile_fail(..)` selects it, and when it spells a test attribute or macro of
its own (`#[test]`), because trybuild never runs those.

The same walk withholds test credit (#6965). A file holding tests that no
target reaches is never compiled, so diff analysis drops it before
indexing: a changed file its own orphan check proved unreached, and an
unchanged file the walk proves unreached. Target roots honor `autotests`,
`autobenches` and `autoexamples = false`: only declared targets are roots,
and a name-only declaration keeps its default paths. An autodiscovered
`tests/<name>.rs` or `tests/<name>/main.rs` is not a root when an explicit
`[[test]]` of that exact name has a `path` elsewhere: Cargo gives the name to
the explicit target and never builds the file (#19189). A same-named entry
without `path`, or whose `path` is the file, keeps it, and `my-api` is not
`my_api`. A shadowed file that a built target still declares with `mod` is
reached by the walk and kept; one loaded only through `#[path]` or `include!`
reads as any other non-root test file loaded that way does. A file below
`tests/<name>/` whose `tests/<name>/main.rs` is shadowed is checked by the
walk even when that unbuilt root names it, so it is dropped when the walk
proves that no target reaches it (#19212). A shadowed root whose module
tree resolves completely is checked together with every file that tree
loads through `mod`, `#[path]` and `include!`, whatever they hold: an
unbuilt root is not a second parent of a module a built target loads, the
load edges declared inside that tree reach nothing unless another target
reaches the declaring file, and what the tree spells spares no file the
walk. The tree is settled only as a whole: its root and files are dropped
only when every one of them is either proven unreached or loaded, through
resolved edges, by an integration-test target `cargo test` runs in the
shadowed root's own package; a package with a `[[test]]` entry that
spells `test`, `harness` or `required-features`, or whose inherited
edition cannot be read, names no such target. Trees that share a file are
settled together. A tree
with an edge the walk cannot follow (a `cfg_attr` or macro-made `#[path]`,
a non-literal `include!`, a path that leaves the analyzed workspace, which
is then not read), with a file that is a target root of its own
(a bench, an example, another test, a build script, or the shadowed root
itself when another explicit target names its path and that target runs),
with a changed file,
or with a file that only
a library, a binary, a bench, an example, a switched-off test, another
package's `#[path]`/`include!` or an incomplete walk keeps is not
settled: its root and every file the unsettled tree alone would drop stay
indexed, so the root is never dropped while a file it may load stays
indexed. A test-holding file that nothing outside such trees names is
still dropped whenever the walk proves it unreached (#19642). A `#[path]`
or `include!` declared in a tree file still compiles its target when a
target of a package also loads that file, or no package walk can rule
that out; only a file the shadowed root alone loads declares nothing. The
same tree rule covers an integration-test root libtest does not run for a
manifest or root reason (#19999): a `[[test]]` table of any name that places
a `harness = false`, `test = false` or default-unmet `required-features`
target on a `tests/<name>/main.rs` (no running table on the same file), a
`tests/<name>/main.rs` that discovery leaves unbuilt (`autotests = false`
with no running declared target on it), and a root that declares
`#![no_main]`. A test-holding file of such a root's tree is dropped unless a
running integration-test, library or binary target of the package loads it;
a running table on the same file, a met `required-features`, and a plain
discovered or `#[path]`-loading root keep their files' credit. An incomplete walk
keeps the file, and so does the production-like opt-in for a changed
file, since it still seeds probes. The production-like opt-in still wins. Evidence-role files remain fully indexed:
functions stay available for owner relations, activation input,
sink/oracle evidence, and selectors. `TestFact` semantics are untouched
— source role never registers a helper as an executable test selector.

Repo scans apply the same walk (#6979), in the seam inventory and in repo
findings. No file counts as changed there, and the walk runs on the built
index: an unreached file loses its tests only, so its functions still seed
repo seams as before. The `test = false`, `harness = false` and unmet
`required-features` readings apply too: such a file is built, but a default
`cargo test` does not run its tests. A targeted rerun that names a file this
walk empties refuses with `changed_test_owner_unresolved`. A file whose tests
index composition had already left out has none to select and stays
`changed_test_unresolved` (RIPR-SPEC-0123).

Two files that no ordinary Cargo target reading covers keep their tests. A
pass file registered as trybuild evidence (#6646) is loaded by no target, but
its `main` runs when a runner that selects it does: that registered test
follows the runner, and is dropped in a repo scan when the walk leaves every
such runner out. Any other test in the pass file is read as before. A
runner function that is `#[ignore]`d, or compiled out of every test build by a
`cfg` on it or on an enclosing inline module (`cfg(any())`), selects nothing,
on a diff too. A
`tests/<name>/main.rs` root that a `custom_harness` registration names, with
Cargo metadata confirming `harness = false`, keeps its own tests as
`tests/<name>.rs` does; the files it loads as modules do not. This second rule
is part of the shared walk, so a diff check now reads a registered
directory-root harness the way it reads the flat form: the registered trial is
related, and the finding stays `static_unknown` when ripr cannot identify the
test function uniquely. An unregistered one stays `no_static_path`.

Known limits. Beyond the two forms above, ripr does not decide whether a
trybuild runner's `pass` call runs: a receiver rebound to another value, an
early return, a runtime condition, a feature-gated function, a file-level
`#![cfg(...)]`, or an inner `#![cfg(...)]` in an inline module or in the runner
function body still registers the pass file. ripr does not run build scripts,
so it does not read module
declarations that `build.rs` generates and a dynamic `include!`
(`concat!(env!("OUT_DIR"), ...)`) pulls in; that include leaves the walk
incomplete and the credit is kept. The target-key readings need `cargo
metadata --offline` to accept the package; when it does not (for example a
package inside a workspace that does not list it), the credit is kept. The repo
seam cache does not key on a file the walk reads from outside its corpus hash: a
non-`.rs` `include!` fragment, or a generated `.rs` file the corpus leaves out.
After an edit to such a file that declares or drops a test module, a cached repo
result keeps its earlier reading until the cache is cleared or another keyed
input changes.

A literal `#[path] mod` declared in a block (a function body, a `const` or
`static` initializer, a closure) compiles its file, but libtest cannot name
a test inside a block, so no test of that file, or of a file only it
loads, is credited (#19920). The file such a declaration names is the one
rustc loads: beside the declaring file when no inline module encloses the
block, and below `<module directory>/<inline modules>/` when inline modules
do, where the module directory is the one the file's default `mod name;`
children live in (#19984). A block below an inline module that carries a
`#[path]` of its own is not placed and records nothing. A block in an
`include!`d fragment that is not an indexed Rust file (`include!("frag.inc")`)
loads its file the same way: the target gets a block-level edge from the
including file, a literal outside inline modules resolving beside the
fragment and one inside them below the includer's module directory or the
fragment's own directory, and every module walk follows such a nested block
too (#20044). A production file only such a block loads therefore keeps its
finding, and because the fragment is part of its includer's compilation
unit, a call the fragment spells counts as a naming of the called function
for unseen-reach, exactly as if the fragment were written in the includer:
the file reads as it does when the same block is written directly in the
including file.
A block-level declaration removes no credit from a file libtest certainly
runs (#19985).
Within one source file, a block naming a file that an item-level
declaration of that source file also loads records nothing: the two are
compared by the file they name, not by their spelling, and an item-level
declaration inside an inline module, with or without a `#[path]`, counts
only when neither it nor a module around it carries a `cfg` other than a
plain `#[cfg(test)]` or a `cfg_attr` that can add a `cfg` or a `path`.
A top-level declaration is compared this way only with a block outside
every inline module; against a block inside one, where the file's module
directory decides whether the two name one file, the pair is left to the
rule across files, so outside a proven integration-test root it stays
withheld.
Across files, the block is set aside only when the run is proven by an
integration-test root Cargo discovers and runs (`tests/<name>.rs`, or
`tests/<name>/main.rs` with no `tests/<name>.rs` beside it): an
item-level declaration of such a root loads the file, or the file is such
a root itself, and every block naming it sits below that root's `tests/`
directory. The file, and the files its item-level copy loads, then read as
they do without the block. An item-level loader in any other file (a
module, a file nothing loads, a switched-off target, another package)
proves no run, so the withholding stays.

The suspect prefilter ignores `mod` declarations inside comments and string
literals (#6979); those mentions cannot spare an unchanged test file the
authoritative module walk. A real `mod` mention spares a test file the walk
only when the declaring file is itself a target root or is spared the same
way (#19651), so a file declared only by an unbuilt `tests/common/mod.rs` or
by a stray file no target builds is checked by the walk and dropped. Literal `#[path]` and `include!` hints still retain
their conservative over-approximation, and an incomplete walk still keeps
the file. Ordinary `cfg(test)` declarations and renamed literal-path modules
retain their eligible tests, including nested fixture directories.

A test file a built test target loads reads as the same source declared with
`mod` (#19210). A `#[path]` in any `tests/` file leaves every `tests/` helper
without a placed call identity (the layout cannot say where a remapped module
sits), so a check helper's call of the owner read `infection_unknown`. A
same-file call of a free helper needs no placement, so the helper takes the
same-file lexical identity, but only when the file is proven loaded by a built
target. That identity answers wherever the placed identity would (entry rows,
chain edges and the unresolved-identity decline alike), so a loaded helper never
reads above its `mod`-declared twin. The same proof covers a plain
`mod`-declared helper file in a package whose other `tests/` file uses
`#[path]`, which reads as it would without that `#[path]`. The proof: every edge from the file up to its root is a resolved module edge that
is the file's only parent and an item-level `mod name;` or one literal
`#[path = ".."]` (no `..` segment, not absolute; a `.` segment or doubled
separator is refused too), at most four edges deep, with no `cfg` or `cfg_attr`
on it (an attribute that holds a comment counts as one), directly in the loader's file, outside any inline module, function body
or macro; no file of the chain is a symbolic link or carries an inner
`#![cfg(..)]`; and the root is a `tests/<name>.rs` target Cargo discovers
(`autotests` on, no target `path` in the package or `tests/` directory) that no
`[[test]]` table of that name replaces (`harness = false`, `test = false`,
`required-features` and a moved `path` all do), and in edition 2015, or an
edition not read from the package's own manifest, no `[[test]]` table at all
unless `autotests = true`. A default `mod name;` vouches for the child only when
the child is `name.rs` or `name/mod.rs` beside the parent or in the parent's own
directory, and no `#[path]` of the same parent, gated or not and however its
literal is spelled (`./`, `..`, doubled separators), lands on that child; and only
calls that stay inside the file (bare, `self::` or a path into the file's own
inline modules, never `super::` or `crate::`) take the same-file identity. The package must also have no
include limitation, lexical-fallback file, unresolved `#[path]` or item-position
macro that could add an unmodeled load. A loader no target builds (a
subdirectory of `tests/` nothing loads, `autotests = false`, an explicit list
that omits it, a shadowing `[[test]]`), a conditional or computed loader, a
file loaded twice, a bench-only loader, a multi-file `tests/<name>/main.rs`
root and every `include!` keep the layout reading. An `include!`d fragment
stays uncredited on two independent grounds: its scopes are its includer's, and
its assertions are refused as `rust_assertion_context_unestablished`.

At item granularity, the typed `FunctionSourceRole` model (#3531)
classifies each function: `Production`, `TestAttribute` (exact
supported test-defining attribute; registers an executable
`TestFact`), `CfgTestModule` (historical serialized name for evidence-only
functions gated directly on test or inside a test-required module, also
used for compiled-out test items), `HarnessHelper` (demoted member of a
registered `harness = false` target), and
`RegisteredTestAttribute` (promoted through a repository-
governed `[analysis.test_harnesses]` registration, #3532), and
`ParameterizedExpansion` (expansion of a parameterized-test macro
registration; registers executable tests), and `TestInputGenerator`
(manifest- and namespace-verified `Arbitrary` stimulus; registers no
executable `TestFact`, #11545).
Direct function gates use the same `cfg_predicates` authority as module
gates and survive parser/lexical fact normalization without registering
helper `TestFact`s. A test conjunct requires evidence role;
`cfg(any(test, feature = "slow"))`, `cfg(not(test))`, and `cfg(tests)` do
not establish test-only role.

Attribute-driven executable-test membership is authoritative; filenames,
imports, and macro suffixes never establish that membership.

`TestInputGenerator` uses verified dependency and trait identity instead of
executable-test membership. Candidate-side changed lines strictly inside an
unambiguous hand-written `Arbitrary` method remain visible as `static_unknown`
(class and probe family), with an explicit test-stimulus explanation. All
RIPR stages remain unknown; no executable test, reach, oracle, or canonical
product-test gap is credited. Guidance asks the user to review input
distribution and shrinking rather than asserting a missing product test.

This bounded route admits conventional single-package `src/lib.rs` and
`src/main.rs` roots in editions 2018, 2021, or 2024 whose sole mandatory
dependency is one verified registry provider: `quickcheck`
(`quickcheck::Arbitrary`), `proptest` (`proptest::arbitrary::Arbitrary` or
`proptest::prelude::Arbitrary`), or `arbitrary` (`arbitrary::Arbitrary<'a>`,
lifetime arguments only). The provider is the dependency key; another
provider's trait path is not admitted. The trait is spelled either by a
qualified provider path, with or without a leading `::`, or by a single name
that a non-glob provider import directly in the impl's own module binds,
including `use quickcheck::Arbitrary as Arb;` (a same-module item of that name
would collide with the import). Only module-level impls count, never impls in
a function body, and never an impl item that carries any attribute itself:
the parser derives a method's role from the method and its modules, not from
attributes on the enclosing impl, so `#[cfg(test)] impl quickcheck::Arbitrary
for T` keeps its methods' ordinary role (the product reading, not the
stimulus reading).

Files reached from an admitted root through plain top-level out-of-line
`mod name;` declarations (`dir/name.rs` or `dir/name/mod.rs`, exactly one
indexed) are admitted the same way, with every file on that chain
namespace-checked. A refused file taints every file under its module
directory, whichever root reaches that file: `src/lib.rs` and `src/main.rs`
may declare the same module, and a file is admitted only when no walk from
either root refused it or an ancestor. A refused crate root's module
directory is `src`, so it taints the other crate root as well, which it can
load as a module (`mod main;` or `mod lib;`). A refused file whose module targets
cannot be bounded (no parsed syntax, or a module item carrying an attribute
other than `#[cfg(test)]`, such as `#[path]`) refuses every generator in the
package. `#[path]` modules, out-of-line children of inline modules, and
undeclared files establish no role. A method has the role only when it lies
inside an admitted impl and its own impl names the same trait spelling. A generator in a `#[cfg(test)]` module, inline or out of line, keeps
its `CfgTestModule` evidence role and stays silent like any other test-only
helper: the generator role demotes only what would otherwise be product
source.

The namespace check is file-wide. It refuses any type-namespace binding of
the provider name (any `fn` named like the provider is value namespace and
is exempt),
`extern crate`, `macro_rules!`/macro definitions, macro invocations outside
function bodies, imports other than non-glob paths rooted at the provider,
`crate`, or `super` that do not rebind the provider name or a trusted
built-in (plus `use super::*;` inside an inline module), imports carrying a
visibility (`pub use`, `pub(crate) use`) or an attribute, and attributes
other than standard derives, `#[cfg(test)]` and `#[test]`. Compiler/configuration
overrides retain ordinary analysis. This is not general Rust name
resolution: a trait or function merely named `Arbitrary` or `arbitrary`
establishes no generator role.

`#[derive(Arbitrary)]` generates no hand-written generator and establishes no
role. A derived type is product data shape: a change to its fields or to its
product methods keeps the ordinary product reading, and the derive is an
unrecognized attribute that refuses its file, so no hand-written impl in that
file is admitted either. Glob provider imports (`use proptest::prelude::*;`),
dev- or target-specific provider dependencies, and multi-dependency crates
also retain ordinary analysis.
Removed-only subjects, method boundary lines, shared production lines, and
nested production helpers retain ordinary analysis. Repo-wide analysis omits
unambiguous generator evidence from the production subject inventory; adjacent
production subjects remain eligible.

For the existing workspace wrapper-macro alias rule, a direct automatic
`src/bin/<name>.rs` target uses its own root alias for `#[crate::test]`
(#10141). Manifest authority must confirm automatic binary discovery and
the existing default-target constraints, including Cargo's edition-specific
automatic-discovery default. The new route refuses missing
manifest authority, local reexport prefixes, shadowed macro-crate prefixes,
globs, and packages with indexed module/include edges or an incomplete
module scan. Nested binary helpers and explicit targets with automatic
discovery disabled remain unresolved. Library and sibling-binary aliases
cannot supply the binary's binding. Existing unique proc-macro and cfg
checks still apply; this does not trace a macro expansion or resolve an
unchanged dependency outside the index.

The review-comments test-edit path (`diff_test_changes`) loads the changed
file's crate root and a path-bound wrapper crate within the disclosure budget
so an added module-level `#[crate::test]` function is attributed as a test
edit. Companion functions do not contribute coordinates; only functions in the
changed file may match added or removed lines. Path-bound wrapper identity is
read from the consumer manifest blob at the requested head, not the live
worktree. Registry dependencies, workspace-inherited deps, missing companions,
and custom `[lib] path` roots stay uncredited rather than inventing a test
role (#10141).

For a binary-root alias, manifest dependency authority must bind the imported
crate name to the indexed proc-macro library; a registry, wrong-path, missing,
or ambiguous dependency does not gain credit from a workspace namesake. In a
committed-history analysis, Cargo manifest authority comes from the committed
snapshot. A changed Cargo configuration that cannot be resolved against that
snapshot, including a symlinked manifest or Cargo configuration, refuses the
new binary route. The alias must directly name the macro in the dependency;
intermediate paths remain unresolved rather than assuming a reexport.

Diff lines without a function owner consume the composer's existing
`SourceRoleProvenance` (#3695). They are evidence-only when the provenance
has no unresolved edge and contains a test-required edge, and the child
has parser-backed facts. Empty, missing, production, or unresolved
provenance and lexical-fallback children retain production eligibility;
function-owned lines retain their `FunctionSourceRole` decision. This
includes field declarations in regular, literal-path, and transitive
test-required module children. It does not register executable tests or
change the contextual-role producer.

A `custom_harness` registration grants its file-wide evidence role
(and the registry's helper demotion and trial-subject derivation)
only after its target validates against the workspace's Cargo
target metadata (#3608; metadata-sourced since #3634): the target
must match a declared `[[test]]` target — explicit `path = ...` or a
name-only entry resolved to its autodiscovery shape — whose effective
`harness` flag is `false`. Membership and target identity come from
`cargo metadata` itself: each batch runs one bounded
`cargo metadata --no-deps --offline` probe against the analysis root
(the child cwd is anchored there, so a caller running inside another
workspace cannot have the probe rejected as a foreign manifest), and
its `packages[].targets[]` inventory is the authority for both the
member set and the test-target list. That resolves exactly the shapes
the previous manifest TOML emulation approximated or dropped:
`[workspace.dependencies]` inheritance (an inherited path dependency is
a member), character-class member globs (`crates/[ab]` expands),
`[workspace.exclude]` (cargo matches exclude patterns as literal path
prefixes — a wildcard component matches no member, a bare `dep` prefix
excludes the subtree, and a literal member entry beats its
parent-prefix exclusion), and regular/dev/build path dependencies. The
exclude x path-dependency precedence is contested upstream; cargo
resolves it exclude-wins on the pinned toolchain (verified empirically,
direct and nested), which is also the under-credit direction, so the
behavior is pinned rather than chosen. The `harness` flag is absent
from metadata output by construction (verified on the pinned
toolchain), so the flag premise still comes from parsing the owning
package manifest's `[[test]]` entries — explicit path spellings and
name-only `tests/<name>.rs` defaults alike; cargo keeps declared `..`
segments in `src_path` as spelled, so declared paths and registration
targets resolve lexically on both sides. Conflicting flags across
owning manifests — the same path claimed by two packages — are
ambiguous ownership and fail closed. A target missing from the
inventory is `target_not_declared`; a target present without any naming
manifest entry is autodiscovery, whose libtest default
(`harness = true`; cargo resolves edition, `autotests`, and the
directory-versus-file layouts itself) is `harness_flag_conflict`. Any
unresolvable state — no cargo binary, a workspace cargo rejects (a
broken member manifest, a virtual manifest carrying a target table, a
glob member without a manifest), a probe that outlives its deadline, or
an unreadable probe output — yields `manifest_unavailable`: the
registration grants nothing, never over-credits, and the file keeps
its ordinary classification, so a misdeclared target that ordinary
classification treats as production keeps seeding production seams
while a target in a `tests/`-style or Cargo-discovered evidence
layout keeps its evidence role. Every file-wide evidence surface (diff
seeding, repo seam inventory, LSP scope partition) consumes the same
validated grant, so the degradation is identical everywhere, and the
classified-seam caches bump their schema generations so pre-#3634
entries cannot serve classifications that bypass the validation.

The classified workspace key also binds raw Cargo configuration used by that
metadata premise: both Cargo configuration filenames at the selected root and
its ancestors, effective Cargo-home configuration, repository toolchain files,
and the Cargo/toolchain command environment. Creation, edits, renames, deletion,
and malformed bytes participate independently of HEAD and Rust source bytes.
Cargo-home discovery follows Cargo's canonical resolver, including OS-home
fallback for absent or empty environment values. Relative home paths resolve at
the metadata command's selected root, independently of the RIPR caller's cwd.
Only genuinely unavailable discovery withholds classified provenance and reuse;
successful fallback still binds the discovered home's configuration bytes.
Directory and parent authority use canonical paths when filesystem resolution
succeeds, including Windows verbatim spelling. Failed resolution conservatively
preserves the original spelling; the resolved home's parent never substitutes for
the original home's configuration-relative parent. Distinct homes and symlink
aliases with different parent contexts stay distinct. Raw command-environment
values remain bound separately;
changing the spelling of an actual environment value need not preserve the key.
An unreadable, non-regular, or over-budget configuration identity cannot admit or
publish full or compact classified evidence. Per-file parser facts remain usable;
prior entries are preserved so reverting the configuration restores warm reuse.
This identity does not apply the separate Anyhow eligibility policy or establish
an atomic snapshot under concurrent filesystem changes.

The opt-in joins the check-artifact config identity as
FindingAffecting (`CHECK_ARTIFACT_CONFIG_IDENTITY_VERSION` 1 → 2) and
the repo-exposure consumed-config list; the workspace cache key already
hashes the `ripr.toml` text, so no generation bump is required for it.
The #3532 harness registry joined the same identity as FindingAffecting
(2 → 3, canonical length-prefixed encoding pinned byte-for-byte).

### Shared-line eligibility

Function ownership is line-granular. When a production fn and an
evidence-role fn open on one physical line, that opening line stays
production-eligible (fail closed, no column attribution); later lines inside
the evidence fn's body remain test evidence.

A helper `fn` declared inside an evidence-role (`#[test]`) function is indexed
with a production role of its own. It is still part of the test: a strictly
enclosing evidence-role function makes its lines test evidence, so a diff that
only adds such a helper yields no probe (#9177). A same-start-line sibling is
not enclosing. `TestInputGenerator` is excluded from that enclosing-helper
rule: a nested helper retains its own production role and probe eligibility.

### Index normalization ownership

Whole-index source-role normalization borrows its exact identity keys
(file, start/end lines, name and full body) and per-file test references.
It does not allocate another owned body for every lookup key. Generation-owned
fact arenas retain payloads once for shared occurrences; per-file and flat
views keep independent ordered memberships. Per-file function memberships use
fresh handle-sized storage rather than retaining the consumed function-fact
vector allocation. Rebuilding a flat view clears its
membership, while unreachable payloads are reclaimed during finalization, not
necessarily during normalization. Full body equality remains part of the
normalization key; explicit occurrence identity, rather than a name/span/body
match, governs storage sharing.

The per-file and global test/function order and role semantics remain identical
to the previous owning-map implementation. When those existing role laws require
different local and flat roles, the occurrences split rather than overwrite each
other. Repeated membership is preserved. Readers borrow the owning generation;
a view cannot retain it after the index is released. Wire serialization remains
the expanded legacy representation, and per-file cache DTOs remain owned. Whole
index deserialization preserves independent expanded occurrences; it does not
promise to reconstruct shared ownership from equal content.

Cancellation in these walks refuses the partially normalized index. Finalization
validates memberships before compaction and observes cancellation before return.
Complete corpus/source facts still scale with input size; this ownership contract
is not a measured throughput, peak-RSS, constant-memory, or reduced-coverage claim.

Cross-type executable-test payload sharing (#5127) is a separate follow-through from
this flat/file arena repair (#5026): it shares the common body/call/literal/attribute/shadow
fields between a `FunctionFact` and its paired executable `TestFact` via generation-owned
`SharedFactSlice` backing without reopening flat/file ownership or broad identifier interning
(#1924 remains profile-gated).

## Required Evidence

- A verified generator edit retains a visible finding with `static_unknown`,
  a stimulus explanation, no canonical gap, and no executable-test credit;
  lookalikes and ambiguous ownership retain ordinary production analysis.

- A changed Cargo bench seeds no production probes but stays in
  changed-file accounting: pinned by the `benches_harness_evidence`
  corpus fixture (four bench findings on main, zero after the slice) and
  an in-crate regression test verified failing on main.
- A declared `[[test]] path="src/contract_test.rs"` target's plain
  harness helper seeds no production probes while the same-shaped
  undeclared `src/unconfirmed_test.rs` stays a production subject;
  disabling the declared-target branch makes the fixture fail
  (discriminating-power proof).
- A changed root `xtask/src/**` file seeds diff probes while a changed
  unannotated helper under `xtask/tests/` in the same diff seeds none;
  removing the exemption drops the automation file to zero candidate
  lines, and widening it to any `xtask` path component makes the
  `xtask/tests/` helper produce findings (both verified failing).
- The opt-in restores production analysis for the selected target only;
  sibling test targets stay evidence-only.
- Layout pins: nested `examples/<dir>/src/**` and
  `benches/<dir>/src/**` are production; `<dir>/<name>.rs` and
  `<dir>/<name>/main.rs` are evidence; `tests/` any-segment remains
  evidence; `src/test_helper.rs` remains production.
- Manifest parsing pins: explicit paths extracted, entries without
  `path` contribute nothing, malformed TOML yields no targets,
  autodiscovery flags do not drop explicit targets.
- BOM pins: a leading UTF-8 BOM is stripped before the module-graph scan,
  exactly as rustc drops it, so a BOM-prefixed module file walks the same
  as the identical file without one; the strip also applies to literal
  `include!` fragments whatever their extension, and a BOM must never turn
  a complete walk incomplete (which would retain rather than reject an
  uncompiled test). Pinned by the in-crate regression test
  `a_leading_bom_does_not_change_the_module_walk` against all three BOM
  placements (#9009); a golden-fixture or honesty-corpus graduation is
  precluded because the repository text-encoding gate (itself an honesty
  control: a BOM is invisible in review) forbids BOM bytes in tracked
  files, so the runtime test is the graduated control.
- Config pins: the opt-in parses as relative paths, joins the identity
  canonically, and absolute paths fail closed with a named error.
- Never-compiled tests (#6293): a `#[test]` function whose own `cfg` is false
  in a test build (`cfg(any())`, `cfg(not(test))`) is not a test fact, so it
  cannot be named as reaching or observing a change. A `cfg` ripr cannot
  evaluate (feature, target, custom atoms) keeps the test. `cfg_attr`
  composition is evaluated by the shared cfg authority. The direct
  `cfg(any())` case is pinned by `fixtures/rust_test_under_false_cfg_not_grip`.
  On the lexical fallback, a bounded balanced scan that skips comments joins
  a function's own gate, so a never-true cfg longer than 32 lines or separated
  by a comment is still not credited (#7043). An unclosed `#[`, or a gate past
  that scan's byte budget, still fails open (the test stays discovered).
- `#3273`'s inline `#[cfg(test)]` controls and `#3286`'s helper-evidence
  regression tests remain green.
- Module-tree seeding (#4435): an undeclared `src` file and an undeclared
  file beside a non-`src` library root seed nothing while their declared
  siblings seed, and only such files, never an unreached fixture or
  `tests/data` source, record the limitation; a module only a replaced
  default `src/lib.rs` declares seeds nothing; an external root's module seeds and relates the tests of
  every declaring package; `#[path]`, `include!`, nested inline and
  raw-identifier edges seed; a `#[path]` module outside `src/` that the
  production root mounts seeds while an unmounted sibling and a file only a
  test target mounts do not (#15264); an undeclared `src/main.rs` (and the
  module it mounts), `src/bin/*.rs` or `src/lib.rs` under `autobins` or
  `autolib = false` seeds nothing while the discovered or declared control
  seeds (#15877); a module mounted only behind `#[cfg(any())]` or a
  `cfg(any())` inline module seeds nothing while the unconditional and
  feature-gated controls seed (#15877); an unknown tree (`cfg_if!`) keeps seeding;
  the LSP partition drops the same anchors. Each walk regression pairs a
  reached file with a true orphan so neither direction goes unpinned.
- Unbuilt tests (#6965): a test in a file no `mod` declares (unchanged,
  or added by the diff) and a `tests/` file that `autotests = false`
  leaves undeclared relate to nothing, while the declared file and the
  name-only `[[test]]` target keep their relation.
- Repo scans (#6979): an undeclared file under `src/tests/` supplies no
  related test to the repo seam inventory or to repo findings, while the
  same file declared by `src/tests/mod.rs` keeps its relation.
- Repo scan exceptions (#6979): a `tests/ui/` pass file a running trybuild
  runner selects keeps its relation, while one that no runner selects, or whose
  runner is `test = false`, `#[ignore]`d or compiled out, does not; a
  registered directory-style `harness = false` root keeps its grip, and the
  unregistered one does not. On a diff the registered root relates its trial
  and reads `static_unknown` as the flat form does.
- Shadowed integration tests (#19189): `tests/gate.rs` and
  `tests/gate/main.rs` beside an explicit `[[test]] name = "gate" path =
  "checks/gate.rs"` (also under an explicit `autotests = true`) are not
  evidence, while a same-named entry without `path`, an entry whose `path` is
  the file, a different name and a hyphen/underscore spelling difference keep
  the file's relation.
- Submodules of a shadowed root (#19212): `tests/gate/helpers.rs` declared
  only by a shadowed `tests/gate/main.rs` is not evidence, while the same
  layout without the shadowing entry, with an explicit target of another
  name, or with the built explicit target loading the file keeps its reading.
- Shadowed-root leftovers (#19642): a `tests/gate/helpers.rs` that both a
  shadowed `tests/gate/main.rs` and the built explicit target load reads as
  it does when the shadowed root does not exist, while an unshadowed root
  keeps it a two-parent module; a `tests/gate/data/h.rs` only the shadowed
  root loads through `#[path]` is not evidence, also when it sits outside
  `tests/`, while an unshadowed root or a built loader keeps it related; a
  file the shadowed root names only through a `cfg_attr`, macro-made,
  disabled or dangling `#[path]` or a non-literal `include!` does not rise
  to `exposed`, and neither does one that is also a bench, an example or a
  `[[test]]` target `cargo test` skips, or whose second loader is such a
  target; a module the package's library also loads keeps the files its
  `#[path]` compiles in another package, and a shadowed root naming a file
  above the workspace causes no read of it.
- Block-level loaders (#19920, #19984, #19985): `tests/real.rs` with
  `mod m { fn f() { #[path = "strong.rs"] mod strong; } }` gives the tests
  of `tests/m/strong.rs` no credit; with `mod m { #[path = "x/s.rs"] mod a; }`
  and `fn f() { #[path = "x/s.rs"] mod b; }` the block-only `tests/x/s.rs`
  gets none either, since the item-level declaration loads
  `tests/m/x/s.rs`; a `tests/N/strong.rs` that `tests/real.rs` loads from a
  block and `tests/other.rs` loads at item level stays `exposed`, and so
  does a `tests/other.rs` target another target names from a block.
- Non-running `main.rs` roots (#19999): `tests/m/c.rs` declared by a
  `tests/m/main.rs` that a renamed `[[test]] name = "mm" path =
  "tests/m/main.rs"` table keeps from libtest (`harness = false`,
  `test = false`, or an unmet `required-features`), a `tests/c/main.rs`
  holding its test under `autotests = false`, and `tests/h/c.rs` loaded by a
  `#![no_main]` `tests/b.rs` are not evidence, while the same layouts with a
  running table on the file, a default-met `required-features`, a declared
  target under `autotests = false`, or no `#![no_main]` keep their relation.
- Comment/string module mentions (#6979): an unchanged orphan named only
  inside a block comment, nested block comment, doc comment, plain string or
  raw string supplies no related test; real `cfg(test)` and renamed
  literal-path modules retain their test, and incomplete walks retain credit.
- Unbuilt declarers (#19651): `tests/common/inner.rs` declared only by a
  `tests/common/mod.rs` that nothing declares, and `tests/common/mod.rs`
  declared only by a stray `notes/stray.rs`, are not evidence, while the same
  files declared through a built `#[path]` module or a nested `mod` chain from
  `src/lib.rs` stay related.
- Unresolved `#[path]` routes (#4435): a file reached only through a
  `cfg_attr` path target, its child, or the `cfg_attr`-only default
  resolution records the limitation naming the declaration, while a
  resolved sibling, a comment-only change, a file a plain `#[path]`
  never loads, and a `cfg` predicate's own `path = ".."` do not.

- Loaded test files (#19210): a check-helper test file a built
  `tests/<name>.rs` loads through a literal `#[path]` module, directly or
  through up to three loader files (four module edges), reads as the
  `mod`-declared source, and a plain `mod`-declared helper file in a package
  whose other `tests/` file uses `#[path]` reads as it does without that
  `#[path]`; the
  unloaded, `autotests = false`, explicit-list, shadowed `[[test]]`,
  `harness = false`, `cfg`-gated loader or file, `cfg_attr` path, computed
  path, inline-module, function-body, macro-written, doubled, `..`, bench-only,
  missing-file, comment-only, multi-file-root, symlink, same-stem `mod`
  beside a gated `#[path]`, commented `cfg`, edition-2015 `[[test]]`,
  `super::`-qualified call and `include!` controls
  each keep the class main gives them.

- The repo production contract carries over exactly: `xtask/`, files
  without a `src` component, and `tests.rs` stems stay non-production;
  the single declared divergence is nested-src layouts under
  `examples/`/`benches/` (not Cargo-discoverable targets, production
  in diff mode since before #3283).

## Required guards


- No filename-only classification: an unconfirmed convention name is a
  production subject.
- The opt-in never leaks to sibling targets.
- Evidence files stay indexed; no evidence path is dropped from the
  index or from related-test discovery.
- `TestFact` registration remains attribute-driven only.
- A `custom_harness` registration never grants file-wide evidence role
  without a confirmed `harness = false` Cargo declaration (#3608): a
  misdeclared target keeps its ordinary classification — targets that
  ordinary classification treats as production keep seeding production
  seams, while `tests/`-style or Cargo-discovered evidence layouts stay
  evidence-only — and the conflict is recorded as a typed limitation
  naming the target.

## Acceptance Examples

1. [abstain] Accept: `benches/exposure.rs` changed → indexed, counted as a changed
   file, zero production findings.
2. Accept: a manifest-built `build.rs` or `xtask/src/main.rs` changed →
   probes seeded and the editor pins them.
3. [abstain] Accept: a `build.rs` under `build = false` or outside any package seeds
   nothing; `fixtures/**/build.rs`, `metrics/**/source.after.rs`, and
   `benches/common/mod.rs` stay evidence.
4. [abstain] Accept: `[[test]] path="src/contract_test.rs"` → helper in it is
   evidence.
5. Accept: `src/unconfirmed_test.rs` without a declaration → production.
6. Accept: `production_like_targets = ["tests/api_contract.rs"]` → that
   file analyzed as production (a sibling target stays evidence; see
   example 10).
7. Accept: a `custom_harness` registration on a declared
   `harness = false` target (explicit custom path or name-only entry on
   the conventional layout) → adapter subjects for its registered trials;
   the same registration against an undeclared or `harness = true` target
   → typed limitation, no demotion, and a production-classified target
   keeps seeding production seams (#3608). The evidence role of the
   target's own helpers is example 11.
8. Reject: a bench harness call (`criterion_main!`) becoming an
   obligation.
9. Reject: a `test_*.rs` name alone excluding a production file.
10. [abstain] Accept: under `production_like_targets =
    ["tests/api_contract.rs"]`, a helper in `tests/other.rs` stays evidence
    → zero production findings, even when its test pins the helper.
11. [abstain] Accept: a helper in a declared `harness = false` target with
    a `custom_harness` registration (file-wide evidence role), or in an
    evidence-layout `harness = true` target whose registration is refused,
    stays evidence → zero production findings (#3608).

## Test Mapping

`analysis/facts/quickcheck_generator_tests.rs` pins stimulus and shrinking,
provider/target/configuration identity refusal, lookalikes, nested helpers,
and shared/boundary-line ownership (#11545).
`tests/arbitrary_generator_shapes.rs` pins, through the public check
pipeline, imported and aliased QuickCheck spellings, proptest and `arbitrary`
providers, sibling and nested module generators, silent `#[cfg(test)]`
generators, and product readings for glob imports, other-scope imports,
local trait imports, another provider's trait, `#[cfg(test)]` on the
generator impl item, `#[path]` and undeclared
modules, opaque root expansions, a module shared with a refused sibling
root (positive twin: both roots clean), a child import rebinding the provider
name, a derive in the generator's file or beside a non-generator trait impl,
a `#[derive(Arbitrary)]` product method, and a compiler wrapper. The
rust-verdict-corpus `arbitrary_*` cases pin the same shapes against runtime
truth.
`tests/quickcheck_generator_rendered.rs` exercises the public analysis
pipeline and JSON/human rendering for a verified generator, a local trait
lookalike, and an ordinary function named `arbitrary`. The Rust adapter repo-mode
control pins generator omission and the adjacent production gap.

The generator, repo-mode, and rendered fixtures execute their real assertions in
the same compiled test executable under explicit plain compiler-admission
variables (#13285). The child retains profiling variables and instrumentation;
the parent environment is unchanged. A 30-second isolated process owner requires
successful completion and an acknowledgement of the exact test identity after
its assertions. Zero selected tests and another test's acknowledgement refuse.
Unit and integration targets compile the same private child helper, selecting
the original test identities within their own executables. The wrapper-refusal
controls first replay the same fixture's plain positive, then inject one nonempty
wrapper in a separate child and require ordinary production analysis, including
JSON/human output for the rendered fixture. The existing compiler/configuration
refusal controls also run in a plain child, so an ambient coverage wrapper cannot
satisfy their negative assertions. Production provider admission and #11545's remaining
source/configuration and corpus scope are unchanged.

`crates/ripr/src/analysis/workspace/source_role/tests.rs` unit tests pin the layout rules,
Cargo-autodiscovery shapes, override priority, windows normalization,
the seeding/evidence partition, and the cargo-fuzz harness test-evidence
rule (`cargo_fuzz_harness_is_test_evidence_even_when_declared_as_a_bin`). `analysis/workspace/cargo_targets.rs`
pins manifest extraction and the #3608 harness-target Cargo verdict
(declared, harness-enabled, undeclared, manifest-unavailable) against
real `cargo metadata` workspaces (#3634): metadata-sourced membership
(workspace-inherited path dependencies, character-class member globs,
wildcard exclude patterns, exclude x path-dependence precedence,
recursive member globs), the fail-closed probe boundary, and the
manifest-sourced `harness` flag.
`analysis/facts/harness_registry` pins the conflict limitations and the
degraded per-function behavior for misdeclared targets, and
`analysis/language/rust/mod.rs` pins the diff-path seeding flip alongside
diff seeding
(bench gap regression, declared-target confirmation with a probeable
helper, opt-in restore). `config/tests.rs` pins parsing, identity
classification, and absolute-path rejection.
`analysis::source_role_corpus` loads the retained conformance corpus
(`crates/ripr/tests/data/source-role-corpus/cases/`) and pins
executable-test membership, layout classification, naming-lookalike
rejection, and cfg-variant equivalence against `facts::build_index`.
`analysis/syntax/module_tree.rs` pins the per-file edge scan and every
construct that makes it incomplete; `analysis/workspace/module_graph.rs`
pins the package walk, each false-orphan path the #4556 reviews
found, and the leading-BOM strip for module files and literal `include!`
fragments (#9009); `crates/ripr/tests/rust_discovery_comments.rs`
pins end to end that a BOM-prefixed module walk, `#[path]` rename, and
`include!` fragment behave exactly like their BOM-free counterparts. `analysis/language/rust/mod.rs` pins the diff-level module-tree
seeding and `lsp/diagnostics.rs` the matching editor partition.
`analysis/test_changes.rs` pins that an added module-level `#[crate::test]`
function is a review-comments test edit when the unchanged crate root aliases
a path-bound wrapper, and that missing aliases, `#[crate::tests]` lookalikes,
and foreign imports stay uncredited. It also pins that an overlapping
companion test line does not credit a production edit, and that a dirty
worktree manifest cannot override or invent wrapper identity against the
requested head.
`cargo xtask check-rust-source-role-authority` structurally rejects
consumer-side role re-derivation and inventories the approved
`rust_index::is_test_file` consumers. Its production regions come from
the parser-backed authority (`xtask/src/rust_region_scan.rs`, #3631);
the honored cfg-test spelling stays exactly `cfg(test)` so the exemption
inventory is unchanged, and a parse failure degrades to a disclosed
verbatim scan instead of a second lexical authority.

## Non-Goals

- No assertion-form parity (#3284 owns it).
- No public output/gate role projection (#3285 owns it).
- No cache-generation bump: the workspace cache key hashes the
  `ripr.toml` text, and the fact/classification schemas are unchanged by
  this slice (`FunctionFact.is_test` semantics untouched).
- Custom-harness classification now exists only through the explicit
  repository-governed registry (`[analysis.test_harnesses]`, #3532):
  exact registrations authorize evidence role, adapter-established
  subjects, and typed limitations; nothing is inferred from filenames,
  imports, macro suffixes, or function names. Generated-file
  classification without a real producer remains deferred.

## Implementation Mapping

- `crates/ripr/src/analysis/facts/quickcheck_generator.rs` and `test_styles.rs` — bounded
  provider identity and the generator item role (#11545).
- `crates/ripr/src/analysis/facts/role_composition.rs` — out-of-line `#[cfg(test)]` module
  grants override the generator role.
- `crates/ripr/src/analysis/probes/diff.rs` and `analysis/classifier/test_input_generator.rs`
  — retained generator subjects and explicit stimulus uncertainty.
- `crates/ripr/src/analysis/language/rust/mod.rs` — preserves the generator canonical-gap
  refusal after public-pipeline classification.

- `crates/ripr/src/analysis/workspace/source_role.rs` — the typed file-role model.
- `analysis/facts/` — item-role producers: the facts builders, the
  cfg-predicate authority (`cfg_predicates.rs`), the harness registry
  (`harness_registry.rs`, #3532), role composition
  (`role_composition.rs`, #3533), and the test-style normalizers.
- `crates/ripr/src/analysis/source_role_corpus.rs` — the conformance corpus driver.
- `crates/ripr/src/analysis/harness_projection.rs` — the typed harness projection.
- `crates/ripr/src/analysis/workspace/cargo_targets.rs` — manifest enumeration,
  workspace-root-anchored.
- `crates/ripr/src/analysis/syntax/module_tree.rs` and
  `analysis/workspace/module_graph.rs` — module-tree edges and the
  target-root walk behind the orphan and external-root evidence (#4435).
- `crates/ripr/src/analysis/language/rust/mod.rs` — diff seeding and repo production set.
- `crates/ripr/src/analysis/seam_inventory.rs` — inventory and count production sets.
- `crates/ripr/src/config.rs` + `config/model.rs` — the opt-in, its identity role, and
  the consumed-config list.

## Metrics

No new metric; existing counts now exclude bench/example harness
plumbing from production denominators by the same authority.
