# RIPR-SPEC-0300: A wrapped function signature seeds one probe, not one per physical line

Status: proposed

Owner: product / analysis

Created: 2026-10-21

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #8999 (round two: one probe per physical signature line)
- #17431 (a new function's bound lines blocked the agent loop)

Linked PRs:

- #9133

Support-tier impact:

- No tier change. This is probe-seeding hygiene: no new class, oracle kind,
  relation reason or limitation kind.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `.ripr/traceability.toml`.
- No schema version bump. No new wire shape.

## Problem

A function header wrapped over several physical lines (parameters, return
type, `where`, opening brace) produced one `static_unknown` probe per line, for
example 47 probes for one new function. A signature has no runtime behavior of
its own, so the per-line probes only repeated the body findings or split one
declaration change into several.

## Behavior

The signature extent is the physical lines from the `fn` line through the
single line whose masked text ends in the body-opening `{`. It is claimed only
when unambiguous: a body-less declaration (`;`), a one-line body, or a header
with any other `{` yields no extent and every line keeps its own probe.
Comment and string text is masked before this reading.

1. New function: when the `fn` line is an added line, no removed line lies in
   the function or declares the same name, and an added body line exists, the
   signature lines seed no probe.
2. Changed signature: when several added lines of one signature change, the
   first emitted probe stays on the first changed line (its id and span are
   unchanged); later added lines of that signature seed none, and their new
   text and old counterpart are appended (space-separated) to the retained
   probe's `after` and `before` so no edited parameter loses its evidence.
   Grouping reads a probe actually emitted for an earlier line, never an
   assumed one.
