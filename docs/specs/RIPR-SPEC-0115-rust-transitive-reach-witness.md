# RIPR-SPEC-0115: Rust Transitive-Reach Witness

Status: accepted

Owner: product / swarm

Created: 2026-06-16

Linked issues:

- First-run-trust campaign, P3.1 ("visibility before inference"). RIPR-SPEC-0114 detects a
  bounded transitive path from a test to the changed owner and names the limitation
  (`rust_transitive_reach_unresolved`), but discards *which* test produced the path. A new user
  sees an opaque "a test may reach this through a path ripr does not fully trace" with no pointer
  to the test, so they cannot go check it. This slice names the witness.

Linked PRs:

- [#1310](https://github.com/EffortlessMetrics/ripr-swarm/pull/1310) -
  names the transitive-reach witness test and entry symbol.

Support-tier impact:

- No tier change. This spec enriches the existing `rust_transitive_reach_unresolved` limitation
  message (an entry already in `Finding.evidence`) with a concrete pointer to the witnessing test
  (file:line) and the entry public-API symbol it called. Classification stays `no_static_path`
  (fail-closed); no promotion; the witness is NOT added to `related_tests`.
- No new JSON field. The witness is rendered into the existing `evidence: Vec<String>` channel and
  the existing `stop_reasons`. No `schema_version` bump.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- No new `StaticLimitKind`, `StopReason`, crate, binary, dependency, parser, runtime executor, or
  LSP server. Reuses `StaticLimitKind::RustTransitiveReachUnresolved` and
  `StopReason::TransitiveReachUnresolved` from RIPR-SPEC-0114.

## Problem

RIPR-SPEC-0114 made `no_static_path` honest when a bounded BFS finds a plausible transitive path
(test → public façade → ... → changed `pub(crate)` owner). But the emitted message is generic:

> ripr saw a test reaching public API that may call toward this change through a transitive path it
> does not fully trace ...

A first-run user reading that has no idea *which* test ripr is talking about, so the limitation is
honest but not actionable-to-read. The user cannot open the test and judge for themselves whether
their change is exercised. The information needed to name the witness — the test that started the
successful walk and the entry symbol it called — is already computed inside the BFS and then thrown
away.

This slice surfaces it: name the witnessing test (file:line) and the entry public-API symbol, so
the limitation points the user at something concrete to inspect.

## Behavior

### Trigger condition

Unchanged from RIPR-SPEC-0114. After the direct-call classifier returns
`ExposureClass::NoStaticPath` with empty `related_tests`, the Rust adapter runs the bounded BFS
(`has_transitive_candidate`). The only change: when a candidate path is found, the walk records the
**witness** instead of returning a bare `true`.

### Witness data

`has_transitive_candidate` is changed to return `Option<TransitiveWitness>` (where `Some` replaces
the old `true` and `None` replaces `false`). `TransitiveWitness` carries, from the `TestFact` and
the first hop that produced the successful walk:

- `test_name: String` — the witnessing test function name.
- `test_file: PathBuf` — the test's source file.
- `test_line: usize` — the test's start line.
- `entry_symbol: String` — the non-macro, non-direct callee the test invoked that began the
  walk reaching the owner (the "public-API entry point").

### Determinism

When more than one test witnesses a path, the witness is selected **deterministically**: candidate
witnesses are ordered by `(rank, test_file, test_line, test_name, entry_symbol)` and the first is
chosen, where rank is 0 for a corroborated call entry, 1 for an uncorroborated one and 2 for a derive
entry (see **Derive entries** below). This keeps goldens stable regardless of index iteration order. If `N > 1`
witnesses exist, the rendered message notes the count ("and N other tests") without enumerating
them.

A candidate is **corroborated** when its entry symbol names a production function that calls toward
the owner and that function is either a free function, or an associated function the test calls on
a receiver resolved to its `impl` self type (a constructor, type annotation, UFCS `Type::method`,
struct literal, or a suffixed numeric literal such as `1.5f64` or `(-0.0f64)` for a primitive self type,
while unsuffixed literals fail closed; a binding's type is its annotation or initializer head, so `Cache::new(Site::default())`
binds a `Cache`; only associated calls named `new`, `default`, `from`, `new_*`, `from_*` or `with_*`, or an enum tuple
variant, count as an initializer head; a bracketed receiver such as `(site).build()`, `Site::new().build()`
or `Site { .. }.build()` is resolved from that whole expression, while method chains, calls of other
functions or macros, and types named in argument lists fail closed; an unresolved receiver is not corroborated). Name-only facts cannot tell
`Site::build` from `Cache::build`, so without this rank a unit test calling an unrelated type's
same-named method could win on file order alone (#5481). A function's declaration line, which call
facts record under the function's own name, does not count as a call onward; a real call to a
same-named function on another type (`self.queue.build()`) does.
Corroboration only ranks candidates: it never removes one, never changes the count, and never
changes classification. Within one test, a corroborated entry symbol is preferred over a bare
name match before the lexicographic tiebreak.

**Derive entries (#6924).** Attribute arguments are not calls: `#[derive(Error)]` records no call
to a function named `derive` (parameter attributes that run their arguments, such as rstest's
`#[values(..)]`, `#[with(..)]`, `#[case(..)]`, `#[future(..)]`, `#[test_case(..)]` and
`#[strategy(..)]`, still do). A test with no call
entry instead witnesses through a derive when its file applies `#[derive(Name)]` (not under
`cfg_attr`) and the in-workspace function a `#[proc_macro_derive(Name)]` attribute annotates itself
calls the owner or a reaching name (a same-named function elsewhere lends it nothing). The derive is matched by its last path
segment and is file-wide, so it ranks after every call witness (rank 2, after corroborated 0 and
uncorroborated 1), and every test in such a file counts toward "and N other tests". The pointer then reads "the test `t` (file:line) is in a file that applies
`#[derive(Name)]`, expanded by `fn`" and the last established edge is
`test (file:line) in a file applying #[derive(Name)] -> entry fn`, since the derive may sit on
another item in that file. The annotated function is the first same-named function at or after the
attribute's line, and its own declaration fact is not a call onward. ripr does not check that the test's crate depends on that
proc-macro crate, or expand the macro; classification stays `no_static_path`.

### When found

Unchanged: set `Finding.static_limit_kind = Some(StaticLimitKind::RustTransitiveReachUnresolved)`,
push `StopReason::TransitiveReachUnresolved`, and push the limitation message to `Finding.evidence`.

RIPR-SPEC-0118 refines this static-limit kind when the witness starts in an
integration test path: those findings use
`rust_integration_public_api_path_unresolved` while preserving this spec's
witness channel, stop reason, classification, and fail-closed boundaries.

The `evidence` channel now carries **two parts**: the existing generic
`RUST_TRANSITIVE_REACH_MESSAGE` framing, followed by a concrete witness pointer, e.g.:

> For example, the test `test_uses_outer` (tests/it.rs:12) calls `outer`, an entry point that may
> lead here. Inspect it to judge whether this change is observed.

The witness pointer uses the same "may"/candidate language — it states the test calls the *entry
symbol*, NOT that the test reaches or covers the change.

**Human output:** the human renderer surfaces the witness pointer under a dedicated `Where to look`
section (after `Stop reasons:`), so a first-run CLI user — not only JSON consumers — sees which test
to open. The producer (`analysis::classify::transitive_reach`) and the renderer
(`output::human`) agree on one shared prefix constant
(`domain::TRANSITIVE_REACH_WITNESS_PREFIX`) so the JSON evidence string and the human line stay
single-sourced (reuse, don't fork). No structured JSON field is added; the witness lives in the
existing `evidence` vec (0114's established limitation-prose channel).

Because the witnessed limitation names a candidate test, the same finding MUST NOT retain the
generic "No tests were found" infection summary. It must use the narrower statement that no
statically reachable test path was confirmed. That preserves the limitation while avoiding the
first-run contradiction "Where to look: test X" plus "No tests were found".

### When NOT found

Unchanged: bare `no_static_path`, no `static_limit_kind`, no witness.

### Fail-closed boundaries

- NEVER change classification from `no_static_path`. No promotion.
- The witness is NOT added to `related_tests` — that channel is reserved for direct/verified
  relations. The witness lives only in `evidence` (and the internal stop-reason), clearly labeled
  as a candidate entry point.
- The witness pointer NEVER says the test "reaches", "covers", "tests", or "exercises" the change.
  It says the test calls an entry symbol that "may lead here".
- All RIPR-SPEC-0114 boundaries are inherited unchanged: name-only matching over lexical call
  facts, depth ≤ 5 (and, only when that names no witness, the walk past the bound of #8047),
  stop at macros, stop at out-of-crate callees.

### Wire format

| Field | Value when fires | Value when not fires |
|-------|------------------|----------------------|
| `classification` | `no_static_path` (unchanged) | `no_static_path` (unchanged) |
| `static_limit_kind` | `"rust_transitive_reach_unresolved"` | omitted / null |
| `stop_reasons` | includes `"transitive_reach_unresolved"` | unchanged |
| `evidence` | generic framing **+ concrete witness pointer** naming test file:line and entry symbol | unchanged |
| `static_limitation` | additive object with `kind`, `last_established_edge`, `first_unresolved_edge`, `analyzer_route`, and `non_claim` when all four evidence detail lines are present | omitted |
| `related_tests` | unchanged (witness NOT added) | unchanged |

### Local function aliases (#8999)

A test that calls a function only through a simple local alias, such as
`let from_isoywd = NaiveDate::from_isoywd_opt; from_isoywd(..)`, gains one
call fact for the aliased function, spelled as the aliased path call
(`NaiveDate::from_isoywd_opt(..)`) from the alias call's own bytes. It is
reach evidence only: the call fact never strengthens an oracle, and argument and
free-function readers see the call exactly as if the path had been written.
The alias is accepted only when all of these hold, and otherwise adds nothing:

- one immutable, untyped `let NAME = a::b::snake_case_fn;` with a qualifier
  (a bare single-segment name may be a local closure or fn-pointer
  parameter);
- the binding is not inside a macro token tree (`stringify!(let ..)`);
- every other mention of `NAME` in the body is a direct `NAME(..)` call after
  the binding (no second `let`, `mut`, parameter, pattern or loop binding,
  nested `fn`, macro or field mention, or passing the alias along);
- the call's parentheses close on the same line.

Under #9478 the same reader also accepts an explicit safe Rust `fn(..)`
pointer annotation on an unattributed immutable identifier declaration in the
test's root statement list. No other declaration may bind that identifier,
including a raw spelling, and body-local glob imports refuse the alias.
A bare target then additionally requires that the parsed
body bind no value of its name; this excludes a local closure, function or
pointer parameter. Unsafe/ABI pointer types, casts and type aliases remain
unresolved. Every mutation, shadow, forwarding and use-bound above still
applies. RIPR-SPEC-0197 separately admits a literal whole-value assertion of
such a pointer's scalar free-function result; the call fact alone grants no
oracle credit.

Legacy untyped aliases keep their body-wide mention rule. Typed aliases use the
root declaration bounds above; pins additionally require the adjacent original
root assertion under RIPR-SPEC-0197. At most 64 aliases are considered per body;
typed candidates also consume that parse budget when refused. The path is
matched by its last segment name only and is never resolved to a definition.

### Non-ASCII call names (#18124)

Rust accepts non-ASCII identifiers (`fn prëis`, `fn 日本`). A call fact names
the whole identifier before the `(`: the scan walks back by character, keeping
ASCII alphanumerics, `_` and every non-ASCII character except whitespace, so
`prëis(x)` (or its decomposed spelling with U+0308) records a call to `prëis`,
not to its ASCII tail `is`. The non-ASCII whitespace Rust accepts (U+0085,
U+200E, U+200F, U+2028, U+2029) ends the name, so `return<U+0085>price(1)`
still records `price`. Non-ASCII punctuation glued to a name (`x→foo(`) makes
a name that matches no owner: a missed call, never another owner's. A caller
such as `fn price(x) { prëis(x) }` therefore keeps its hop to a changed
`prëis`, and a test that calls `price` reaches it as it would an ASCII-named
owner. ASCII names read exactly as before.

## Non-Goals

- Adding the witness to `related_tests` — explicit fail-closed boundary.
- Listing every witnessing test — only the deterministic first witness is named (count noted).
- Promoting `no_static_path` to any higher class — that remains a separate, deferred slice that
  requires visibility/disambiguation facts ripr does not yet have.
- Tracing through macros, generics, or trait dispatch — inherited RIPR-SPEC-0114 boundaries.

## Acceptance Examples

RIPR-SPEC-0118 refines the integration-test examples below to
`static_limit_kind: rust_integration_public_api_path_unresolved`. The witness
requirements in this spec remain unchanged.

1. **Positive (witness named)**: `pub(crate) fn inner()` changed; integration test
   `test_uses_outer` in `tests/it.rs` calls `outer()` which calls `inner()`. Result:
   `no_static_path` + `static_limit_kind: rust_transitive_reach_unresolved`, and the evidence
   includes "the test `test_uses_outer` (tests/it.rs:NN) calls `outer`, an entry point that may
   lead here." Fixture: `fixtures/rust_transitive_reach_positive/` (re-blessed: message-only drift).

2. [abstain] **Test-helper public API chain (witness named)**: an integration test calls a helper,
   the helper calls a public API function, and that API flows through internal helpers to
   the changed owner within the bounded walk. Result: `no_static_path` +
   `static_limit_kind: rust_transitive_reach_unresolved`, and the evidence names the helper
   entry point. Fixture: `fixtures/rust_transitive_reach_test_helper_chain/`.

3. **Negative (no witness)**: no test reaches the owner. Result: bare `no_static_path`, no
   `static_limit_kind`, no witness. Fixture: `fixtures/rust_transitive_reach_negative/` (unchanged).

4. **Deterministic selection**: two tests (`test_a` in `tests/a.rs`, `test_b` in `tests/b.rs`) both
   reach the owner. The named witness is `test_a` (sorts first by file), and the message notes "and
   1 other test".

4a. **Same-named method on another type**: a unit test in `src/render.rs` calls `cache.build()` on
   an unrelated `Cache`, while `Site::build` leads to the changed owner and an integration test
   helper calls `site.build()`. The named witness is the integration test, not the unit test that
   sorts first by file, so RIPR-SPEC-0118 selects
   `rust_integration_public_api_path_unresolved`. Fixture:
   `fixtures/rust_transitive_reach_same_name_other_type/`.

5. **Honest language**: the witness pointer contains "may lead here" and does NOT contain
   "reaches", "covers", "tests", or "exercises".

6. **Class invariance**: in every case above, `classification` stays `no_static_path`; the witness
   never appears in `related_tests`.

7. **No no-tests contradiction**: when the witness pointer is present, neither JSON nor human output
   says "No tests were found". The finding may still say that no statically reachable test path was
   confirmed.

## Required Evidence

- `has_transitive_candidate` changed to return `Option<TransitiveWitness>` in
  `analysis/classify/transitive_reach.rs`; `TransitiveWitness` struct defined there.
- Deterministic witness ordering by `(uncorroborated, test_file, test_line, test_name,
  entry_symbol)`.
- Concrete witness-pointer message builder (reuses "may" language; no coverage claim).
- Wired in `analysis/language/rust/mod.rs` `analyze_diff` and `analysis/language/rust/repo.rs` `analyze_repo_with_rust_config` (the existing
  post-classify guards now consume the witness to build the evidence string).
- Positive fixture re-blessed (message-only drift; class + static_limit_kind unchanged), recorded
  via `cargo xtask goldens bless rust_transitive_reach_positive --reason <reason>`.
- Test-helper public API fixture added:
  `fixtures/rust_transitive_reach_test_helper_chain/`.
- Negative fixture unchanged.
- Unit tests: witness captured on a positive path; `None` on no path; deterministic selection
  across two witnesses; witness-pointer message contains "may lead here" and none of the forbidden
  coverage verbs; witnessed no-path limitation rewrites the generic no-tests infection summary;
  existing RIPR-SPEC-0114 boundary tests (depth, macro, external) still pass with the new return
  type.

## Test Mapping

- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::derive_applied_in_test_file_witnesses_its_proc_macro_function`,
  `path_qualified_derive_is_matched_by_its_last_segment`, `unapplied_or_conditional_derive_gives_no_witness`,
  `derive_whose_function_does_not_reach_the_owner_gives_no_witness`, `a_call_witness_outranks_a_derive_witness`,
  `a_same_named_function_elsewhere_does_not_lend_the_derive_reach`,
  `proc_macro_derive_entries_skip_a_non_ascii_identifier`, `derive_witness_through_the_real_syntax_adapter`,
  `proc_macro_derive_entries_pair_each_derive_with_its_function`
  — derive entries (#6924): positive, path-qualified, negatives, and rank below call witnesses
- `crates/ripr/src/analysis/extract/calls.rs::tests::attribute_arguments_are_not_calls_but_code_after_them_is`,
  `parameter_attributes_that_run_their_arguments_stay_calls`, `an_unclosed_attribute_keeps_the_plain_call_reading`
  — attribute arguments are not call facts, except argument-running parameter attributes
- `crates/ripr/src/analysis/extract/calls.rs::tests::local_function_alias_call_also_reads_as_call_to_the_aliased_function`,
  `alias_fact_text_is_the_aliased_path_call_not_the_whole_line`, `single_segment_alias_is_not_resolved`,
  `alias_bound_inside_a_macro_token_tree_is_not_resolved`, `ambiguous_or_non_function_aliases_are_not_resolved`
  — local function alias calls (#8999): positive, path-spelled fact text, and fail-closed negatives
- `crates/ripr/src/analysis/extract/calls.rs::tests::non_ascii_call_name_is_read_whole`
  — a non-ASCII call name is read whole, not as its ASCII tail (#18124)
- `crates/ripr/src/analysis/extract/calls.rs::tests::rust_unicode_whitespace_ends_a_call_name`
  — Rust's non-ASCII whitespace ends a call name (#18124)
- `fixtures/rust_non_ascii_owner_name_reach` — a test reaches a changed `prëis` through `price` (#18124)
- `crates/ripr/src/analysis/classify/related_tests.rs::tests::given_free_fn_when_test_calls_it_through_a_local_alias_then_direct_owner_call`
  — the alias fact drives the real related-test relation for a free-function owner
- `crates/ripr/src/analysis/classify/activation.rs::tests::value_facts_for_test_reads_alias_call_arguments_not_quoted_owner_text`
  — alias calls read their own arguments, not a quoted target-looking substring
- `crates/ripr/src/analysis/test_grip_evidence/reach_limit.rs::tests::transitive_summary_names_a_derive_entry_without_claiming_a_call`
  — the grip summary does not say the test calls a derive entry
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_test_calls_outer_which_calls_owner_then_witness_is_captured`
  — positive path returns `Some(witness)` naming the test and entry symbol
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_no_path_to_owner_then_witness_is_none`
  — no path returns `None`
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_two_witnesses_then_first_by_file_line_is_selected`
  — deterministic witness ordering
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_same_named_method_on_other_type_then_corroborated_witness_is_named`
  — a test calling the reaching type's method outranks an unrelated same-named method call
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_type_named_away_from_the_call_then_the_test_is_not_corroborated`
  — naming the type away from the call does not corroborate
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_type_only_in_constructor_argument_then_the_receiver_is_not_that_type`
  — a type named only in a constructor argument is not the binding's type
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_cross_type_same_named_call_then_the_caller_still_reaches`
  — a real same-named call on another type still counts as a path onward
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::witness_pointer_uses_may_language_and_no_coverage_claim`
  — message honesty (contains "may lead here"; excludes reaches/covers/tests/exercises)
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_path_at_depth_5_then_witness_is_captured`
  — depth-5 boundary still returns a witness
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_path_depth_6_then_the_walk_past_the_bound_names_a_witness`
  — a depth-6 chain a test enters returns that test's witness from the walk past the bound
  (RIPR-SPEC-0114 example 5, #8047); a test entering no chain name returns `None`
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_macro_call_in_test_calls_then_witness_is_none`
  — macro entry skipped
- `crates/ripr/src/analysis/classify/transitive_reach.rs::tests::given_callee_not_in_crate_then_witness_is_none`
  — external callee stops walk
- `crates/ripr/src/output/human::tests::human_output_surfaces_transitive_reach_witness_as_where_to_look`
  — human renderer surfaces the witness under `Where to look`
- `crates/ripr/src/output/human::tests::human_output_omits_where_to_look_without_witness`
  — no witness line -> no `Where to look` section (fail-closed)
- `crates/ripr/src/analysis/language/rust/mod.rs::tests::witnessed_no_path_limitation_does_not_claim_no_tests_found`
  — witnessed no-path limitations rewrite the generic no-tests infection summary
- `crates/ripr/src/analysis/language/rust/mod.rs::tests::witnessed_no_path_limitation_preserves_other_infection_summaries`
  — non-generic infection summaries are not broadened or rewritten
- `xtask/src/main.rs::tests::evidence_promotion_semantic_assertions_reject_no_tests_claim_with_witness`
  — the corpus assertion fails closed when a witnessed limitation still says no tests were found
- `xtask/src/main.rs::tests::evidence_promotion_semantic_assertions_reject_human_missing_witness_projection`
  — the corpus assertion fails closed when a fixture human golden drops the `Where to look` witness
- `xtask/src/main.rs::tests::evidence_promotion_semantic_assertions_reject_human_mismatched_witness_projection`
  — the corpus assertion fails closed when a fixture human golden keeps a stale witness line
- `xtask/src/main.rs::tests::evidence_promotion_semantic_assertions_reject_missing_human_witness_golden`
  — the corpus assertion fails closed when a fixture-backed witnessed case deletes `expected/human.txt`
- `xtask/src/main.rs::tests::evidence_promotion_semantic_assertions_reject_human_no_tests_claim_with_witness`
  — the corpus assertion fails closed when a fixture human golden still says no tests were found

## Implementation Mapping

| Component | Location |
|---|---|
| `TransitiveWitness` struct + `find_transitive_witness -> Option<TransitiveWitness>` | `crates/ripr/src/analysis/classify/transitive_reach.rs` |
| Deterministic witness selection | `crates/ripr/src/analysis/classify/transitive_reach.rs` |
| Witness-pointer message builder (`transitive_reach_witness_pointer`) | `crates/ripr/src/analysis/classify/transitive_reach.rs` |
| Shared witness prefix constant (`TRANSITIVE_REACH_WITNESS_PREFIX`) | `crates/ripr-contract/src/domain/classification.rs` |
| Module exports | `crates/ripr/src/analysis/classify/mod.rs`, `crates/ripr-contract/src/domain/mod.rs` |
| Wiring (diff mode) | `crates/ripr/src/analysis/language/rust/mod.rs::analyze_diff` |
| Wiring (repo mode) | `crates/ripr/src/analysis/language/rust/repo.rs::analyze_repo_with_rust_config` |
| JSON renderer | emits `static_limit_kind`, evidence, and additive `static_limitation` detail when the limitation detail is complete |
| Human renderer (`Where to look` section) | `crates/ripr/src/output/human/sections.rs` |
| Positive fixture (re-blessed) | `fixtures/rust_transitive_reach_positive/` |
| Test-helper public API fixture | `fixtures/rust_transitive_reach_test_helper_chain/` |
| Same-named method on another type | `fixtures/rust_transitive_reach_same_name_other_type/` |
| Negative fixture (unchanged) | `fixtures/rust_transitive_reach_negative/` |

## CI Proof

- `RUSTFLAGS="-D warnings" cargo build -p ripr -p xtask` — exit 0.
- `cargo test --workspace` — all pass including updated BFS unit tests.
- `cargo clippy --workspace --all-targets -- -D warnings` clean.
- `cargo fmt --check` clean.
- `cargo xtask check-static-language` pass (witness pointer uses no forbidden vocabulary).
- `cargo xtask check-architecture` pass.
- `cargo xtask check-no-panic-family` pass.
- `cargo xtask check-allow-attributes` pass.
- `cargo xtask check-doc-artifacts` pass.
- `cargo xtask check-doc-index` pass.
- `cargo xtask check-spec-format` pass.
- `cargo xtask check-traceability` pass.
- `cargo xtask goldens check` clean after the recorded re-bless of the positive fixture.
- `cargo xtask fixtures` clean (both fixtures pass).

## Metrics

- RIPR-SPEC-0118 supersedes the integration-origin fixture wire kind with
  `rust_integration_public_api_path_unresolved`.
- Gate: positive fixture re-blessed with message-only drift (class + static_limit_kind byte-identical
  except the enriched evidence string); negative fixture 0 drift.
- Behavioral repro: positive fixture's human output names the witnessing test file:line and entry
  symbol with "may lead here" language; classification stays `no_static_path`; the witness does not
  appear under `related_tests`.
