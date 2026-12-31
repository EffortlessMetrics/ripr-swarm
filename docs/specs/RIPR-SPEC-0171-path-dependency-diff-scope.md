# RIPR-SPEC-0171: path-dependency diff-scope expansion

Status: proposed

Owner:

Created: 2026-08-31

Linked proposal:

Linked ADRs:

Linked plan:

Linked issues:

- #2665 (path dependencies not followed), slice C of the program
- #2970 (expand diff scope via reverse-dependency graph)
- #2968/#3037 (slice A: captured path-dependency edges)
- #2969 (slice B: forward/reverse adjacency)
- #10353 (Ready does not scan workspace Rust for a docs-only diff)
- #21975 (a dependent caller outside the index can enter a caller chain)

Linked PRs:

Support-tier impact:

- No tier promotion. Diff-scope expansion widens which files Draft/Fast
  index; it adds no runtime evidence and does not change any support
  tier. [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md) remains the
  tier authority.

Policy impact:

## Problem

In the modes whose diff selection narrows to changed packages (Draft/Fast
with unchanged tests included), a diff that touches only crate `a` indexes
`a`'s files. A behavior change in a path dependency can surface in every
crate that depends on it, but the tests of those dependents are dropped from
the index entirely, so no cross-crate evidence can even be considered. The
forward/reverse path-dependency adjacency built in #2969 was disclosure-only;
no analysis surface consumed it.

## Behavior

In the package-narrowing selections (Draft/Fast with
`include_unchanged_tests`), the Rust adapter expands the changed-package
scope with the package roots of the manifests that reach a changed package
through the reverse path-dependency adjacency:

- the base scope is never dropped: expansion only ever adds packages;
- the walk is transitive (a change in `a` reaches `b` when `b` depends on
  `a` and `c` when `c` depends on `b`) and deterministic (`BTreeMap`/
  `BTreeSet`-ordered);
- scope expansion shares traversal across changed roots: each connected
  reverse edge is examined at most twice, independent of the number of
  changed roots (ordered-map lookup costs still apply). The connected
  traversal result remains the union of single-root walks, each excluding only its own seed; a seed
  reached from another seed stays included;
- cycles are cut by the walk and disclosed on the graph surfaces; the
  reachable set itself stays exact for the walked edges;
- selections without package narrowing are unchanged by expansion: Instant stays
  changed-files-only, Deep stays whole-workspace, Ready stays whole-workspace
  when the diff names at least one Rust file, and
  `include_unchanged_tests = false` stays changed-files-only in every mode;