3. Any header line that touches a type bound (`where`, a bound predicate,
   `<T: Clone>`, `impl Trait`), even when it shares the line with parameters
   or the body opener, is exempt from both rules and keeps its own probe. An
   unparseable file treats every line as bound (no grouping).
   Exception (#17431): when base source parses cleanly and holds no function
   of that name, while the current file holds exactly one, the function is
   new. Its bound lines are not a changed bound and seed no probe under rule
   1, so a new generic function can reach `verify=complete` once its body is
   observed. A function that exists at base, an ambiguous name or an
   unreadable base side keeps every bound probe.
4. A parameter inserted into an existing wrapped signature (the `fn` line is
   not added) is a changed signature and keeps its probe.
5. Signature-only edit (#21212): when a function's header, read from clean
   parses of base and current source, differs from base only in visibility,
   lifetimes (parameters, arguments and `+ 'a` bounds) or a trailing comma,
   its header lines seed no probe, and neither does the lone removed base
   `fn` line of that function. Lifetimes are erased before code runs, so no
   running test can tell the two headers apart. Visibility can change which
   item a glob import in another module sees (a private `fn drop` leaves the
   prelude's `drop` in place for `use super::a::*;`), so a header whose
   visibility changed is set aside only when the function sits in no inline
   module of its file and no other indexed file spells its name (#21375
   review). A changed type bound, `where` clause, parameter, type,
   `async`/`const`/`unsafe`/`extern`, or an ambiguous or unreadable side
   keeps every probe: a changed bound can pick another trait's method for the
   same call.
6. Declaration-only items (#21212): an added line that lies wholly in a trait
   method declared without a body, a trait with no items, or a trait `impl`
   with no items whose trait is `Send`, `Sync`, `Unpin`, `Copy`, `Eq`,
   `UnwindSafe` or `RefUnwindSafe` (and no same-named trait with items is
   declared in the file), a negative impl, or an impl of an item-less trait
   declared in the same file, seeds no probe. A default method, an associated
   constant or type, an `impl` with any item (`Drop`, `Deref` and its
   `Target`), an empty `impl` of any other trait (its default methods become
   callable), a generic trait path, a line that also holds other code, and an
   unclean parse keep their probes.

## Required Evidence

- New wrapped function: no probe on parameter, return, brace or bound lines;
  the body probes remain.
- Bound lines added to a function that exists at base keep their probes.
- Two changed parameter lines: one probe, on the first.
- Changed signature line plus changed body line: both probes remain.
- Inserted parameter, dropped carrier line, one-line body, trait declaration,
  braces in the header and trailing comments fail closed as above.

## Non-Goals

- Grouping removed-only signature lines.
- Changing type-bound declaration probes.

## Acceptance Examples

1. A new `pub fn price(\n amount: u64,\n years: u32,\n) -> u64\nwhere\n u64: Copy,\n{ ... }`
   with an added body: no probe on the parameter, return-type, brace,
   `where` or bound lines; the body keeps its probes (#17431).
2. An existing wrapped signature with two parameter types changed: one probe,
   on the first changed line.
3. An existing wrapped signature with one parameter line inserted: that line
   keeps its probe.
4. `pub fn f(a: u8) -> u8 { a + 1 }` keeps its per-line probes (no claimed
   extent). A trait `fn f(\n a: u8,\n) -> u8;` claims no extent either; since
   #21212 its lines are a declaration without a body and seed none (rule 6).
5. `fn helper(n: u32)` becoming `pub(crate) fn helper(n: u32)` when no other
   file spells `helper`, or
   `fn first(x: &str) -> &str` becoming `fn first<'a>(x: &'a str) -> &'a str`,
   with an unchanged body: no finding. `<T: Display>` becoming
   `<T: Display + Clone>` keeps its finding, and so does the visibility edit
   when another file (`use super::*; helper(n)`) spells the name.
6. Added `fn name(&self) -> &'static str;` in a trait, `pub trait Tag {}` and
   `unsafe impl Send for X {}`: no finding. An added default method body,
   `impl Deref for X { type Target = u32; ... }` and `impl Named for X {}`
   for a trait with a default method keep theirs.

## Test Mapping

- `crates/ripr/src/analysis/probes/diff/tests.rs` tests:
  `probes_for_file_skips_wrapped_signature_and_bound_lines_of_new_function`,
  `probes_for_file_keeps_bound_added_to_existing_wrapped_function`,
  `probes_for_file_keeps_bound_sharing_a_header_line_only_in_existing_function`,
  `probes_for_file_groups_changed_wrapped_signature_lines_into_one_probe`,
  `probes_for_file_keeps_body_probe_beside_changed_wrapped_signature`,
  `probes_for_file_keeps_parameter_inserted_into_existing_wrapped_signature`,
  `probes_for_file_keeps_probe_when_earlier_signature_line_emitted_none`,
  `signature_open_line_fails_closed_on_ambiguous_headers`.
- `crates/ripr/src/analysis/probes/function_header/tests.rs`:
  `a_header_changed_only_in_visibility_or_lifetimes_is_signature_only`,
  `bounds_types_qualifiers_and_parameters_are_not_signature_only` (#21212).
- `crates/ripr/src/analysis/probes/declaration_only/tests.rs` (#21212).
- `crates/ripr/tests/declaration_only_lines.rs`:
  `declaration_only_lines_and_signature_only_headers_have_no_finding`,
  `default_methods_constants_dispatch_impls_and_bounds_keep_their_finding`.
- `crates/ripr/src/analysis/probes/where_bound_boundary_tests.rs`:
  `new_function_diff_seeds_no_bound_and_keeps_body_executable`,
  `bound_added_to_existing_function_stays_unknown`.

## Implementation Mapping

- `crates/ripr/src/analysis/probes/diff.rs`: `signature_open_line`,
  `opens_new_function_with_added_body`, `continues_changed_signature`,
  `is_signature_type_bound`.
- `crates/ripr/src/analysis/probes/function_header.rs`: whether a function
  exists at base, and whether a removed `fn` line is a moved header (#17366,
  #17431, #17432).
- `crates/ripr/src/analysis/probes/function_header.rs`: `behavior_tokens`
  and the signature-only header sets (#21212, rule 5).
- `crates/ripr/src/analysis/probes/declaration_only.rs`:
  `DeclarationOnlyLines` (#21212, rule 6).
- `crates/ripr/src/analysis/probes/diff.rs`: removed-side suppression when an
  extracted tail expression's literals appear in a new-helper call (#17432).

## Metrics

- `unit_test_pass_rate`: the tests above are required Rust tests.
