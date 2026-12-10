# RIPR-SPEC-0407: A call spelled through a workspace dependency carries reach and the boundary input across the crate edge

Status: proposed

Owner: product / analysis

Created: 2026-11-02

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #11401

Linked PRs:

- None yet

Support-tier impact:

- No tier change. Rust static analysis stays advisory. A change can now read
  `exposed` through one more call shape; nothing is claimed beyond what the
  same-crate chain already claims, and no runtime outcome is claimed.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml` and
  `policy/doc-artifacts.toml`.
- No output schema change.

## Problem

Workspace `wscore` holds `pub fn discount(price)` and `app` holds
`pub fn checkout(price) -> u32 { wscore::discount(price) }`. The only test is
`app/tests/t.rs`: `assert_eq!(checkout(100), 90)`. When `discount`'s
`price > 100` becomes `price >= 100`, the test passes the boundary input 100
straight through and pins the result exactly, so it notices the change. ripr
read it as `no_static_path` with `transitive_reach_unresolved`, for two
separate reasons:

1. The helper-transfer chain (RIPR-SPEC-0159) binds a test's argument down a
   chain of same-workspace calls and pairs an exact pin on the entry's result
   with the boundary. It knew calls spelled by bare name and calls spelled
   through an own-crate module path (#8999). A call spelled through another
   crate (`wscore::discount(..)`) was "not statically splittable".
2. In a virtual workspace the root manifest has no package of its own, so the
   index knew no member crate name. `use app::checkout;` in `app/tests` then
   read as an import from a foreign crate, and the test's call of the chain
   entry was never recognised in any member package. A wrapper and an owner
   inside one member read `weak` for the same reason.

## Behavior

### The cross-crate hop

A function `caller` calling the one function `callee` of the workspace is a
chain hop when every link is exact:

1. `callee` is the only function of its name in a workspace-complete index
   (the existing chain rule), a body-carrying free `fn` declared `pub`
   (unrestricted) that another crate names by a public path: at the top level
   of the library root file, or in a chain of public modules below it (see
   "A callee in a public module"). Never in an impl, a block or a binary
   target.
2. The manifests give exactly one name for `callee`'s library in `caller`'s
   package (`MemberCrates::library_dependency_name`): the library the callee
   is exported from has its root file at its package's `src/lib.rs`, the two packages differ, and the
   caller's `[dependencies]` (or `[target.*.dependencies]`) holds a path
   entry on the callee's package. The name is the entry's key: the callee's
   own library identifier, or the new name a `package = ".."` rename gives it
   (`disc = { path = "../wscore", package = "wscore" }` names the crate
   `disc`). Two entries naming the package (`wscore` and `disc`), or a key
   that another entry binds to a different package, are ambiguous and give no
   name. A `[dev-dependencies]` or `[build-dependencies]` entry is not
   visible to library code and gives no name. Registry
   and git entries, `[patch]` and `[replace]` of the name, Cargo config
   mentions and any unreadable or unexpected manifest give no name, exactly as
   they refuse the import authority this extends.
3. `caller` is production code (not a test, not under `tests/`) and mentions
   `callee` once, in one call fact, spelled `<crate>::<callee>(..)` (or
   `<crate>::<module>::..::<callee>(..)` with exactly the public modules the
   callee is in) with no other qualifier segment: no method call, longer path,
   leading `::` or generic argument. The one other spelling is a bare `callee(..)`
   after an import by name, below.
4. Nothing can rebind `<crate>`. In the caller's own file there is no `use`
   of the name, alias, glob, block-local item, or macro or `include` that
   could splice an item in. In every other file of the caller's package there
   is no textual `mod <crate>` declaration; other forms of rebinding in those
   files are not scanned.
5. `caller` invokes no macro that could hide an early return or a rebinding.

The hop is `module_qualified` (so every consumer without a cross-crate proof
keeps refusing it) and carries `crate_qualifier`, the path the call is spelled
through (`wscore`, or `wscore::pricing` for a callee in a public module). Only
the tail-forwarding rule reads it: the hop forwards the callee's result when
the caller's tail is exactly `<qualifier>::<callee>(..)` with no early `return`, no `?` and no
other shape (`+ 1`, a bound-then-shifted result, a branch). Argument binding
down the hop is the existing positional binder, so an argument the caller
computes (`price + 1`) binds nothing and the boundary input is not credited.

A bare call between two different member packages is a hop only through the
import below; otherwise it is never a hop (the root package keeps its
existing reading), so the member-package entry fix below cannot expose it by
accident.

### A bare call after an import by name

`use wscore::discount;` and `use wscore::{discount, ..}` (also
`use wscore::{self, discount}`) make a bare `discount(price)` the same hop,
under the same manifest name (renamed included: `use disc::discount;`), when
all of these hold in addition to rules 1, 2 and 5 above:

- `caller` is a top-level function of its file, and the bare name appears
  exactly once in its body, in one direct call;
- exactly one `use` in the file mentions the callee name. It is a top-level
  `use` with no attribute (`#[cfg(..)]`) and no visibility (`pub use`), whose
  path is `<qualifier>::<callee>` or whose list holds the bare `callee` under
  `<qualifier>` (`use wscore::pricing::discount;` and
  `use wscore::pricing::{self, discount};` for a callee in `pricing`; the
  qualifier is the crate name and the callee's public modules, exactly). An
  alias (`as d`), a glob, a path with other or missing modules, a nested
  list (`use wscore::{pricing::discount}`), a leading `::`, an import of the
  name from another crate, an import inside a function or module, and a second
  import of the name all refuse;
- the file declares nothing named `callee` (function, binding, parameter,
  closure parameter, item or macro; a struct field of that name is not a
  declaration in the namespace and does not refuse) and holds no
  `extern crate`, `include` or macro that could splice items in;
- nothing in the file can rebind `<crate>`, which is the rule 4 scan applied
  to the import form: no glob import, no item named `<crate>`
  (`struct wscore;`, `enum wscore`), and in every `use` (the import itself
  included) the crate name appears at most once, as the first segment of its
  path. So `use legacy as wscore;`, `use crate::shim::wscore;`,
  `use wscore::inner as wscore;` and an in-group rebind
  (`use wscore::{discount, inner as wscore}`) refuse, while a plain sibling
  `use wscore::other;` beside the import does not;
- no file of the caller's package declares `mod <crate>`.

A glob import (`use wscore::*;`) never names the callee, so a bare call after
only a glob stays unreached. The tail rule accepts the bare call as the whole
tail for such a hop; the single admitted mention is what is checked.

### A callee in a public module

`wscore::pricing::discount(..)` names a callee that sits in a module of
`wscore`. The path is read from the declarations (`cross_crate_path::public_path`),
never from the spelled call, and every link must be exact:

- the callee is a plain `pub fn` (not `pub(crate)`, `pub(super)`, `pub(in ..)`
  or any restricted form; `const`, `async`, `unsafe` and `extern` qualifiers
  are fine) with no attribute that can remove it (a `#[cfg(..)]`, or a
  `#[cfg_attr(.., cfg(..))]` that adds one; a `cfg_attr` that only adds
  documentation or lint attributes, such as `#[cfg_attr(docsrs, doc(..))]`,
  does not refuse), and is the only function of its name in its file, directly in
  the library root file, an inline module, or a module file;
- every module between the library root (`src/lib.rs`) and it is a plain
  `pub mod` with no attribute at all (no `#[cfg]`, `#[cfg_attr]`, `#[path]`,
  `#[macro_use]`) and whose own file, when it is a module file, has no inner
  attribute (`#![cfg(..)]` gates the whole module; the library root keeps its
  crate-level inner attributes),
  declared exactly once among its siblings, inline or out of line in the file
  layout it names (`pricing.rs` or `pricing/mod.rs`, exactly one of them
  existing; an inline module in the middle of a file chain refuses);
- no file of the chain may splice items in (a macro definition, an item-position
  macro or an `include!`), so the declarations read are the declarations that
  compile.

A private or `pub(crate)` module, an attribute on any link, a second
declaration, a missing or doubled module file, a call that leaves a module out
or names another, and an import of the module alone (`use wscore::pricing;`)
keep the earlier no-path reading. A re-export (`pub use`) is not followed: a
function in a private module re-exported at the root is not named by its
declaration path.

### Calls over more than one crate

`app::run` calls `mid::checkout`, which calls `wscore::discount`. Each edge is
its own hop with its own manifest name (`app` depends on `mid`, `mid` on
`wscore`; `app` need not depend on `wscore`), admitted by exactly the rules
above, and the existing chain rule joins them: the chain's callers are the
unique callers of each function, bounded by the existing hop limit. Every hop
must forward (the tail of each caller is exactly its one call), and the
argument binder carries the test's literal down both edges. A transformed
argument or result at either hop, a `[dev-dependencies]`-only edge at either
edge, or a middle name that exists twice in the workspace keeps the earlier
reading.

### A test of the entry's own package

A test in `app/tests` that calls the chain entry `checkout` after
`use app::checkout;` is not a foreign import when `app` is the library name
the manifests give for the entry's own package
(`MemberCrates::import_names` for the test file and the entry's library root).
A test of another package, an entry outside a library root and an unreadable
manifest add nothing, so those imports still read foreign.

### A direct test beside the cross-crate entry

An owner can also have a direct test in its own package (`discount(5)` in
`wscore/tests`) beside the wrapper test in `app`. The multi-caller rule counted
that direct test as a second reached caller and gave up the chain, and the
activation rows preferred the direct call over the chain's. When the owner has
exactly one non-test caller reached by a test, and its chain crosses a crate
edge (a hop carries `crate_qualifier`), that chain stands, and its transferred
rows are added to the direct rows. Both sides stay as they were: the direct
test keeps its own relation and rows, and the pairing still needs a boundary
row and an exact pin on the same entry call in one test. Any other mix of
callers stays ambiguous. A chain with no crate edge is unchanged.

### What the result is

With the hop and the entry recognised, the existing rules decide, unchanged:
the test relates as `helper_owner_call`; activation binds the test's literal
down the hop; the boundary pairing needs a transferred boundary row on the
entry call and a forwarding chain; and the oracle must be an exact value pin.
The audit case reads `exposed`. A transformed argument, a transformed or
re-bound result, a loose assertion and an input off the boundary read as they
do for a same-crate wrapper: not noticed.

## Bare `ripr repair`

Bare repair reads whole-repository seams from its own producer, which relates
tests within one package by name and does not follow a call into another
crate. For a changed spot it therefore asks `ripr check`, the authority for a
changed line, through the same analysis a default `ripr check` runs. When a
seam on the changed lines binds (shared location join: file, owner, probe
family and line, most-specific claimant only) to a finding that check reads as
`exposed`, the seam's refusal becomes "already noticed":

> `ripr check` reads this changed code as already noticed by a test, so there
> is no gap to repair here

This only ever closes a start. A seam is never made startable, a seam off the
changed lines is not consulted, and a check that cannot run keeps every
refusal as the seam producer made it.

The check analysis is expensive on a large repository, so it is bounded. It
runs at most once per `resolve_repair_start` call, which both bare `ripr
repair` and the `ripr continue` start suggestion use, and only when an open
seam on the changed lines passes a cheap pre-test: there is a `Cargo.toml`
besides the owner's own (path-only scan; a virtual workspace root counts, and
so does a nested manifest such as `fuzz/Cargo.toml`), and the owner is declared
as `pub fn` (`pub`, optionally `const`, `async`, `unsafe` or `extern`, with any
whitespace between the words) at the top level or in an inline module of a
library source file of its package (`src/lib.rs` or a module file under `src/`;
not `src/main.rs` or `src/bin/`). These are the shapes another crate can name
as `<crate>::<fn>` or `<crate>::<module>::<fn>`. Whether the path is really public is check's
decision, not the pre-test's. A repository whose only manifest is the owner's own
never runs it, and an unreadable owner file counts as passing. Refusals the pre-test excludes (a
private owner, a method, a same-crate wrapper) keep the seam producer's
answer.

Repair takes no check mode, so it reads the whole workspace like the default
check does. In `--no-unchanged-tests` and `--mode instant`, check leaves the
unchanged `app` test out of its index, so it abstains: the finding reads unclear
(`static_unknown`) with a partial-index reach limitation instead of "no test
path", and offers no start, while repair names the noticed change; neither
starts. An explicit `ripr repair
<id>` start goes through the seam gate alone and is unchanged.

## Known limits

- A `[target.'cfg(..)'.dependencies]` entry counts as a dependency edge
  whatever the platform. A call that only builds on another platform would be
  a build error there, so this is not a realistic source of a wrong reading.
- The seam producer itself still does not follow a call into another crate;
  repair gets the answer from check for the changed lines only. A seam off the
  changed lines, and an explicit `ripr repair <id>` start, use the seam
  producer alone.
- Repair runs the default check analysis a second time only under the
  pre-test above; a changed method or non-`pub` function, or a function outside
  a package's library sources, is outside it, so repair keeps the seam producer's
  answer there.
- `--no-unchanged-tests` and `--mode instant` leave the unchanged `app` test
  out of check's evidence, so check reads unclear (`static_unknown`) with a
  partial-index reach limitation there rather than a no-path reading (repair,
  which has no mode, reads the workspace whole). The abstention recognizes
  unindexed test files by path (`tests/`, `tests.rs`, `*_test.rs`,
  `*_tests.rs`, `test_*.rs`) and, when none matches, reads the other unindexed
  Rust files for an attribute that names a test (`#[cfg(test)]`, `#[test]`,
  `#[tokio::test]`, `#[rstest]` and the like), so an inline test module in an
  unchanged source file also triggers it. An unreadable file counts as one
  that may hold tests. A workspace whose unindexed files hold no test
  attribute keeps the no-path reading.
- Not followed: a glob import, an aliased or nested import, a re-exported
  path (`pub use`), a module path through a non-public or attributed module, a
  method or associated function, a chain longer than the existing hop bound
  allows, a library whose root is not the default `src/lib.rs`, and a
  return-value probe whose exact pin needs the same-crate identity proof (the
  hop is `module_qualified`).
- Static evidence only. Real mutation testing remains a later authority.

## Required Evidence

- Real `ripr check` and bare `ripr repair` on generated git workspaces, one
  negative per boundary that changes a single thing from the positive and
  keeps the same changed owner and line, so no negative passes for another
  reason.
- A failing-first run of the positive and the member-package case on `main`
  without this change.
- The existing helper-transfer, related-test, activation and boundary-pairing
  unit tests unchanged and passing.

## Non-Goals

- Teaching the seam producer to follow a call into another crate.
- Resolving a re-export, a glob or aliased import or a method across a crate
  edge.
- Any runtime claim, test generation or change to the actionability flip.

## Acceptance Examples

1. `wscore::discount` changes `price > 100` to `price >= 100`;
   `app::checkout` returns `wscore::discount(price)` through a normal
   `[dependencies]` path entry; `app/tests/t.rs` asserts
   `assert_eq!(checkout(100), 90)`. `ripr check` reads the change as noticed
   and offers no repair start; bare `ripr repair` does not start and says the
   change is already noticed.
2. The same workspace with `wscore::discount(price + 1)`, with
   `wscore::discount(price) + 1` (and the pin moved to 91), with
   `assert!(checkout(100) > 0)`, or with `checkout(150)` is not read as
   noticed.
3. The same workspace declared only under `[dev-dependencies]`, shadowed by a
   local `mod wscore`, with the call still spelled `wscore::` after a rename,
   with the package reachable under two names, with a rename that points at
   another package, imported by glob (`use wscore::*;`) or by alias, imported
   inside the function or under `#[cfg]`, shadowed by a local `fn discount`
   or binding, or with a second `discount` in a third crate keeps the earlier
   no-path reading.
3a. The same workspace with `disc = { path = "../wscore", package = "wscore" }`
   and `disc::discount(price)`, or with `use wscore::discount;` /
   `use wscore::{self, discount};` / `use disc::discount;` and a bare
   `discount(price)`, reads as noticed like example 1, and bare repair does not
   start. With `discount(price + 1)` after the import, or the pin moved to
   `checkout(150)`, it is not read as noticed.
4. With an extra `wscore/tests/other.rs` asserting `discount(5) == 5`, check
   still reads the change as noticed, and bare repair does not start. With the
   `app` pin moved to `checkout(150)`, loosened to `assert!(checkout(100) > 0)`,
   the pin loosened under a renamed dependency or the argument changed, check reads a partial gap
   and both commands start the same repair.
5. `checkout` and `discount` both in one member package whose integration test
   does `use wscore::checkout;` reads as noticed in a virtual workspace, and bare repair agrees (the virtual
   workspace root is a manifest besides `wscore`'s own and `discount` is a
   top-level `pub fn` of `wscore/src/lib.rs`, so the check run is made).

6. With `wscore/src/lib.rs` holding `pub mod pricing;` and `discount` in
   `wscore/src/pricing.rs` (or `pricing/mod.rs`, a deeper `pricing/rules.rs`,
   or an inline `pub mod pricing { .. }`), `app` calling
   `wscore::pricing::discount(price)`, or `use wscore::pricing::discount;`
   (also under a rename: `disc::pricing::discount`) and a bare call, reads as
   noticed like example 1. With the module private, `pub(crate)`, `cfg`-gated,
   `#[path]`-remapped, declared twice, behind a macro, or with the call leaving
   the module out or naming another, the earlier no-path reading stays. With a
   crate-visible function it also stays.
7. `app::run` returns `mid::checkout(price)`, `mid::checkout` returns
   `wscore::discount(price)` (any hop may import by name instead), and the
   test in `app` pins `run(100) == 90`: noticed, and bare repair does not
   start. A transformed argument or result at either hop, a dev-only edge, or
   a duplicate `checkout` keeps the earlier reading.
8. `use wscore::{discount, inner as wscore};`, `use crate::shim::wscore;`
   beside the import, or an item `struct wscore;` keeps the earlier reading;
   a plain `use wscore::other;` beside `use wscore::discount;` does not.

## Test Mapping

- `crates/ripr/tests/cross_crate_reach.rs`.
- `crates/ripr/tests/check_repair_agree.rs`
  (`unreached_workspace_change_is_not_called_gripped_by_repair` uses a
  `[dev-dependencies]`-only edge as its unreached fixture).
- `crates/ripr/src/analysis/facts/member_crates.rs` (`library_dependency_name`
  tests) and `crates/ripr/src/analysis/classify/helper_transfer/cross_crate_hop.rs`
  (call-shape, module-name and import tests) and `cross_crate_path.rs`
  (public module path tests).

## Implementation Mapping

- `crates/ripr/src/analysis/facts/member_crates.rs`:
  `MemberCrates::library_dependency_name`, the `[dependencies]`-only,
  cross-package variant of the manifest import authority; a `package` rename
  is named by its key.
- `crates/ripr/src/analysis/classify/helper_transfer/cross_crate_path.rs`:
  `public_path`, the one reader of a callee's public module path; `admit` in
  `cross_crate_hop.rs` calls it for both call spellings and passes its library
  root to `library_dependency_name`.
- `crates/ripr/src/analysis/classify/helper_transfer/cross_crate_hop.rs`:
  `cross_crate_free_hop`, reached from `chain_through_caller` after the
  own-crate qualified route. `HelperHop::crate_qualifier` carries the
  crate name and public modules the call is spelled through; `hops_forward_owner_result_with` reads it for the tail rule.
  `cross_crate_imported_free_hop` is the bare-call-after-import variant,
  reached from `chain_through_caller` where a bare call between two member
  packages was refused.
- `crates/ripr/src/app/task_first.rs`: `notice_what_check_notices`, called by
  `resolve_repair_start` between the shared gate (`repair_refusal`) and the
  refusal presentation; the binding is
  `repair_card_handoff::finding_names_seam_by_location`.
- `crates/ripr/src/analysis/classify/helper_transfer.rs`:
  `resolve_multi_caller` (a direct test beside a cross-crate entry) and
  `test_call_is_shadowed_for_entry` (the member-package import fix, read by
  `related_tests` and the activation entry rows) and
  `crosses_member_packages` (a bare call between two members is not a hop).
- `crates/ripr/src/analysis/classify/activation.rs`: `call_values_for_owner`
  adds the chain's transferred rows to the direct rows when the chain crosses a
  crate edge.

## Metrics

- `unit_test_pass_rate`: the tests above are required Rust tests.
