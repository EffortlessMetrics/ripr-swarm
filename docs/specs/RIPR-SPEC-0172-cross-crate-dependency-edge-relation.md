# RIPR-SPEC-0172: cross-crate test relation through dependency edges

Status: proposed

Owner:

Created: 2026-09-01

Linked proposal:

Linked ADRs:

Linked plan:

Linked issues:

- #2972 (slice #2664-B: allow cross-crate test match via dependency edge)
- #2664 (cross-crate test discovery is same-package-only)
- #2971 (slice #2664-A: the ambiguous-name fail-closed rule this admit extends)

Linked PRs:

Support-tier impact:

- No tier change. The admit widens which captured tests are reported as
  related evidence for an already-analyzed probe; it adds no runtime
  evidence, no harness execution, and no new analysis surface.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md) remains the
  tier authority.

Policy impact:

## Problem

The #2971 rule filters cross-crate tests whose bare call matches an owner
name that is ambiguous across crates, because name similarity alone cannot
establish identity — that is the token-coincidence false-`related` family.
The filter is correct, but it also discards genuine evidence: in the
standard workspace layout, `crate_c`'s integration tests exercise
`crate_a`'s API through a declared path dependency, and changing `crate_a`
reports no related test even though a strong oracle exists one crate over.

The captured path-dependency graph (#2665 slices A/B) carries exactly the
missing identity evidence: which packages the calling test's package can
name imports from, under which declared dependency name, in which Cargo
section.

## Behavior

When a probe's owner name is ambiguous across crates, a cross-crate test
may be admitted as related evidence only if every boundary below holds;
each boundary fails closed (under-emit is the contract for relation
credit):

- the `calls_owner` strong signal stays mandatory; an edge never admits on
  name or token similarity alone, and no other weak signal can ride
  through it;
- the workspace index must be complete (the same precondition as the
  #2971 uniqueness bypass), except for the inherent type-path route below
  (#6617), and the path-dependency adjacency must report
  a `Complete` capture: `limited` (partial edge inventory) and
  `unavailable` admit nothing, never a blanket admit;
- the calling test's file and the owner's file must attribute to their
  nearest discovered manifest directory (the longest-prefix rule over the
  shared manifest inventory), and an unattributable side admits nothing;
  nested packages resolve to the nested manifest, not the first `crates/`
  segment;
- no same-named definition may be attributed to the calling test's own
  package (a local shadow), no second same-named definition may itself be
  callable from the test's package through a captured callable edge (a
  competing candidate), and an unattributable same-named definition is
  never refutable;
- one of the first two rivals does not defeat the admit when the owner is a
  free function and the test's scopes settle the call on the dependency
  (#22638): the call resolves to the owner's module, is written
  `dependency::owner(..)` with no scope giving `dependency` another meaning,
  or is a bare call whose nearest binding is an unconditional
  `use dependency::..::owner;`. A nearer item, block item, local binding,
  function-body glob, macro that may bind the name or module that does not
  inherit the import keeps refusing. When every call of the name in the test
  is settled so, the same-named definition in the test's package does not
  withhold what its assertion observes either;
- exactly one direct forward declaration from the test's manifest to the
  owner's manifest participates, in a callable section: normal or dev
  dependencies (dev dependencies are callable from the declaring
  package's test targets). Reverse edges and build-only edges admit
  nothing — a bare call binds only names the declaring crate's own
  dependency declarations provide;
- call identity comes from the parser-backed captured `calls` facts only:
  a `score(` occurrence inside a comment or a string literal fabricates
  no call, and a call the extractor could not capture stays unadmitted.
  A method-shaped call (`receiver.owner(`) resolves on the receiver's
  type, not the calling crate's scope, and admits nothing;
- the captured call must be attributable to the admitted dependency: a
  call qualified through the edge's declared dependency name
  (`dependency_name::owner(`) admits without an import; otherwise a bare
  call admits only when the comment- and string-stripped **file source**
  imports the owner from that dependency name at file level (`use
  dependency_name::...owner;`, nested paths and brace lists naming the
  owner as a whole item). Imports inside nested modules are invisible to
  tests outside them and are not credited. Aliased (`as`) and glob (`*`)
  imports are refused, brace shapes the conservative parser cannot read
  fail closed, and an import naming a different dependency defeats the
  admit;
- a `let` binding of the owner name in the test body (invisible to the
  function index) defeats a bare-call admit.

Type-path calls (#4558). A captured call spelled `T::owner(` (or
`dependency_name::T::owner(`) where `T` is the owner's impl self type
admits through the same edge, graph and attribution boundaries, with its
own competitor rule instead of the local-shadow and competing-candidate
rules above:

- the owner must be a parser-backed method of an impl whose self type is
  a plain named path ending in `T` (not a generic parameter, reference or
  trait object); lexical-fallback owners never take this route;
- `T` must be imported at file level from the edge's declared dependency
  name (`use dependency_name::...::T;`), or the call spelled through it;
  renamed imports do not count, and glob imports do not count except under
  "Sole-glob admission" below; a declared name with `-` matches its `_`
  spelling;
- the type path is read from the comment- and string-masked call line, so
  a quoted `T::owner()` beside a real same-named call is not the call;
- every other same-named definition that a `T::owner(` call could reach
  refuses: a method of another impl of a type named `T`, a trait default
  method, a blanket or non-path impl, and any lexical-fallback
  definition. Free functions (module-level, or local to a function, block,
  const or static) and methods of other types cannot be the target and do
  not compete;
- the owner's crate must not bring a type named `T` in from another crate,
  or glob-import another crate, in its library source: then
  `dependency_name::...::T` may name that type, and no re-export is
  resolved here. A glob rooted at `std`, `core` or `alloc`, at a module
  the same file declares, or at a name that file imports through a local
  or standard path (`use core::{num};` then `use num::*;`) is local and
  does not refuse;
- a `let` binding of the owner name cannot shadow `T::owner(` and does not
  defeat this route;
- the index need not span the workspace for an owner in an inherent
  `impl T` block whose whole package is indexed (#6617). Path resolution
  prefers inherent associated items, inherent impls live in the type's own
  crate, and the foreign-import check above reads only the owner's crate,
  so no unindexed package can hold a competing target. A narrowed (Draft
  or Fast) index then still admits the type-path call; a trait-impl owner,
  the bare-call route and the uniqueness bypass keep the whole-workspace
  precondition.

The relation alone credits nothing. An associated function (no `self`)
reaches `exposed` only through the RIPR-SPEC-0197 owner-return pin for
`T::name(..)` calls, which repeats the identity checks on the test side:
a free function of the same name never competes with that pin either.

Sole-glob admission (#9619, #10479). A `T::name(..)` call also admits when the
test file's only glob import is rooted at the owner's declared dependency
(`use meter::*;`), nothing else in the file names or binds `T`, no competing
definition of `T` exists and the owner crate imports nothing foreign. The
check on the rest of the file is scope-blind: an import naming `T` or a second
glob in a function or nested module refuses the admission too. A second
glob, a glob of another crate, a rename (`as`) and any ambiguous spelling leave
the call unadmitted, and a rename stays uncreditable even with reach because
the owner pin refuses `use .. as T` rebinds (#7067). The admission adds reach
only: observation still needs the owner-return pin or a confirming token, and a
rewrite that is a literal-only integer expression confirms through the folded
value (RIPR-SPEC-0158).

Everything else about relation reporting — the reason/confidence tags,
ordering, and the shared rendering surfaces — is unchanged.

### Same-package call identity (#6292, #6537, #6544)

The rules above separate same-named functions in different crates. Inside
one package, a module-level `fn` can share its name with other module-level
`fn`s in other modules (`a::render` and `b::render`, or `heaters::delay` and
`coolers::delay`). A call is then told apart by the path it spells. Diff-mode
related tests, repo-mode test grip and the owner-return pin (RIPR-SPEC-0197)
share one rule in `analysis/classify/call_identity.rs`:

- a qualified call's leading `crate`, `self` or `super` is resolved from
  the test's module. Any other leading segment must be bound by a `use`
  around the test (followed through its path, a rename included), by a
  `mod` declared there, or by one of the owner's own crate names as seen
  from the test's crate (`my_crate::a::render(..)` from an integration
  test). A leading segment bound by nothing ripr reads, such as a
  dependency's `other_dep::a::render(..)`, leaves the call unsettled;
- a bare call is bound by the innermost scope that binds the name: a `use`
  at the test body's top level, then each enclosing module's own `use`
  items and item definitions, following `use super::*` outward and reading
  other globs. A `use`, item or glob inside a nested block of the test
  binds only in that block, so every call of that name in the test stays
  unsettled;
- a `const`, a `static` or a tuple `struct` of the name in one of those
  scopes is what a bare call runs, so the call settles away from every
  definition (#14087). This holds for an owner with no same-named rival
  too: a test whose every call of a free owner's name is such a bare call is
  not related to the owner through that call. A qualified call beside it, the
  owner passed as a value, or a formatting or method entry of a helper chain
  keeps the test's relation. The initializer is not read, so a `const` that
  aliases the owner itself is withheld as well. Such an item inside a
  nested block settles the bare calls the same way when every unqualified
  mention of the name in the test sits in a block whose innermost item of
  that name is such a value item, with no macro there that may emit the
  name, no `cfg` on the item and no glob in a nearer block; an item of an
  `impl` or `trait` in the block does not count. Anything else stays
  unsettled as above;
- scopes record every name without its raw prefix: `use crate::b::r#render;`
  binds `render`, as do a raw rename, a raw path segment and a raw item or
  module name (#14087). A call spelled `r#render(..)`, or through a raw path
  segment (`crate::r#a::render(..)`), reads as the plain spelling;
- an item-position macro invocation (an item, or a statement in a test body)
  in a scope the bare name can see may emit a `fn` or a `use` of that name,
  so a bare call of it no longer names the owner by the name-only admission
  (#14087 shape C). The expansion is not read; the scan records the names a
  same-file `macro_rules!` definition (and any local macro it invokes) and
  the invocation's input declare or import: a name after `fn`, `const`,
  `static`, `struct`, `enum`, `union`, `trait`, `type`, `mod` or `as`, any
  name in a `use` item, and a name handed over as a sole argument
  (`def!(render)`). Items inside a definition's generated `fn` body are
  local to that body and bind nothing at the invocation. A `*` in a macro's `use` item, an `include!`, and a macro
  that is not defined in the file and has no input (its fixed expansion is
  unseen) may bind any name, except in a scope that itself declares the
  name: a macro cannot also emit it there (a duplicate definition does not
  compile), so such a scope is not unsettled by a macro. A std expression
  macro (`assert_eq!`, `vec!`, ..) not redefined in the file, a call used as
  an expression, and a macro that never spells the name bind nothing here.
  The residual of this syntax scan is a non-local macro with non-empty input
  defined in another file (`#[macro_use]`, an imported or third-party macro)
  that emits an item the invocation does not spell (`paste!`), and a macro
  reached only through a glob of another module. A macro invocation read by
  its input like any other unseen macro (`proptest!`, `thread_local!`) binds
  only a name its input declares after an item keyword, in a `use`, or hands
  over as a sole argument, and an empty input binds any name; an attribute
  macro (`#[rstest]`) is an attribute, not an invocation, and this scan does
  not read it. A `#[test]` declared inside `proptest!` is not read by this
  scan: the existing macro-generated-test handling already reads a call in it
  `static_unknown`, unchanged. The reading follows the scopes a bare name
  sees (the body, the first module, then each module a `use super::*;`
  reaches). It covers the families that credit a test by a bare call of the
  owner's name: the unsettled name-only admission of a bare call (boundary
  and related-test credit for an owner with no same-named rival) and the
  same-name-rival resolution, where a macro-bound name resolves to no single
  definition. Path-qualified calls, method calls and the other
  `NameScope::block_binds` consumers (framework recognition, helper
  transfer, crate-name rebinding) are unchanged: the macro reading is a
  separate predicate (`macro_may_bind`), so an unrelated `include!` or
  `use x::*` in a macro cannot unsettle them;
- a test whose every call of the name settles on another definition is not
  related to the owner through any signal (direct call, file, module or
  name affinity), so it supplies neither reach nor confirming tokens;
- same-name rivals are also counted without the raw prefix (#7021): a
  sibling `fn r#render` is a rival of the changed owner `render` in the
  rival count, the related-test candidate index and the helper-transfer
  uniqueness check. A test whose `use` imports that sibling is not credited
  with a call of the owner, and a test importing the owner keeps it. These
  further places that count or refuse on a same-named function read it the
  same way (#19605): a raw sibling in the test file's own module, beside a
  renaming import, in a masked-cast pointer pin, in a returned binding, and
  in a tuple-match arm read directly or through a derived value withholds
  credit as a plain sibling does. A sibling a `macro_rules!` body defines and
  the method rival check are not covered;
- the owner-return pin resolves the asserted call operand itself; another
  call in the same test that names the owner lends it nothing;
- a call settles on the owner only when its path matches the owner and
  nothing else. A renamed bare import, a re-export path, an unparseable
  file or a definition ripr could not place stays unsettled. An unsettled
  call keeps the earlier behavior and never adds credit.

This is bounded syntax, not name resolution. A package with any `#[path]`
attribute switches the rule off, since module files may not sit where the
layout says. The one exception is a `#[path]` that only selects between the
two files of a complementary `cfg` pair (#8999): top-level out-of-line
`#[cfg(P)] #[path = "a.rs"] mod m;` and `#[cfg(not(P))] #[path = "b.rs"] mod
m;`, each with exactly one `cfg` and one bare `#[path]`, `P` not `test`.
The two files are alternatives of one module, so a test in one file that
calls its own `wait` (`super::wait(..)`) settles on that file's definition,
not the other alternative's, and is not related to a change there through a
direct call; the changed file's own test keeps its credit. Any other
`#[path]` in the package (a third remap, a `cfg_attr` path, an inline or
nested declaration, a non-complementary pair, a `cfg(test)` pair, a parse
error) keeps the rule off and the earlier behavior, unless every one of them
settles (#21838). A plain `#[path = "file.rs"]` with no `..`, on a top-level
out-of-line `mod name;` that its file declares once, moves the file it names
from the module path its place spells to the declaring file's path plus
`name`, and moves nothing else. It settles when the named file is an indexed
`src/` file of the package that declares no out-of-line module or `#[path]` of
its own, no other declaration names it, by `#[path]` or by its place, and no
other file sits at the default place of `name`. The owner's identity is then
read with the moved files at their declared paths, so `super::limit(10)` in
`#[path = "x_tests.rs"] mod tests;` names the module that declares it. A bare
`limit(10)` behind `use super::*` in such a file does so only while no other
function of the package is named `limit`. The file name is read with its
escapes. If one
`#[path]` does not settle, the rule stays off for the package. The readings
below that name a `#[path]` remap keep refusing every one. Macro-generated items are
a residual that reads unsettled. A
same-named `fn` in another crate of the package (an integration test's or a
binary's root) or an `extern` declaration is no settled rival and keeps
refusing the pin.

A package is named by its directory below the analysis root, including the
directories above a `crates/` segment (#15299). A workspace nested below the
root (`rust/crates/alpha`, `w2/crates/alpha`), as in a mixed-language
monorepo, keeps its members apart: `w2/crates/alpha` and `w2/crates/beta`
are two packages whose same-named `fn`s are no rivals of each other, and
`w1/crates/alpha` and `w2/crates/alpha` in two workspaces are two packages,
so one workspace's test never relates to the other's owner. Reading the
nested workspace from the repository root gives the same relation as reading
it with `--root w2`.

An associated function or method shares its name and its type's name with
another impl in another module (`a::C::check` and `b::C::check`, #19641).
A test whose every call of the name is spelled `path::C::check(..)` is not
related to the owner `a::C::check` through a direct call when each path
resolves, through the anchors above, to the module of such a rival impl.
Examples are `demo::b::C::check(..)` from an integration test and
`crate::b::C::check(..)` from a unit test. The test keeps a name-only
relation. A path that resolves to a module re-exporting the owner's type
(`pub use super::a::C;` in `b`) is not a rival's module, so it keeps the
direct relation, as do a bare `C::check` (even when a `use` binds `C`), a
method call, and an unanchored or unreadable path. Only an impl in the owner's
own package and crate is a rival, so a same-named module in another workspace
package does not count. A package with any `#[path]` remap keeps the relation,
because a remapped file may not sit at the module path its layout spells.
A call through a module that re-exports the owner's type also supplies the
owner's boundary input, as the owner's own path does (#19763): the module's
top-level `pub use` must bind the type unrenamed and resolve to the module
that holds the owner's `impl`. A module that re-exports the rival's type, and
any package with a `#[path]` remap, keep the boundary input withheld.
A rival's method that only forwards to the owner is read as the owner's own
path is (#19948): `super::a::C::check(qty)` as the whole body of
`b::C::check(qty)` takes the same input and gives the same answer. The body
must be that one tail call, on the method's own parameters, unchanged and in
order. Its path must name the owner, or one free `fn` of the same form, by
`crate`, `self`, `super` or a name the module binds exactly once. Every item
on the way must be ungated, not generic and unique, and the rival's method
plainly `pub`. Any other body keeps the credit withheld, also when it spells a
call of the owner: the call may name another item, sit in a branch or closure
that never runs, take another input, or have its result dropped. A forward
through a closure, a function pointer, a trait, a branch or a `cfg`
alternative is a real one that this form does not read.

## Non-Goals

No transitive reach: a dependency-of-a-dependency never admits. No
weakening of the #2971 uniqueness bypass or the same-package prefix
guard. No mutation execution, no coverage claims, and no vocabulary
beyond the static finding contract. No corpus or golden re-bless is
implied by the admit alone: goldens change only when a fixture genuinely
pairs an ambiguous cross-crate owner with an import-evidenced dependent
call.

## Required Evidence

- a positive per callable section: a normal-dependency admit and a
  dev-dependency admit, each with the `use` import present;
- a positive for the qualified-call form admitting with no import;
- positives for the nested `use` path and the brace-list import;
- negative controls proving each boundary: reverse edge, build-only
  edge, no edge to the owner's crate, nested wrong-owner identity,
  import from a different dependency, aliased import, local `let`
  binding, method-only call form, comment-only call occurrence,
  string-literal-only call occurrence, competing edge-connected
  candidate, local same-named shadow, unattributable same-named
  definition, `limited` graph, and `unavailable` graph;
- unchanged pins for the #2971 rule: the same-package collision filter,
  the unique-owner cross-crate retention, and the incomplete-index
  fail-closed behavior.

## Acceptance Examples

1. `crate_a` and `crate_b` both define `score`; `crate_c` declares
   `crate_a = { path = "../crate_a" }` and its test says
   `use crate_a::score; score(7)`: a probe on `crate_a::score` reports
   the `crate_c` test as related evidence; the same probe on
   `crate_b::score` does not.
2. The same `crate_c` test importing `other_dep::score` instead: neither
   owner is credited.
3. The same shape with `score(7)` appearing only in a `//` comment or a
   string literal: not admitted, even with the import present.
4. Owner in the nested package `crates/outer/inner`, `crate_c` depending
   only on `outer`: not admitted; an edge to `inner` admits.
5. A workspace with no captured edge between the packages, or a graph
   that is `limited` or `unavailable`: the #2971 filter stands.
6. tracing: `tracing-core` changes `impl LevelFilter { fn current() }`;
   a `tracing-subscriber` test with `use tracing_core::LevelFilter;` asserts
   `LevelFilter::current()`. `tracing-subscriber` defines its own
   `SpanStack::current`, which cannot be the target, so the test relates.
   The original test imports `tracing_subscriber::filter::LevelFilter`, a
   re-export chain (`pub use self::level::{LevelFilter, ..};` in the mounted
   `filter` module, then `pub use tracing_core::metadata::{LevelFilter, ..};`
   in `filter/level.rs`), and relates under "Re-export chain admission"
   (#4905).

## Re-export chain admission (#4905)

A type-path call `T::owner(` also admits when the test imports `T` through
its own package's library and that library re-exports it from the owner's
package, either directly or after one crate-local hop. Every condition must
hold, or the route refuses:

- the test package is a different package from the owner's, its whole
  package is indexed, it has a `[dependencies]` (not dev or build) edge to
  the owner's package, and its library identifier comes from its manifest
  (`[lib] name`, else the package name) with the default `[lib] path`;
- the test file imports `T` by exactly one plain path
  `use <library>::m1::..::mk::T;`, and no other `use` anywhere in the file
  (including a function-local one) names `T`; the file has no glob, no
  `extern crate`, and no import or binding of the library identifier or
  of `T`;
- every module on the chain is mounted from the library root by exactly
  one module-level out-of-line `mod seg;` in its parent (a declaration
  nested in an inline module does not count), never declared inline, and
  resolves to exactly one of `seg.rs` / `seg/mod.rs`; no library file uses
  `#[path]` (including whitespace, comments and `cfg_attr` forms) or `include!`;
- the module the test names holds one module-level `pub use` importing `T`
  unrenamed (brace lists are read item by item). Either it is rooted at the
  `[dependencies]` key, or it is a crate-local `self::` / `super::` /
  `crate::` path to a mounted module that holds one module-level `pub` (any
  `pub(..)` form) `use` importing `T` from that key. Longer chains refuse;
- across the library every `use` naming `T` is a hop of that chain, no
  library file declares an item named `T`, no glob is rooted outside the
  crate (`self`, `super`, `crate`) or the standard library, and nothing
  rebinds a dependency key (`use .. as key;`, an import ending in the key,
  `mod key`, `extern crate`).

The `extern crate` and `include!` refusals read adjacent Rust parser tokens
from the original source, so character literals cannot hide subsequent code
and whitespace or comments between tokens do not bypass them. An include
identifier inside a macro token tree also refuses: a macro may forward it to
a metavariable invocation. An include import also refuses because it can alias
the builtin macro. The test-side extern guard reads original source as well.
Macros without include identifiers or include imports, and quoted include text,
remain allowed.

Re-export admission derives test-side import, binder, glob and root-alias
scans from character-aware masking of the original indexed test source.
Character literals cannot hide a later competing use, type alias, local
module or glob; ordinary quote and unrelated-binding controls retain the
owner relation. This masking remains local to the re-export fallback.

The competitor and owner-crate foreign-import rules above still apply.

## Test Mapping

- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_ambiguous_owner_when_cross_crate_dependent_test_calls_owner_then_edge_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_forward_dev_dependency_edge_when_cross_crate_test_calls_owner_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_nested_use_path_import_when_cross_crate_test_calls_owner_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_brace_list_use_import_when_cross_crate_test_calls_owner_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_qualified_call_through_dependency_name_when_no_import_exists_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_ambiguous_owner_when_test_crate_has_no_edge_to_owner_crate_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_reverse_dependency_edge_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_build_only_dependency_edge_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_import_from_another_dependency_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_aliased_import_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_comment_only_call_evidence_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_string_literal_call_evidence_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_local_let_binding_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_method_call_form_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_local_same_name_definition_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_competing_edge_connected_candidate_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_unattributed_same_name_definition_when_cross_crate_test_calls_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_nested_package_owner_when_test_depends_only_on_outer_crate_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_nested_package_owner_when_test_depends_on_the_nested_crate_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_custom_cargo_test_target_path_when_edge_connects_then_admits`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_limited_graph_when_cross_crate_test_calls_ambiguous_owner_then_stays_filtered`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::given_unavailable_graph_when_cross_crate_test_calls_ambiguous_owner_then_stays_filtered`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::forward_dependency_declarations_keep_section_and_declared_name`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_imported_from_owner_crate_admits_across_crates`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_fails_closed_without_owner_identity`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_refuses_foreign_type_names_and_quoted_paths`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_admits_past_local_and_standard_globs`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_admits_the_sole_glob_of_the_owner_dependency`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_refuses_renames_and_ambiguous_glob_spellings`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_follows_one_named_reexport_hop`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::type_path_call_refuses_unresolved_reexport_chains`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_needs_a_library_edge_and_a_whole_test_package`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_follows_one_crate_local_hop_to_the_dependency`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_unresolved_crate_local_chains`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_path_remaps_with_complete_index`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_include_token_spacing_with_complete_index`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_forwarded_include_identifiers`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_reads_guards_after_character_literals`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_aliased_include_imports`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_reads_test_extern_after_character_literal`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_extern_crate_token_spacing_with_complete_index`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_refuses_library_extern_crate_token_spacing`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_ignores_quoted_lexical_guard_text`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::reexport_hop_preserves_unrelated_macro_definitions`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::inherent_type_path_call_admits_on_narrowed_index_with_whole_owner_package`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::inherent_type_path_call_on_narrowed_index_fails_closed`
- `crates/ripr/src/analysis/classify/related_tests/tests.rs::manifests_with_unindexed_files_names_partial_packages`
- `crates/ripr/src/analysis/syntax/ra/tests.rs::impl_context_names_the_self_type_only_for_plain_named_impls`
- `crates/ripr/tests/nested_workspace_package_identity.rs::a_member_of_a_workspace_below_the_root_keeps_its_own_test`
- `crates/ripr/tests/nested_workspace_package_identity.rs::the_same_crate_path_in_two_workspaces_names_two_packages`

## Path keywords never seed assertion-target affinity (#9171)

An owner-less probe (an import, a `const`, a struct or field line) relates a
test through `assertion_target_affinity` when a long identifier of the changed
expression appears in the test's assertion tokens. Rust keywords are syntax,
not names for the changed behavior: a keyword at least as long as the
assertion-token minimum length (`ASSERTION_TOKEN_MIN_LEN`, five bytes; `crate`
qualifies) passes the length gate, so `pub(crate) use ..` or
`crate::seed() + 2` used to relate every test that asserts on any `crate::..`
path and credit its oracle to the change. Strict and reserved keywords
(`RUST_KEYWORDS`: `crate`, `super`, `where`, `const`, `static`, `match`, ...)
are dropped when probe tokens are built (#9172), so they never seed this
signal. `union` and `macro_rules` are not reserved words, so they are judged
by use: an occurrence that declares an item (`union Name {`, `union Name<T>`,
`macro_rules!`) is syntax and is refused on the probe side and on the
assertion side alike, while an occurrence used as an identifier (`a.union(&b)`)
still counts. The scan is textual in both directions. A declaration spelled
inside a comment or string literal is read as a declaration (lost relation).
Prose that is not a declaration, such as `/// the union of A and B` or the string
`"union of sets"`, reads as an identifier use and still seeds affinity (lost
precision, not a safety issue: the relation stays a medium-confidence
`assertion_target_affinity` that does not claim a discriminator). A `where`
after the name counts only as a whole word (`union Name wherever` is not a
declaration). A real identifier shared with the assertion still relates.
The `pub(crate) use ..` reach fix is owned by #9172 (keyword tokens dropped
when probe tokens are built) and #9205; this section's #9171 change adds the
`union` / `macro_rules` declaration-introducer refusal. Fixture:
`fixtures/rust_path_keyword_affinity`.

## Root build scripts relate no test by name (#9173)

Cargo compiles and runs a package's root `build.rs` before the package, as a
separate crate; no test of the package can call into it. A probe in a root
`build.rs` (judged on the analysis-root-relative path, with no `src`, `tests`,
`examples` or `benches` directory above it) therefore relates no test through a
name, stem or substring token, unless an indexed source file of the script's own
package mounts it. The package is the script's directory; a file belongs to it
through a `src`, `tests`, `examples` or `benches` directory directly below, so
a workspace member's or nested package's file does not count, while library,
binary and test-helper files all do. A mount is an `include!` or `#[path]`
whose arguments (read whole, across lines, after masking comments and string
literals) hold a string-literal path with an exact `build.rs` component. Including the
script's generated `OUT_DIR` output is not a mount (it is the script's output,
not its functions). A comment, a string mention, `mybuild.rs` and
`build.rs.bak` are not mounts. A `package.build = "tools/gen.rs"` script is not
recognised and keeps the ordinary rules; a mount in a file the index does not
hold is not seen. When a mount exists the ordinary rules apply and the
standard next step is kept. When none does, the `no_static_path` next step (and
the closing human-output note) does not ask for a co-located test: it names
building the package and inspecting the script's output, or moving the logic
into a callable library function. One helper, `root_build_script_unmounted`,
decides both the relation gate and the wording. Repo-mode seams never come from
a build script, so `test_grip_evidence` needs no guard. Fixture:
`fixtures/rust_build_script_no_test_reach`.

## A manifest `[lib] path` root names its modules (#14495)

A package whose `[lib] path` names a root under `src/`
(`path = "src/core/engine.rs"`) reads module paths from that root: the root
file is the crate root, and a file below the root's directory takes its
segments relative to that directory (`src/core/pricing.rs` is `pricing`,
`my_pkg::pricing::discount`), as `src/lib.rs` owns `src/`. The directory
shape (`my_pkg::core::pricing::discount`, which does not compile) no longer
names the owner, and a same-named rival module (`my_pkg::legacy::discount`)
settles away from it. A unit test's own module is read the same way, so a
test in `src/core/pricing.rs` is in `pricing`, and a rival's unit test never
collides with an owner whose directory shape it shares. An explicit
`[lib] path = "src/lib.rs"` is the default layout. Files under the package's
`tests/`, `benches/`, `examples/` and `src/bin/`, its `src/main.rs` and its
`build.rs` keep their own targets; those paths are fixed relative to the
package, so a nested root keeps a module named `main` or `tests`. A renamed import's target and a
re-exporting module are placed in the same reading. A root outside `src/`
is read the same way (next section); a `#[path]` remap keeps the rule off as
before. In a package with
`src/main.rs` and no `src/lib.rs`, the layout gives every `src/` module to
the binary while the custom root may compose the same file as a library
module; a file below the root then names no module path at all, so no spelled
path names its owner (fail-closed, a missed credit rather than a false one). Fixture: `fixtures/rust_custom_lib_path_shaped_call`
(honesty corpus: the directory-shaped call does not read `exposed`).

- `crates/ripr/tests/custom_lib_path_module_identity.rs::an_owner_in_the_declared_root_file_is_named_at_the_crate_root`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_module_below_the_declared_root_is_named_from_that_root`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_path_shaped_or_rival_module_path_never_names_the_owner`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_unit_test_beside_the_owner_reads_the_owner_module`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_unit_test_of_a_rival_module_never_names_the_owner`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_renamed_import_of_another_function_never_names_the_owner`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_reexport_is_found_in_the_module_read_from_the_declared_root`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_nested_root_keeps_a_module_named_like_another_target`
- `crates/ripr/tests/custom_lib_path_module_identity.rs::a_binary_beside_a_custom_root_leaves_its_modules_unplaced`
- `crates/ripr/tests/relative_root_custom_lib_path.rs::the_class_does_not_depend_on_how_the_root_is_spelled` (#18935: a relative root with two or more leading `..` reads the same custom root as the absolute spelling)

## A library root outside `src/` (#14495, #15909)

A root outside `src/` names its modules the way a root under `src/` does. With
`[lib] path = "source/entry.rs"`, `source/pricing.rs` is the library module
`pricing` of that package, so a dependent's `core_lib::pricing::discount(100)`
or the package's own `my_pkg::pricing::discount(100)` pairs with the owner and
lends its boundary input, as `src/lib.rs` with `src/pricing.rs` does. A file
below such a root belongs to the package that declares it (`core_lib/` for
`core_lib/source/pricing.rs`), not to whichever package its path shape
suggests. The directory shape (`my_pkg::source::pricing::discount`, which
does not compile) and a same-named rival module never name the owner. A
`src/main.rs` beside a root outside `src/` composes only `src/` modules, so
the root's files stay placed; the fail-closed binary-only rule above applies
only to files under the package's `src/`.

A symlinked target path is read where it lands, because Git reports a change
at the link target while Cargo names the target by the link. With `src ->
real`, `real/lib.rs` is the crate root and `real/pricing.rs` its module
`pricing`; `real/main.rs` and `real/bin/` stay binary targets. With
`src/lib.rs -> ../real/lib.rs`, `real/lib.rs` is the crate root, but rustc
loads its `mod` declarations beside the link, so `real/pricing.rs` is no
module of that crate and never names an owner. A link that leaves the
analysis root, or a target path that does not resolve, keeps the declared
reading. Links are resolved in the working tree. A dependent names a member
behind a symlinked `src` through the member's declared root
(`core_lib/src/lib.rs`), which discovery indexes where the link lands. When a
symlinked `src` also holds the binary root (`real/main.rs`), the `src/`
layout scan cannot read the roots' declarations through the link, so the two
roots are read where the link lands, as the plain layout reads them (#16068):
a module only the library root declares stays the library's, and one both
roots declare, or whose declarations are unreadable (`#[path]`, `include!`,
incomplete items), names no module path (fail-closed).

- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_module_below_a_root_outside_src_is_named_from_that_root`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_dependent_crate_names_a_member_whose_root_is_outside_src`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_directory_shaped_or_rival_path_never_names_an_outside_root_owner`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_binary_beside_a_root_outside_src_keeps_the_library_modules_placed`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_symlinked_src_directory_names_its_modules_from_the_link`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_symlinked_root_file_is_the_crate_root_but_lends_no_directory`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_dependent_crate_names_a_member_behind_a_symlinked_src`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_binary_in_a_symlinked_src_leaves_its_neighbours_unplaced`
- `crates/ripr/tests/lib_root_outside_src_module_identity.rs::a_module_only_the_linked_library_declares_stays_the_librarys`

## Declared test targets outside `tests/` (#15332)

A `[[test]]` entry whose manifest `path` names a file outside both `tests/`
and `src/` (`path = "checks/score_check.rs"`) roots an integration-test crate,
as a `tests/` file does: a call spelled through the package's own library name
(`my_pkg::clamp_score(..)`) names the owner, so the same-test boundary pairing
(RIPR-SPEC-0186) reads it like the `tests/score.rs` control. Only the declared
entry file itself is admitted, and only an entry `cargo test` runs through
libtest: one spelling `test = false`, `harness = false` or any
`required-features` keeps the path-shape reading, as do a file no `[[test]]`
names and a `[[bin]]` entry. Only the analysis root's own package qualifies:
a member or nested package's declared entry has no package prefix of its own
in the path-shape keys, so it never reads as the root package's test. Other
`tests/`-shape consumers (helper hops, `crate::` resolution) keep the
path-shape reading. The manifest is read through the
committed-source overlay (`MemberCrates::is_declared_test_target_entry`);
absent manifest authority answers no.

- `crates/ripr/tests/declared_test_target_crate_name.rs::a_declared_test_target_outside_tests_pairs_its_crate_named_call`
- `crates/ripr/tests/declared_test_target_crate_name.rs::a_file_no_test_target_declares_stays_uncredited`
- `crates/ripr/tests/declared_test_target_crate_name.rs::a_member_package_declared_test_never_reads_as_the_root_package`

## A package listed among its own dev-dependencies (#21463)

A package may list itself among its dev-dependencies, usually to turn its own
features on for its tests (`demo = { path = ".", features = ["builder"] }`).
The entry binds the library's own name to the library itself, so a workspace
member's integration test keeps every relation and credit it has without the
entry. Before, any entry keyed by the library's name was read as another crate
that shadows it, and the test then named nothing.

The entry is the package itself when it is a `path` entry, or a
`workspace = true` entry that inherits one, whose directory is the package's
own directory and whose package name is the package's own. A `[patch]` does not
matter, because it redirects registry and git entries only. When any table a
test target sees, `[target.*]` forms included, binds the name to something
else (another path, a version, `git`, `registry`, another `package`), the name
still names nothing here. An entry that gives the package a second import name
(`me = { package = "demo", path = "." }`) is not read.

- `crates/ripr/src/analysis/facts/member_crates/tests.rs::a_package_listed_among_its_own_dev_dependencies_names_its_library`
- `crates/ripr/tests/package_listed_as_its_own_dev_dependency.rs::a_direct_call_keeps_its_credit`
- `crates/ripr/tests/package_listed_as_its_own_dev_dependency.rs::a_test_away_from_the_boundary_gains_nothing`
- `crates/ripr/tests/package_listed_as_its_own_dev_dependency.rs::a_private_function_reads_alike_with_and_without_the_entry`
- `crates/ripr/tests/package_listed_as_its_own_dev_dependency.rs::another_package_under_the_same_name_is_not_credited`

## A function its crate does not export relates no integration test (#15932)

An integration test under `tests/` is another crate than the library it
tests, so it can name only what that library exports. A module-level function
or inherent method declared without `pub` (private, `pub(crate)`,
`pub(super)`, `pub(in ..)`) cannot be re-exported. A call of its name in such
a test runs another function (`tokio::time::sleep`, not the crate-private
`runtime::jspi::sleep`), and a test named after it is named after that other
function. Neither relates the test to the changed function. The call counts
as no call at all: it does not make the test a caller on the helper chain
either, so a test that also calls a public entry in front of the function
(`run(..)` beside `std::thread::sleep(..)`) keeps the helper relation it has
without the namesake call. An equality or operator dispatch, a same-file or
path-token relation, and every test inside the owner's own crate are read as
before.

The rule answers only when the files settle it. It stays off, keeping the
name-only reading, when:

- the owner is not a `src/` function with exactly one readable declaration,
  or is a trait method, which takes its visibility from the trait;
- the owner, its `impl` or a module around it carries an attribute outside
  the inert set of RIPR-SPEC-0219 plus `cfg` (`#[no_mangle]`,
  `#[wasm_bindgen]`, any attribute macro), or the owner declares a foreign
  ABI;
- the owner's package or the test's package has a `#[path]` whose literal
  leaves the declaring file's directory, or an `include!`, either of which
  can compile a file into a crate its location does not show;
- the test file is not under `tests/` (a declared `[[test]]` target
  elsewhere keeps the name-only reading).

A unit test inside the owner's crate that calls a same-named function of
another crate (`std::thread::sleep`) is settled by the #16078 section below,
not here.

- `crates/ripr/tests/crate_private_owner.rs::a_function_the_crate_does_not_export_relates_no_integration_test`
- `crates/ripr/tests/crate_private_owner.rs::a_function_the_test_may_still_run_keeps_its_relation`
- `crates/ripr/tests/crate_private_owner.rs::the_crate_s_own_test_still_relates`
- `crates/ripr/tests/crate_private_owner.rs::a_test_named_after_an_unexported_function_is_not_related`
- `crates/ripr/tests/crate_private_owner.rs::an_unexported_inherent_method_relates_no_integration_test`

## A file-root function shadows the owner in nested test modules (#10855)

A test file may declare its own function with the owner's name at the file
root and call it from a nested module:

```rust
fn discounted_total(_amount: i32, _threshold: i32) -> i32 { 90 }
mod tests {
    use super::*;
    #[test]
    fn t() { assert_eq!(discounted_total(100, 100), 90); }
}
```

The call names the file's own function, so the test relates to no owner in
another file. A glob import reaches a private function of a module the test is
nested in, so `use super::*;`, `use super::super::*;` and, in an integration
test, `use crate::*;` all count, as do `use super::name;` and the paths
`super::name(..)` and `crate::name(..)`. An explicit import of the library's
function, or a call spelled through the library, keeps its relation. A private
function of a module the test is not nested in is not reachable by a glob and
withholds nothing.

A test at the file root whose body holds a single glob import rooted at the
owner's dependency (`use mylib::*;`) reaches the library function even when
the file also declares a file-root function of the same name; the glob binds
inside the test body and shadows the outer decoy (#22064). The reading stays
unsettled when the glob cannot be read as that dependency (for example two
body globs, a nested-block glob, or a glob of a module that does not export
the name): the test is then neither credited nor set aside. An explicit import
of the name in the body binds it, whatever a glob beside it brings in.
A call beside a same-named function that a `cfg` disables stays
unresolved too. A nested test module that reaches a file-root rival through
`use super::*;` is unchanged (#20795, #10855).

## A call spelled through another crate is not a call of the workspace function (#16078)

A call names the crate it runs. `pricing::discount(5)` with `pricing` a
registry dependency, `std::thread::sleep(..)`, and a bare `discount(5)` under
`use pricing::discount;` run a function no workspace file defines, whatever a
workspace function is called. When every call site of the changed free
function's name in a test is spelled this way, the test has no call of that
function: the name lends no direct-call relation, does not lift the package
guard through name uniqueness, and does not make the test a caller on the
helper chain. Every other route (a public entry in front of the function, an
equality dispatch, file proximity) relates the test as it would without the
call.

A first segment names another crate when it is `std`, `core` or `alloc` and
no dependency key, package name or library name of the test's package takes
that name, or when it is a dependency the test's package declares from a
registry or git source in a table a test target sees (`[dependencies]`,
`[dev-dependencies]`, their `[target.*]` forms), read through
`workspace = true`. It may reach the call through one `use`
(`use std::thread;` for `thread::sleep(..)`). Manifests are read where the
analyzed sources are read.

A leading `::` (`::pricing::discount(5)`, `use ::pricing::discount;`) names
the extern prelude when the test's package is edition 2018 or later, its own
or inherited through `edition.workspace = true`, and no target of it sets
its own edition. No local item, module, pattern or `use` enters that
prelude, so a module of the test file named `pricing` does not redirect the
path; the same crate test above applies to its first segment.

The rule answers only when the files settle it. The name-only reading stays
when:

- a site's qualifier is unreadable, or the test has
  a call site that does not name another crate (`wscore::discount(6)` beside
  `pricing::discount(5)`);
- the test mentions the name anywhere that is not a read call site: a
  function reference (`let f = wscore::discount;`), a method call, or a `use`
  inside the body whose path does not start at another crate
  (`use wscore::discount as cut;`, a brace-first list). A
  body `use` whose first segment names another crate
  (`use pricing::discount;`, `use ::pricing::discount;`,
  `use pricing::{discount, tax};`, with or
  without attributes before it) is not such a mention. A `cfg` or `cfg_attr`
  attribute makes the import conditional and a `pub use` is not read, so
  both stay mentions;
- the segment is bound by a local item, a child module, a pattern, a nested
  block, a renamed, unreadable or `cfg`-gated import (an `extern crate` item
  included), or
  may be bound by a glob other than an inline module's `use super::*;`. A
  `use super::*;` at the top of a file reads a module another file declares,
  so it keeps the name-only reading too;
- the dependency name is also a `path` entry in any table, is the package's
  own library name, is declared only under `[build-dependencies]`, or a
  `[patch]`, `[replace]` or Cargo configuration between the test and the root
  mentions it or the package its `package =` field names. Any `[patch]` in a
  manifest up to the root turns the registry and git reading off, since a
  registry crate may re-export the patched package;
- a leading `::` is read under edition 2015 (where it starts at the crate
  root), under an edition the reader does not know, under a target-level
  edition, or with any import of its first segment in scope (an
  `extern crate wscore as pricing;` adds `pricing` to the extern prelude);
- a bare call has no `use` that binds the name;
- the changed function is a method. A spelling inside `stringify!` is not a
  call site.

Non-claims: an item macro that expands to a module or import named like the
first segment is not seen, since scopes are read from unexpanded source. The
entry-selection step of the helper chain still reads test calls by name; a
namesake of a public entry there is outside this rule.

- `crates/ripr/tests/foreign_crate_call.rs::a_call_through_another_crate_is_not_a_call_of_the_workspace_function`
- `crates/ripr/tests/foreign_crate_call.rs::a_call_that_may_be_the_workspace_function_keeps_its_relation`
- `crates/ripr/tests/foreign_crate_call.rs::a_namesake_call_takes_no_other_relation_away`
- `crates/ripr/tests/foreign_crate_call.rs::a_reference_to_the_function_keeps_its_relation_beside_a_namesake_call`
- `crates/ripr/tests/foreign_crate_call.rs::a_body_use_that_may_bind_the_function_keeps_its_relation`
- `crates/ripr/tests/foreign_crate_call.rs::a_unit_test_calling_a_std_namesake_is_not_related`
- `crates/ripr/tests/foreign_crate_call.rs::a_leading_path_separator_under_edition_2015_keeps_its_relation`
- `crates/ripr/tests/foreign_crate_call.rs::an_inherited_edition_reads_the_extern_prelude`
- `crates/ripr/tests/foreign_crate_call.rs::a_conditional_module_import_keeps_its_relation`

## Implementation Mapping

- `crates/ripr/src/analysis/classify/related_tests.rs` —
  `DependencyEdgeContext`, `dependency_edge_admits_owner_call`,
  `has_callable_forward_dependency`, `imports_owner_from_dependency`,
  `use_path_names_owner`, `nearest_manifest_identity`,
  `body_binds_owner_name`, `strip_comments_and_strings`,
  `type_path_call_admits_owner`, `owner_crate_imports_type_name`,
  `type_path_index_covers_competitors`, `manifests_with_unindexed_files`
- `crates/ripr/src/analysis/syntax/ra.rs` — `function_impl_context`
  (`FunctionFact.impl_context`)
- `crates/ripr/src/analysis/workspace/path_dependencies.rs` —
  `PathDependencyAdjacency::forward_dependency_declarations`
  (section-and-name declarations per pair)
- `crates/ripr/src/analysis/classifier.rs` — `classify_probe` threading
- `crates/ripr/src/analysis/language/rust/mod.rs` — per-pass context
  construction (diff mode: a whole-workspace index, or a package-narrowed
  index that took in dependent packages, which feeds only the inherent
  type-path route (#6617); repo mode: always)

## Metrics

- unit_test_pass_rate
- golden_fixture_pass_rate

Optional admitted SCIP references (#8116) must bind the actual callee token,
including its start and end columns in the document's declared position encoding.
A pointer reference or another same-named occurrence on that line does not
establish the invocation's identity. Conflicting bindings at the call, unknown
position encodings and multiple same-named calls on one source line, including
one written with type arguments (`score::<u32>(3)`), preserve the conservative
fallback. Semantic identity alone does not establish oracle grip.

Admitted SCIP relation consumers must retain the exact validated decoded index
and companion project root in one owned snapshot. They must not reread either
file after admission and treat the replacement as admitted authority. A fresh
admission independently rejects changed digests or a project root escape.

The enrichment constructor must also compare the retained raw Rust source
commitments captured with the analysis index to the admitted manifest digests.
Observed mismatches, failed captures and conflicting captures refuse enrichment.
Documents outside the captured analysis subset contribute no binding authority;
a broader valid SCIP index need not force unrelated source capture. Both the
call document and definition document must remain in the matched subset. Later
live edits cannot replace a matching retained capture. The facts-only admission
API retains its original scope independently of this analysis binding contract.

Binding authority additionally requires the exact coordinate text retained in
FileFacts to match the committed raw source digest. A document whose index text
was normalized (including UTF-8 BOM stripping) is excluded from reference and
definition authority until a source-coordinate mapping is owned. Matching raw
capture alone does not establish coordinate identity. Both adapters supply the
actual retained source iterator; no live reread can replace it. Ordinary matching
UTF-8/16/32 position controls and post-admission mutation behavior remain intact.

Definition authority must match an actual retained `ast::Fn` name-token range,
converted with the document's declared UTF-8/16/32 encoding, and the exact
function range starting at its `fn` token. A terminal name, SCIP symbol kind or
unique function count alone cannot identify the owner: a callable constant or
another same-line function can have the same name. Exact function spans
separate supported sibling owners; unrelated term definitions contribute no
function authority.

The consumer obtains that function range only from `SourceText` sharing the
actual retained `FileData.source` allocation. Owned, lexical or equal-text
foreign allocations have no range authority. Attached cached `FileFacts` link
function spans into their newly decoded parent allocation and preserve this
proof; detached/inline bodies remain unknown. Both production consumers require
this range. No new cache schema or public analysis option is introduced.

Document keys use strict lexical UTF8 workspace/project-relative paths. Live
owner-file canonicalization, symlink changes and lossy filename projection may
not redirect a captured owner to another admitted document. Escaping or
unrepresentable keys withhold enrichment within this adapter; general path
behavior is unchanged. Two admitted documents whose paths normalize to one key
(`test.rs` and `./test.rs`) both lose reference and definition authority. An
absolute file is compared with the workspace root as supplied and as
canonicalized, because Windows canonicalization adds a verbatim prefix.
