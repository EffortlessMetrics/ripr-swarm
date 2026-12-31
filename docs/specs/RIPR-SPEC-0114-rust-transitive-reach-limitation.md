# RIPR-SPEC-0114: Rust Transitive-Reach Limitation

Status: accepted

Owner: product / swarm

Created: 2026-06-15

Linked issues:

- [#19011](https://github.com/EffortlessMetrics/ripr-swarm/issues/19011) - a `static_unknown` const change with no related test names its transitive test path.
- [#11719](https://github.com/EffortlessMetrics/ripr-swarm/issues/11719) - trait-dispatch ambiguity limit for a helper called from `impl Trait for X { fn fmt }` (semver `display::pad`).
- dtolnay/semver dogfood: `pub(crate) matches_greater` reached only via `VersionReq::matches`
  (pub → pub(crate) helper chain) — ripr returned bare `no_static_path` with empty stop_reasons,
  misleading new users into thinking tests are absent.

Linked PRs:

- [#1305](https://github.com/EffortlessMetrics/ripr-swarm/pull/1305) -
  implemented the fail-closed Rust transitive-reach limitation.

Support-tier impact:

- No tier change. This spec adds an additive optional JSON field (`static_limit_kind`) and a
  named stop-reason (`transitive_reach_unresolved`) to `no_static_path` findings where a bounded
  BFS walk detects a plausible transitive path. Classification stays `no_static_path` (fail-closed);
  no promotion to weakly_exposed or higher.
- The `static_limit_kind` field is already defined in the schema; `rust_transitive_reach_unresolved`
  is a new enum value (additive). No `schema_version` bump is required.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Register `RustTransitiveReachUnresolved` in `crates/ripr-contract/src/domain/language.rs`.
- Register `TransitiveReachUnresolved` in `crates/ripr-contract/src/domain/probe.rs`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP servers introduced.

## Problem

When ripr classifies a Rust finding as `no_static_path`, it means the direct-call classifier
found no test that statically calls the changed owner by name. But many real-world production
functions are `pub(crate)` helpers only reachable through a public façade. A test calls the
façade (`VersionReq::matches`), which calls the helper (`matches_greater`), which is the changed
owner — but ripr's direct-call classifier only checks one hop. The result is bare `no_static_path`
with empty `stop_reasons`, which looks the same as "genuinely untested."

This slice names the limitation honestly:

> ripr saw a test reaching public API that may call toward this change through a transitive path
> it does not fully trace (pub to pub(crate) helper chains, macros, or generics). This is not a
> coverage assessment — ripr cannot confirm or deny that the change is observed.

## Behavior

### Trigger condition

After the direct-call classifier returns `ExposureClass::NoStaticPath` with empty `related_tests`
(or `WeaklyExposed` with `weak` reach and only proximity relations, #7071; see RIPR-SPEC-0117),
the Rust adapter runs a bounded BFS walk over the lexical call facts in the RustIndex:

1. Collect all tests from the index (unit + integration).
2. For each test's `CallFact` that is NOT a macro invocation and NOT a direct call to the owner:
   find every production `FunctionFact` in-crate with that name (name-only facts cannot
   tell same-named methods of different types apart, so the walk follows each of them).
3. BFS from that production function through `FunctionFact.calls`, depth ≤ 5:
   - Stop at macro invocations (`name!`).
   - Stop when callee name not found in-crate (external / unresolved).
   - Stop when depth > 5.
4. If the owner's name is reached within depth ≤ 5: a candidate path was found.
   When several tests witness it, one is named and the rest are counted. The
   order is: a corroborated call before an uncorroborated one, and both before
   a derive entry. A call is uncorroborated when the test's receiver does not
   resolve to the entry's impl type, or when every reaching entry is a
   module-level or local `fn` (never a trait default method or an
   unestablished container) but the test calls it with method syntax
   (`.name(..)`, such as a same-named builder setter). Next come fewer
   call-chain hops from the entry to the owner, then test file and line
   (#14970). The same order picks each test's entry symbol, and a test file
   applying several reaching derives offers the one with the fewest hops. A
   consumer with an admission rule, such as the cross-package rule for
   `reachable_unrevealed` (#10127), ranks only the witnesses it admits,
   including a file's derive entries. It does not filter the single best one,
   so a nearer refused witness never hides an admitted one.
5. Only when step 4 names no witness, the same walk continues past depth 5,
   level by level (#8047). At each deeper level a test may enter (a test
   calls one of its names, or a derive entry exists), the witness selection
   of step 4 runs over every name reached so far; the first witness ends
   the walk, and a level whose only "callers" are test declarations
   (`fn name()` facts) yields none, so the walk goes on. A chain of any
   length that a test enters is still a path ripr does not trace, so it
   names the same limitation; a chain no test enters still finds nothing.
   The walk runs only for an owner a test or a test-entered function calls
   at any depth (one forward closure per index), so an owner in code no
   test enters costs nothing. It is the last reach witness every consumer
   tries: after the bounded walk and whichever of the macro
   (RIPR-SPEC-0117), subprocess, property-macro and seam trait-dispatch
   witnesses that consumer checks. A deeper
   name-only chain therefore never changes the limit or witness a
   shallower or more specific path names.

### When found

Set `Finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved)`.
Push `StopReason::TransitiveReachUnresolved` to `Finding.stop_reasons`.
Push the honest limitation message to `Finding.evidence`.

The classification **stays `no_static_path`**. This is a named limitation, not a reach promotion.

Human output must not contradict the limitation (#17157; 2026-12-05 replay: 14 of 19
false gaps on nine mid-size crates were such findings). A `no_static_path`
finding carrying `transitive_reach_unresolved` or `macro_reach_unresolved`
reads `Why no path: a test may reach this change through a call path ripr does
not trace; this does not show that the tests miss it`, and the Summary's
no-test-path count names how many such findings it holds
(`N no test path (M through a call path ripr could not trace)`). JSON and the
class are unchanged.

#18010: `limitation_first_unresolved_edge` keeps `entry `E` -> owner `O` through a transitive Rust helper path` and, when the helper-chain resolver stopped before reaching `E`, appends `; helper chain from the owner stops at `C`: <reason>`, where `C` is the topmost function the owner's helper chain reached (the owner when no hop resolved; not necessarily on the printed entry-to-owner path) and `<reason>` is the resolver's own stop (a non-unique callee name, a missing caller, an unsplittable call site, the hop bound, a recursion). A chain that does reach `E` adds nothing, because no edge failed there. The text is display only: classification, reach and the witness are unchanged.

#18010 also lets the helper chain climb above an inherent plain-`self` method whose name another type's method shares (`A::unit` and `B::unit`, each behind its own `go`). The chain follows only callers that bind by impl type: `self.unit()` inside `impl A`, or a call on a value constructed from `A` (`A { .. }.go()`, rustfmt-split included). A call bound to another type's method is not a caller. The chain declines, keeping the uniqueness stop, when a production caller's receiver cannot be typed, when more than one production caller binds, when the `(name, impl type)` pair is not unique in the index, or at the hop bound. The topmost hop is the entry a test must call, as for a unique name; a test that calls a shared-name method directly keeps the existing ambiguous-entry reading. A receiver binds to an impl type only when it is literally a value of that type: a struct literal `P { .. }`, a tuple constructor `P(..)` when no workspace function is named `P` (a `non_snake_case` `fn P(..) -> Q` returns another type), `Self` forms inside `impl P`, or a path call `P::f(..)` where `f` is the one inherent associated function of `P` declared to return `Self` or `P`. `P::into_q(P { .. })` is a `Q`, so its `.unit()` is not `P::unit`. A name that a generic parameter in scope may shadow (`fn top<P: Maker>`, or an earlier `impl<P>`/`trait` header in the file) types nothing, because `P::make(..)` there is the caller's type argument. Neither does a name that may mean something else at the call: one an indexed file declares as a `type` alias, renames another item to with `as`, uses for a `const` or `static`, defines twice, or imports as an enum variant (`use E::*` where `E` has a variant of that name); one the caller's file imports, by name or glob, from a crate ripr did not index; or, for `P(..)`, one the caller binds as a parameter, `let` or pattern. The names are read across the workspace, because a glob import may bring any of them into scope. The chain also declines when a trait of the workspace declares a method of the name, in scope or not: Rust tries a method that takes the receiver as it is before it borrows it, so `Go::go(self)` runs before an inherent `P::go(&self)`, and a default body, a blanket impl or an impl a macro writes adds no `P` method to the index. The std by-value methods `into`, `try_into`, `max`, `min` and `clamp` decline for every type, and every method of a type that implements an iterator trait declines. An unprovable receiver keeps the uniqueness stop. The rival path adds no caller filter beyond the evidence-role skip, because the callee is an inherent method (the free-callee and integration-test-of-private-owner filters of `chain_callers` cannot apply to a production caller of a method).

RIPR-SPEC-0118 refines the wire kind for witnesses that start in integration
test paths: those use `rust_integration_public_api_path_unresolved` while
non-integration helper chains keep `rust_transitive_reach_unresolved`. The stop
reason, classification, witness language, and fail-closed boundaries remain
unchanged.

#7071 extends the trigger to `weakly_exposed` findings whose related tests are
all proximity-only; RIPR-SPEC-0117 states the rule. The class stays
`weakly_exposed`.

#10127 extends it to `reachable_unrevealed` findings, but only when a witness test lives in a different workspace package than the owner (a cross-crate wrapper). A witness counts only when its package (attributed through the discovered manifests, so a declared `[lib] path` root is not misread as foreign) directly declares the owner's package as a dependency, the path-dependency graph is complete, and that package defines no other function of the owner's name. Same-package, unrelated, transitive-dependent, unattributable and shadowing witnesses keep the existing reading. The class stays `reachable_unrevealed`; the finding gains the named limit. One exception (#14968, RIPR-SPEC-0094): a finding that reads `reachable_unrevealed` only because every related test asserts nothing but dropped literal-only assertions keeps the `weakly_exposed` admission it had with that credit.

#11481 extends it to `infection_unknown` findings with `weak` reach whose related tests are all proximity-only or related only by an owner-named test (`owner_named_test`, which never has to call the owner). A private helper reached only through a public entry (the `numeric_identifier` -> `Version::from_str` -> `Version::parse` shape) now names the same limit. The class stays `infection_unknown`; reach stays `weak`; the witness is a candidate path, not a related test. No witness leaves the finding unchanged. RIPR-SPEC-0117 ("`infection_unknown` with an owner-named test") states the admission rule. `weakly_exposed` is admitted the same way, except that only a test that does not name the owner can be its witness: while only owner-named tests reach the owner, their weak assertion is a real gap (#11481), and a mixed set holding a non-proximity relation stays unlimited. Known limit: the witness walk is name-only, so a same-named function in another module can name the limit (advisory only).

#19011 extends it to `static_unknown` findings with no related test and no
limit yet: a change the probe layer cannot map to a change type, such as a
changed `const` whose reader is a branch condition
(`const MAX_COMPARATORS: usize = 32;` in dtolnay/semver's `version_req`).
Such a finding used to read a bare unknown that named no test. The bounded
walk (and past it the deep walk) from the owner now names the witness test,
its entry and the owner, so the user has a path to inspect. The class stays
`static_unknown`, nothing is related and no credit is added; the finding no
longer carries a canonical gap, as for every other witnessed limit. Fixture:
`fixtures/rust_const_branch_reader_transitive_limit/`.
A finding that is `static_unknown` because a helper name is not unique
(stop reason `helper_identity_unresolved`, RIPR-SPEC-0159) is not admitted
(#18829): it already names its reason and its definition sites, and the
name-only walk cannot tell the same-named functions apart, so it keeps its
own next step.

#22635 extends it to a changed `const` or `static` outside a function, which
has no owner. The walk starts from the production functions of the same file
that read it (RIPR-SPEC-0048 reads them the same way, and none when the file
declares two constants of that name). A reader counts only when no other
function of the workspace has its name. When no walk finds a test, and the
package's integration tests run its program (#21323), the finding names that
limit for the first reader. The next step ends with the reader and the changed
constant. A test that calls a reader itself is related as before and names no
limit. The class stays `static_unknown` and nothing is credited. Not read: a
reader in another file. Tests: `crates/ripr/tests/changed_constant_reader.rs`.

For a weak-reach `infection_unknown` finding, the human digest labels the transitive witness's limitation description **Analyzer limit**. Direct-call and unwitnessed findings keep their existing guidance.

#11719 adds a witness-less trait-dispatch ambiguity limit for `no_static_path` findings (dtolnay/semver `display::pad`: a private helper called from `impl Display for Version { fn fmt }` while the crate has many `fmt` impls). A test reaches such an impl through `format!`, `==` or `to_string`, which leave no call fact, and the by-name walk cannot tell which of several same-named trait-impl methods a test reaches. It is the last reach witness tried, after the facade witness, so no traced or structural witness is displaced:

1. The owner is called directly (a non-macro call fact) from a method of an `impl Trait for X` block.
2. The method's name is one the language calls without naming it (`fmt`, `eq`, `partial_cmp`, `add`, `next`, `from`, ...; the implicit-dispatch list), and the crate has two or more trait-impl methods of that name. A name with one impl identifies it (the unique-impl rule) and a method outside the list is not dispatched implicitly, so neither fires. An owner that is itself an implicit-dispatch method does not fire.
3. The index holds at least one test.

When it fires the finding gets `static_limit_kind = rust_transitive_reach_unresolved`, the `transitive_reach_unresolved` stop reason, and evidence: the ambiguity message, a ``Trait-dispatch ambiguity: owner `pad` is called from 1 of the 7 `fmt` impls in this crate (Version); ripr cannot tell which of the calling impls, if any, a test reaches.`` line (at most five candidate impls named, then "and N more"; `Trait for Type` labels only when the callers span traits), and the four `limitation_*` detail lines. There is no witness test, so no `For example, the test ...` line is written and no test is related. Class, reach, related tests, confidence and actionability are unchanged, and no runtime claim is made. The candidates are the calling impls, never a reach credit. Known limit: only direct callers are listed (a chain `fmt -> helper -> owner` is covered by the name walk only when a test calls a name on it).

### When NOT found

After a completed search, retain the existing finding. A bounded search
that leaves dependent files out cannot rule out a caller in those files.
RIPR-SPEC-0171 (#21975) records that scope and withholds a bare no-path
result as `static_unknown`. A witness found in the searched files keeps
its evidence and the treatment above. A smoke test linked by file or name
alone cannot establish reach either. When the primary index is incomplete
and shows no entry to the owner, withhold an unwitnessed
`reachable_unrevealed` as `static_unknown` with weak reach and the original
test location. A direct call with no assertion keeps its original class.

### Fail-closed boundaries

- A witness never promotes reach or credits a test. Preserve the class,
  including proximity-only `weakly_exposed` (#7071). Proc-macro library
  code (#8999) and an incomplete search without a witness (#21975) can
  withhold a bare no-path result as non-actionable `static_unknown`.
- Walk is NAME matching over LEXICAL call facts only — no AST resolution, no visibility tracking.
- The witness walk is bounded at MAX 5 hops. Past it, the walk only asks
  whether a test enters the chain at any depth, and names the same
  limitation when one does (#8047); it never ranks a deeper witness above a
  shallower one.
- Macro invocations (`name!`) stop the walk immediately at that branch.
- Callees not found in the production function set stop that branch (fail-closed on external deps).
- The message uses "may" language: "may call toward this change through a path ripr does not fully trace."

### Proc-macro crates (#8999)

Obligation: a finding that would read `no_static_path` and sits in the library
of a proc-macro package reads `static_unknown` (severity `note`), because tests
reach proc-macro code through `#[derive]`/attribute expansion in another crate,
which ripr does not follow.

- Proc-macro library code is a module of the library of a package whose
  manifest sets `[lib] proc-macro = true` (or `proc_macro`), read through the
  committed-source overlay so a dirty `Cargo.toml` cannot change a
  committed-history finding. A build script, `src/main.rs`, `src/bin/**`,
  explicit `[[bin]]`/`[[example]]`/`[[test]]`/`[[bench]]` targets, and
  `tests/`, `benches/`, `examples/` are not library code and keep
  `no_static_path`. A missing or unreadable manifest keeps `no_static_path`.
- A file under the library source directory that only a bin consumes (a
  module `main.rs` declares) still counts as library code. That direction is
  safe: the result is `static_unknown`, an abstention, never a promotion or a
  gap claim.
- There is no source-text fallback: a `#[proc_macro_derive]` spelled in a
  comment or string changes nothing.
- The rewrite runs after the transitive and macro witness searches, so a
  witness pointer they found stays; the `transitive_reach_unresolved` and
  `macro_reach_unresolved` stop reasons (which say the class stays
  `no_static_path`) are dropped and `static_probe_unknown` is the stop reason.
- Reach and the stages that followed only from reach being ruled out
  (activate/observe/discriminate and their evidence lines) become unknown with
  truthful summaries; evidence gains a `proc_macro_expansion:` line. A negative
  a stage established on its own evidence is kept.
- A `static_unknown` finding that still carries a ruled-out `reach no` (an
  unmodelled-syntax probe classified `static_unknown` without passing through
  `no_static_path`: its owner may be reached unseen, i.e. named elsewhere in
  the workspace outside its own fn line or a std-trait impl method; #10088) gets the
  same reach/stage/evidence/next-step rewrite; its class is already the unknown.
- Never promotes: only `no_static_path` and a `static_unknown` with ruled-out
  reach are rewritten, only to `static_unknown`.

### Wire format

| Field | Value when fires | Value when not fires |
|-------|------------------|----------------------|
| `classification` | unchanged (`no_static_path`, or `weakly_exposed` when proximity-only) | unchanged |
| `static_limit_kind` | `"rust_transitive_reach_unresolved"` | omitted / null |
| `stop_reasons` | includes `"transitive_reach_unresolved"` | unchanged |
| `evidence` | includes the limitation message | unchanged |

#### A reaching test in the owner's own file (#18998)

When the witness test (not a derive witness) is indexed in the same file as
the changed owner, the evidence also carries
``limitation_direct_test_route: `owner` is declared in <file>, where the test `name` already lives``.
A test in that file can call the owner directly whatever its visibility, and
ripr reads a direct call, so the next step no longer says tests cannot close
the limitation. Every surface (human, human-full, explain, agent `stop=`,
MCP) instead names the untraced edge, says a test there that calls the owner
directly and asserts its result is one ripr can read, and keeps the
non-claim: the limitation does not establish a missing test. Class,
`static_limit_kind`, stop reasons and actionability are unchanged. A witness
in another file, and the integration public-API limit, keep the earlier
wording.

A doc example is compiled as its own crate and cannot call a private owner
(#20671). When the witness is a doc example in the owner's file, the route
names the first ordinary test of that file instead, and is omitted when the
file has none.

### A test holds the value whose trait method changed (#21363)

A loop, an adapter such as `rev()` or a helper that takes any iterator runs
`next`, `size_hint` or `fold` without naming them, and `to_string()` runs
`Display::fmt`. When no test is seen calling such a method and no traced
witness exists, ripr names `rust_trait_dispatch_unresolved` if a test holds a
value of the type:

- the owner takes `self` and is in a production `impl Trait for Type`, where
  `Trait` is `Iterator`, `DoubleEndedIterator`, `ExactSizeIterator` or
  `Display`;
- the test is not ignored and belongs to the owner's own known package;
- the test names `Type` in code, or calls a function whose every production
  definition in the index declares `Type` as its return type. A call bound
  with `let _ =` drops the value at once and does not count;
- the name is that type's own: written plainly or through `crate`, `self`,
  `super` or the package's library name. `foreign::Type`, or a `Type` the test's
  file imports from another crate or module, is another type;
- for `Display`, the test also formats something: `to_string` or a formatting
  macro.

A test that is only named like the method, such as `mul_size_hints` for a
`size_hint`, does not prevent this, unless that test itself holds a value of
the type: then its own assertion is read and the gap stays.

The finding keeps its class, no test is credited or related, and the next step
names one test to read: first one that calls a method of the same name, then one
that compares a value exactly, then file and line order. When it is the only
one, the step asks for a new test if that one would not fail. When others fit
too, the step says how many and asks to inspect them before adding a test. A `static_unknown` finding
whose related tests are linked by a shared file, module or name only takes the
same limits as the other classes.

Where the implicit-call rule of RIPR-SPEC-0240 applies, that rule keeps the
finding.

### A trait method that only trait code runs (#21495)

A framework or a function that takes `dyn Trait` runs the methods of a
project's `impl Trait for Type`; no test names them. The rule above also
applies to these traits:

- `Trait` is declared in the workspace and code outside the tests takes any
  value of it: `dyn Trait`, `impl Trait` or a generic bound. The test holds a
  value of `Type`, read as above, and calls something besides the function that
  made the value. The owner may have no `self`, because the value's type
  selects it.
- `Trait` is any trait outside the standard library, the owner takes `self`,
  and a test calls `.method(` with the owner's name on a value whose type is
  not read. The test's file names the trait, which Rust needs in scope for the
  call, and the method is not one that standard types have too (`get`, `len`,
  `insert`). A test that names another type with a method of that name, or calls
  a function that returns one, is about that type and does not count. The next
  step says that the type is not read.

Traits of the standard library other than the four above stay out: a `.clone()`
in a test is nearly always on another value. The finding keeps its class, and
no test is credited or related.

### Advice for a line behind a caller (#21363)

When a traced witness names the limit on a `weakly_exposed`,
`reachable_unrevealed` or `infection_unknown` finding whose related tests are
linked by proximity only, or on a `static_unknown` finding, the next step names
the test to read. `no_static_path` and a `weakly_exposed` finding with a test
named after the owner keep the sentence that names the unresolved edge: "No test is seen
calling `width` directly, but `tests/persist.rs` uses `persist`, and ripr matched
calls from `persist` to `width` by name only. ripr cannot tell whether that test
would notice this change. Read `saves` (line 4). If it would not fail when this
line is wrong, add a test that would." It claims no lead and no absence: the
test's `persist` may be another function of that name, and a test may call
`width` on a value ripr cannot type.

## Non-Goals

- Promoting `no_static_path` to `weakly_exposed` or higher — that is the next P3 slice.
- Tracing macro invocations or generic dispatch — explicit fail-closed boundary.
- Tracking visibility (pub vs pub(crate)) — not available in lexical call facts.
- Reach credit through a chain of any depth. A path past 5 hops names the
  limitation only (#8047); the classification never changes.

## Acceptance Examples

RIPR-SPEC-0118 refines the two integration-test examples below to
`static_limit_kind: rust_integration_public_api_path_unresolved`. Non-integration
transitive helper witnesses keep `rust_transitive_reach_unresolved`.

1. **Positive (limitation fires)**: `pub(crate) fn inner()` changed; integration test calls
   `outer()` which calls `inner()`. Direct-call classifier finds no test for `inner`. BFS finds
   `test → outer → inner`. Result: `no_static_path` + `static_limit_kind: rust_transitive_reach_unresolved`.
   Fixture: `fixtures/rust_transitive_reach_positive/`.

2. [abstain] **Test-helper public API chain (limitation fires)**: a semver-shaped integration test calls
   a test helper (`assert_public_api_accepts`), the helper calls a public API function, and the
   API flows through internal helpers to the changed owner (`matches_greater`). Result:
   `no_static_path` + `static_limit_kind: rust_transitive_reach_unresolved`, with a witness naming
   the helper entry point. Fixture: `fixtures/rust_transitive_reach_test_helper_chain/`.

3. **Negative (limitation does NOT fire)**: `apply_fee` changed; no tests at all. BFS finds no
   candidate path. Result: bare `no_static_path`, no `static_limit_kind`. Classification unchanged.
   Fixture: `fixtures/rust_transitive_reach_negative/`.

4. [abstain] **Fail-closed on macros**: test calls `my_macro!()` which calls the owner — BFS stops at macro.
   No transitive-reach limitation fires (no candidate path found through macros), and
   the finding stays `no_static_path`; RIPR-SPEC-0119 example 1 names the macro-wrapped
   test call limit on that finding.

5. [abstain] **Depth boundary**: test → fn_a → fn_b → fn_c → fn_d → fn_e → fn_f → owner (6 hops) —
   exceeds the 5-hop witness walk, so the walk continues past it and finds the
   test entering the chain at `fn_a` (#8047). Result: the same limitation as
   example 1, naming that test. Classification unchanged (`no_static_path`, or
   `weakly_exposed` when proximity-only). The verdict corpus row
   `tokens-base-six-hop-chain` (a proximity-only `weakly_exposed` owner six helper
   hops from its only pinning test) reads `limited`. A 6-hop chain no test
   enters still finds nothing.

6. **Existing tests found directly**: direct-call classifier finds a test for the owner (related_tests
   non-empty, with at least one relation that is not proximity-only). BFS does NOT run. Finding classified normally (infection_unknown or higher).

## Required Evidence

- `StaticLimitKind::RustTransitiveReachUnresolved` added to `domain/language.rs`.
- `StopReason::TransitiveReachUnresolved` added to `domain/probe.rs`.
- `analysis/classify/transitive_reach.rs` module with BFS walk, bounded at depth 5, fail-closed on
  macros/externals.
- Wired in `analysis/language/rust/mod.rs` `analyze_diff` and `analysis/language/rust/repo.rs` `analyze_repo_with_rust_config` post-classify guards.
- Positive fixture: `fixtures/rust_transitive_reach_positive/` — limitation fires.
- Test-helper public API fixture: `fixtures/rust_transitive_reach_test_helper_chain/` — limitation fires.
- Negative fixture: `fixtures/rust_transitive_reach_negative/` — limitation does NOT fire.
- Unit tests covering: positive path, no path, depth-5 boundary (found), depth-6 (found by
  the walk past the bound, not found when no test enters the chain), a witness within the
  bound winning over a deeper one, the deeper walk running after the macro witness, macro
  skip, external callee stop, honest message language.
- JSON evidence and human output surface the limitation detail: last established
  edge, first unresolved edge, analyzer route, and non-claim.

## Test Mapping

- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_test_calls_outer_which_calls_owner_then_witness_is_captured`
  — positive path found
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_no_path_to_owner_then_witness_is_none`
  — no path, limitation does not fire
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_witnesses_at_different_depths_then_the_closest_entry_is_named`
  — the entry closest to the owner is named before file order; ties keep file order (#14970)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_method_syntax_call_to_a_free_entry_then_it_does_not_win_on_depth`
  — a `.name(..)` call to a free-function entry does not outrank a farther free call (#14970)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::method_syntax_detection_reads_whole_names_outside_strings`
  — method-syntax detection reads whole names outside strings and comments (#14970)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_an_admission_rule_then_a_refused_nearer_witness_does_not_hide_an_admitted_one`
  — with an admission rule, only admitted witnesses are ranked, within and past the bound (#14970)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::a_file_applying_two_derives_offers_the_one_closest_to_the_owner`
  — a file applying several reaching derives offers its closest admitted one (#14970)
- `crates/ripr/tests/cross_package_wrapper_reach.rs::a_nearer_unrelated_namesake_does_not_hide_the_dependent_wrapper`
  — a nearer refused namesake chain does not drop the cross-package limit (#14970)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_path_at_depth_5_then_witness_is_captured`
  — depth 5 boundary: still finds
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::given_path_depth_6_then_the_walk_past_the_bound_names_a_witness`
  — depth 6: the walk past the bound names the entering test; a test that enters no
  chain name still finds nothing (#8047)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::a_witness_within_the_bound_wins_over_a_deeper_one`
  — a witness within 5 hops is named before the deeper walk runs (#8047)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::the_walk_past_the_bound_skips_levels_no_test_enters`
  — an 8-hop chain entered only at the top is found; a back-edge cycle neither loops nor
  invents a witness (#8047)
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::a_test_declaration_on_a_deep_level_does_not_end_the_walk`
  — a test named like a deep chain function does not stop the walk short of a real
  caller (#8047)
- `crates/ripr/src/analysis/test_grip_evidence/tests.rs::seam_behind_a_helper_chain_past_five_hops_is_opaque_not_ungripped`
  — the same witness keeps a repo seam `opaque` (RIPR-SPEC-0230 rule 5, #8047)
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_chain_past_five_hops_does_not_displace_the_macro_witness`
  — a one-macro-hop witness stays named beside a seven-hop chain; without the macro, the
  chain names the transitive limit (#8047)
- `crates/ripr/src/analysis/test_grip_evidence/tests.rs::seam_reach_past_five_hops_does_not_displace_a_macro_witness`
  — the walk past the bound is also the last seam reach witness (#8047)
- `crates/ripr/src/analysis/language/rust/proximity_reach_tests.rs::a_no_static_path_chain_past_five_hops_does_not_displace_the_macro_witness`
  — the same order for a `no_static_path` finding with no related test (#8047)
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_macro_call_in_test_calls_then_macro_is_skipped`
  — macro invocations skipped
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_callee_not_in_crate_then_walk_stops_fail_closed`
  — external callees stop walk
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::wire_message_contains_honest_may_language_and_no_coverage_claim`
  — message uses "may", no coverage claim
- `crates/ripr/src/analysis/classify/transitive_reach/tests.rs::transitive_reach_limitation_detail_names_edges_route_and_non_claim`
  — JSON evidence names the last established edge, first unresolved edge, analyzer route, and non-claim
- `crates/ripr/src/output/human/tests.rs::human_output_surfaces_static_limitation_detail`
  — human output projects limitation detail under `Limitation detail`

- `crates/ripr/src/analysis/classifier/tests.rs::given_uncalled_owner_in_manifest_proc_macro_crate_without_markers_when_classified_then_static_unknown`
  — proc-macro obligation: manifest authority, stages and evidence made consistent
- `crates/ripr/src/analysis/classifier/tests.rs::given_non_library_target_of_proc_macro_package_when_classified_then_still_no_static_path`
  — build script, bin and integration test keep `no_static_path`
- `crates/ripr/src/analysis/classifier/tests.rs::given_proc_macro_marker_only_in_comment_or_string_of_ordinary_crate_when_classified_then_still_no_static_path`
  — no source-text fallback
- `crates/ripr/src/analysis/facts/member_crates/tests.rs::a_dirty_manifest_does_not_flip_the_committed_answer`
  — committed-overlay manifest read, both directions, fail closed when absent at HEAD
- `crates/ripr/tests/proc_macro_no_static_path.rs::proc_macro_library_reads_static_unknown_in_findings_json_and_human`
  — JSON and human output
- `crates/ripr/tests/proc_macro_no_static_path.rs::ordinary_library_with_the_same_source_keeps_no_static_path`
  — discriminating negative
- `crates/ripr/tests/proc_macro_no_static_path.rs::a_transitive_witness_survives_the_proc_macro_withhold`
  — witness limit kind and pointer kept, transitive stop reason dropped
- `crates/ripr/tests/proc_macro_no_static_path.rs::build_script_of_a_proc_macro_package_is_not_proc_macro_library_code`
  — diff-path negative for a build script
- `crates/ripr/tests/proc_macro_no_static_path.rs::proc_macro_static_unknown_with_a_production_caller_does_not_claim_reach_no`
  — an unmodelled-syntax `static_unknown` whose owner may be reached unseen reads `reach unknown`, not `reach no` (#10088)
- `crates/ripr/tests/proc_macro_no_static_path.rs::ordinary_static_unknown_with_a_production_caller_keeps_reach_no`
  — discriminating negative: an ordinary crate keeps `reach no`
- `crates/ripr/tests/agent_static_trace_limit.rs::infection_unknown_static_trace_limit_shares_its_action_across_surfaces`
  — the step names the test and claims a match by name only
- `crates/ripr/tests/agent_static_trace_limit.rs::a_direct_call_ripr_cannot_type_is_not_denied`
  — a test that does call the owner is not denied

## Implementation Mapping

| Component | Location |
|---|---|
| `StaticLimitKind::RustTransitiveReachUnresolved` | `crates/ripr-contract/src/domain/language.rs` |
| `StopReason::TransitiveReachUnresolved` | `crates/ripr-contract/src/domain/probe.rs` |
| BFS walk module | `crates/ripr/src/analysis/classify/transitive_reach.rs` |
| Module export | `crates/ripr/src/analysis/classify/mod.rs` |
| Wiring (diff mode) | `crates/ripr/src/analysis/language/rust/mod.rs::analyze_diff` |
| Wiring (repo mode) | `crates/ripr/src/analysis/language/rust/repo.rs::analyze_repo_with_rust_config` |
| JSON evidence detail | `crates/ripr/src/analysis/classify/transitive_reach.rs::transitive_reach_limitation_detail_lines` |
| Human renderer detail | `crates/ripr/src/output/human/sections.rs` |
| Positive fixture | `fixtures/rust_transitive_reach_positive/` |
| Test-helper public API fixture | `fixtures/rust_transitive_reach_test_helper_chain/` |
| Negative fixture | `fixtures/rust_transitive_reach_negative/` |

## CI Proof

- `RUSTFLAGS="-D warnings" cargo build -p ripr -p xtask` — exit 0.
- `cargo test --workspace` — all pass including new BFS unit tests.
- `cargo clippy --workspace --all-targets -- -D warnings` clean.
- `cargo fmt --check` clean.
- `cargo xtask check-static-language` pass (limitation uses "no_static_path", not forbidden vocabulary).
- `cargo xtask check-architecture` pass.
- `cargo xtask check-no-panic-family` pass.
- `cargo xtask check-allow-attributes` pass.
- `cargo xtask check-doc-artifacts` pass.
- `cargo xtask check-doc-index` pass.
- `cargo xtask check-spec-format` pass.
- `cargo xtask check-traceability` pass.
- `cargo xtask goldens check` clean (no existing no_static_path classifications changed).
- `cargo xtask fixtures` clean (both new fixtures pass).

## Metrics

- Gate: 0 golden drift on existing fixtures; 3 transitive-reach fixtures passing.
- RIPR-SPEC-0118 supersedes the integration-origin fixture wire kind with
  `rust_integration_public_api_path_unresolved`.
- Behavioral repro: positive fixture shows `static_limit_kind: "rust_transitive_reach_unresolved"`,
  classification stays `no_static_path`. Negative fixture shows bare `no_static_path`, no `static_limit_kind`.