- Ready with no changed Rust file indexes nothing, matching Instant/Draft/Fast,
  so a docs-only diff does not scan workspace Rust sources (#10353). Deep still
  indexes the whole workspace on an empty changed set;
- a `limited` graph (partial edge inventory) still walks its connected edges
  and discloses that dependents may be missing; an `unavailable` graph (no
  manifest scan) discloses that the expansion did not run and the scope
  stays the changed packages. Neither state may read as a complete reach;
- a `complete` graph needs no disclosure: the walk covered the full captured
  edge inventory, and a complete-but-empty graph truthfully adds nothing;
- the diff-index scope cap keeps its fail-closed behavior unchanged, and the
  expansion counts toward it: a diff whose dependent reach pushes the index
  over the cap fails closed with `diff_scope_oversized` exactly as before;
- two bounds govern a large selection (#5450). `RIPR_MAX_DIFF_INDEX_FILES`
  (default 10,000) is the memory guard and the only one that refuses.
  `RIPR_DIFF_NARROW_INDEX_FILES` (default 1,200, clamped to the guard) is a
  time bound: Draft/Fast narrows dependent packages only when the full
  selection exceeds it, and reach widening stops at it with a named
  limitation, never a refusal. Narrowing keeps the changed packages whole,
  so a changed-package core over the guard is refused before its index is
  built;
- only an index covering every analyzable Rust file can conclude that no
  test runs the owner's callers (#21975). An omitted file may call the
  owner or any intermediate function. A nearby test alone keeps reach
  undecided. A smoke test with no indexed entry cannot support a positive
  reach claim on an incomplete primary index (RIPR-SPEC-0114). Within
  the file budget a completed lexical search keeps its
  own result even when unrelated files remain outside the index. If the
  file budget or the caller depth bound leaves dependents out, name the
  scope, keep proximity evidence, and withhold a bare `no_static_path`
  as `static_unknown`. A witness found within budget keeps the
  RIPR-SPEC-0114 treatment;
- changed files that match no layout heuristic — custom Cargo target paths
  such as `[lib] path = "lib/core.rs"` or `[[bin]] path = "bin/tool.rs"`
  (#3616 review) — are attributed to the nearest discovered manifest
  directory that is an ancestor of the file (longest prefix, the root
  manifest being the empty prefix), using the same scan that names the
  adjacency's manifests. The heuristic fast path is untouched: attribution
  only adds seeds for files the heuristics dropped, and package narrowing
  stays alive when the attributed dependents are the only narrowing input;
- a secondary declared-target index covers every captured edge that carries
  a lexical identity regardless of resolution (#3616 review): when a diff
  deletes or renames a dependency directory, the declaring manifest's edge
  is `TargetMissing` and stays disconnected, but the declarer is still a
  real declared dependent of the identity it named — exactly when a build
  error makes the dependents' tests belong in scope. This reach is one hop
  (no walk runs through a broken edge), matches by manifest identity alone
  (the declared manifest need not exist), is unioned with the connected
  walk without duplication, and is disclosed as ordinary expansion results
  with no extra disclosure;
- an expanded index never costs a changed package the credit its own tests
  give it (#21625). When a finding in a method stays short of `exposed` and
  another indexed package declares a type named like the method's type, the
  changed package is read once more from its own files, the selection a
  package without dependents gets, and an `exposed` finding for the same probe
  replaces the first one. That second reading is taken only when no path
  dependency, dev-dependencies included, leads from the changed package to the
  package of the other type, directly or through further packages, or when no
  file of the changed package takes the type's name from a dependency (#23404):
  none imports it through one, by name, under an alias or by a glob, and none
  spells it after a dependency's path. Otherwise its tests may mean either
  type. Dependencies that are not all known count as such a use. Every other
  finding, and every limitation of the run, stays that of the first reading.

The manifest inventory is read locally; no Cargo invocation, no registry
metadata, and no network access is added.

When the graph is `unavailable` because the analyzed root sits inside a Cargo
package (an ancestor at or below the Git top-level holds the manifest, and
none is at or below the root), the disclosure and the typed limitation name
that package and give `ripr check --root <dir>` for the root that plain
`ripr check` resolves from there, instead of asking for a missing manifest to
be restored (#20825).

## Non-Goals

No forward-direction scope expansion (a changed crate's own dependencies do
not enter scope through this behavior). The
cross-crate package-prefix guard, its uniqueness bypass, and the
`workspace_index_complete` derivation keep their semantics — expansion
participates in that derivation only through the selection it actually
produced. No cross-crate test-oracle crediting change (#2664 owns that). No
change to `input_changed` naming, parity decisions, or the report/JSON
schema shape (the typed limitation below reuses the existing
`analysis_outcome.limitations` entry). No registry or external dependency resolution.

## Required Evidence

- a disclosure line naming the `limited` boundary (partial edge inventory,
  dependents may be missing) or the `unavailable` boundary (expansion did
  not run, scope stays the changed packages) whenever the scope decision
  consults a graph in one of those states;
- the same boundary as a typed `analysis_outcome.limitations` entry
  (`producer_failure`, language-adapter stage) with a reason and a recovery
  step, so the report is `partial_with_limitations` instead of complete
  (#10182); a `complete` graph adds none. Emitted only where the expansion
  runs (Draft/Fast with unchanged tests);
- end-to-end evidence that a Draft-mode diff touching only `a` surfaces the
  dependent crate's test as related evidence through the dependency edge,
  and that the same workspace without the edge does not;
- end-to-end evidence that a custom-target changed file (`[lib] path`
  outside the default layouts) expands its crate's path dependents through
  the manifest-inventory attribution;
- synthetic-provenance evidence that `TargetMissing` edges reach their
  declared dependents, that the connected walk and the declared index agree
  without duplication, and that outside-root declared identities stay out;
- selection-level evidence that the unrelated crate stays out, that
  non-narrowing selections ignore the expansion, and that attributed
  dependents keep package narrowing alive without heuristic changed roots.

## Acceptance Examples

1. Workspace `a <- b <- c` (path dependencies) plus unrelated `d`: a Draft
   diff touching only `a/src/lib.rs` brings `b`'s and `c`'s package files
   into scope; `d` stays out; a `Draft` finding for `a`'s changed owner may
   name `b`'s integration test as related evidence. Expanding from `c`
   (which nothing depends on) adds nothing.
2. The same workspace without `b`'s dependency edge: `b` stays out of scope.
3. A workspace whose manifest inventory cannot be parsed fully: the graph is
   `limited`, connected edges still participate, and the disclosure names the
   partial inventory.
   An unparsable `Cargo.toml` stays a limitation unless it provably cannot be
   part of the graph: no path-dependency, `[patch]` or `[replace]` target
   spells its directory (as written, with `\\` read as `/`, or resolved
   through a symlink), no parsed manifest sits beneath it, and at least one
   ancestor `[workspace]` exists, every ancestor enumerates `members` with
   syntax the matcher models (literal segments and `*`), and none selects it.
   A deliberately invalid test fixture outside every member therefore does not
   limit the graph; unsupported member syntax keeps the limitation.
4. A directory with no `Cargo.toml` at all: the graph is `unavailable`, the
   expansion did not run, and the disclosure says the scope stays the changed
   packages.
5. Crate `t` declares `[lib] path = "lib/core.rs"` and crate `u` path-depends
   on `t`: a Draft diff touching only `t/lib/core.rs` (no heuristic package
   root) attributes the file to `t`, brings `u`'s package files into scope,
   and may name `u`'s integration test as related evidence; a custom target
   inside a nested package attributes to that nested package, not `t`.
6. A diff deletes dependency directory `a` while `b` still declares
   `a = { path = "../a" }`: the edge is `TargetMissing` and disconnected,
   and the declared-target index still brings `b`'s package files into
   scope.

## Test Mapping

- `crates/ripr/tests/subdirectory_root_guidance.rs::single_crate_subdirectory_is_sent_to_the_package_root`
- `crates/ripr/src/analysis/workspace/enclosing_package/tests.rs::a_javascript_workspace_below_the_package_is_the_root_named`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_shared_tail_visits_each_edge_at_most_twice`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_matches_per_seed_walks_on_all_three_node_graphs`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_preserves_overlapping_seeds_and_cycle_roots`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_reaches_dependents_of_changed_packages_only`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_adds_nothing_for_unmapped_or_empty_changed_roots`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_discloses_limited_and_unavailable_graph_states`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_attributes_custom_target_files_via_the_manifest_inventory`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::expansion_reaches_declared_dependents_when_the_dependency_target_is_missing`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::package_root_and_manifest_identities_round_trip`
- `crates/ripr/src/analysis/workspace/path_dependencies/tests.rs::scope_limitation_is_typed_for_limited_and_unavailable_only`
- `crates/ripr/tests/broken_manifest_limitation.rs::broken_manifest_is_a_limitation_not_a_complete_analysis`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_outside_every_member_pattern_is_not_a_limitation`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_that_may_be_in_the_graph_stays_a_limitation`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_stays_a_limitation_when_any_boundary_is_unproven`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_reached_through_a_symlink_or_backslash_spelling_stays_a_limitation`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_without_any_ancestor_workspace_stays_a_limitation`
- `crates/ripr/src/analysis/seam_cache/path_dependencies/tests.rs::unparsed_manifest_is_kept_when_member_syntax_is_not_modeled`
- `crates/ripr/tests/broken_manifest_limitation.rs::missing_manifest_is_a_limitation_with_unavailable_reason`
- `crates/ripr/tests/broken_manifest_limitation.rs::parsed_single_package_manifest_adds_no_limitation`
- `crates/ripr/tests/broken_manifest_limitation.rs::hostile_manifest_bytes_still_yield_a_bounded_limitation`
- `crates/ripr/tests/broken_manifest_limitation.rs::human_report_does_not_read_as_plain_complete`
- `crates/ripr/tests/broken_manifest_limitation.rs::unfollowed_workspace_redirect_is_limited_without_a_parse_claim`
- `crates/ripr/tests/broken_manifest_limitation.rs::instant_mode_adds_no_path_dependency_limitation`
- `crates/ripr/tests/broken_manifest_limitation.rs::inlining_the_inherited_dependency_clears_the_redirect_limitation`
- `crates/ripr/tests/broken_manifest_limitation.rs::non_utf8_manifest_path_is_limited_with_a_utf8_path_next_step`
- `crates/ripr/tests/no_rust_diff_reads_no_rust.rs::docs_only_diff_does_not_scan_workspace_rust_in_interactive_modes`
- `crates/ripr/tests/no_rust_diff_reads_no_rust.rs::docs_only_diff_does_not_scan_workspace_rust_in_ready_mode`
- `crates/ripr/tests/no_rust_diff_reads_no_rust.rs::rust_diff_does_reach_the_sentinel_in_draft_mode`
- `crates/ripr/tests/no_rust_diff_reads_no_rust.rs::rust_diff_does_reach_the_sentinel_in_ready_mode`
- `crates/ripr/src/analysis/workspace/select/tests.rs::ready_without_changed_rust_indexes_nothing`
- `crates/ripr/src/analysis/workspace/select/tests.rs::deep_without_changed_rust_still_indexes_workspace`
- `crates/ripr/src/analysis/workspace/select/tests.rs::dependent_packages_narrow_selection_without_heuristic_changed_roots`
- `crates/ripr/src/analysis/workspace/select/tests.rs::dependent_packages_enter_draft_and_fast_selection`
- `crates/ripr/src/analysis/workspace/select/tests.rs::empty_dependent_roots_reproduce_the_unchanged_selection`
- `crates/ripr/src/analysis/workspace/select/tests.rs::dependent_roots_do_not_change_non_narrowing_selections`
- `crates/ripr/src/analysis/language/rust/tests.rs::draft_diff_scope_reaches_path_dependent_tests_through_the_dependency_edge`
- `crates/ripr/src/analysis/language/rust/tests.rs::draft_diff_scope_stays_narrow_without_the_path_dependency_edge`
- `crates/ripr/src/analysis/language/rust/tests.rs::instant_mode_does_not_expand_scope_through_path_dependencies`
- `crates/ripr/src/analysis/language/rust/tests.rs::draft_diff_scope_expands_custom_target_files_to_their_path_dependents`
- `crates/ripr/src/analysis/language/rust/tests.rs::auto_narrows_at_the_threshold_and_refuses_at_the_guard`
- `crates/ripr/src/analysis/language/rust/tests.rs::auto_refuses_a_core_over_the_guard_before_building_it`
- `crates/ripr/src/analysis/language/rust/tests.rs::diff_narrow_index_files_never_exceeds_the_hard_limit`

## Implementation Mapping

- `crates/ripr/src/analysis/workspace/enclosing_package.rs` —
  `enclosing_cargo_package`, the one owner of the enclosed-root verdict
- `crates/ripr/src/analysis/workspace/project_root.rs` —
  `resolve_project_root`, the implicit-root rule that verdict names
- `crates/ripr/src/analysis/seam_cache.rs` —
  `workspace_manifest_dir_prefixes` (path-only manifest inventory sharing
  the provenance scan's skip list)
- `crates/ripr/src/analysis/workspace/path_dependencies.rs` —
  `reverse_dependent_scope_expansion`, `expansion_from_provenance`,
  `PathDependencyScopeExpansion` (`scope_disclosure`, `scope_limitation`), package-root/manifest identity mapping
- `crates/ripr/src/analysis/workspace/select.rs` —
  `select_rust_files_for_mode_with_dependent_packages`
- `crates/ripr/src/analysis/language/rust/mod.rs` — Draft/Fast gating,
  unattributed-file collection, disclosure emission, selection wiring

## Metrics

- unit_test_pass_rate
- golden_fixture_pass_rate
