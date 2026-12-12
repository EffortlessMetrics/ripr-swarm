# RIPR-SPEC-0201: Python same-class transitive-reach limitation

Status: proposed

Owner: product / swarm

Created: 2026-09-29

Linked issues:

- [#4765](https://github.com/EffortlessMetrics/ripr-swarm/issues/4765) —
  method owners reached only through other methods are a silent `no_static_path`.
- [#18171](https://github.com/EffortlessMetrics/ripr-swarm/issues/18171) —
  a function used as a value (dispatch dict, `functools.partial`, callback) by a
  reached function is a silent `no_static_path`.

Linked PRs:

- None yet

Support-tier impact:

- No tier change. This spec adds an additive `static_limit_kind` value,
  `python_transitive_reach_unresolved`, on Python `no_static_path` findings
  where a test constructs or calls into the owner's class and a bounded
  same-class `self.` / `cls.` walk (depth ≤ 5) may reach the changed method.
  Classification stays `no_static_path` (fail-closed); no promotion to
  `weakly_exposed` or higher, and the witness is not a `related_tests` entry.
- No `schema_version` bump is required.
- Claim boundaries remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`.
- Register `PythonTransitiveReachUnresolved` in `crates/ripr-contract/src/domain/language.rs`.
- No new crates, binaries, dependencies, parsers, runtime executors, or LSP
  servers introduced.

## Problem

A changed line inside a Python class method that tests reach only through the
object's public surface (another method, a protocol method such as
`__rich_console__`, or construction plus an internal `self.` path) is reported
`no_static_path` with 0 related tests and no limitation. The Rust adapter names
the analogous situation (`rust_transitive_reach_unresolved`, SPEC-0114). Python
says nothing, so the finding reads as "no test reaches this".

Relating those tests as `helper_owner_call` is a later slice and depends on
[#4568](https://github.com/EffortlessMetrics/ripr-swarm/issues/4568)
(function-to-helper / cross-module façade). This spec names the limitation only.

## Behavior

### Trigger condition

After the Python classifier returns `ExposureClass::NoStaticPath` with empty
`related_tests` and no existing `static_limit_kind`:

1. The owner is a class `Method` or `ClassMethod`.
2. Another method on the same class has a bounded same-class path to the owner
   through `self.` / `cls.` calls, bound-method aliases (`fn = self.x` then
   `fn(`), or calls on a top-level local bound to the receiver's class
   (`cls = type(self)` or `cls = self.__class__`, then `cls.x(`; #17472),
   depth 1..=5. A local bound to the class of any other value is not an edge.
3. A test import-provenances that class from the owner's module (full dotted
   module path, not a coincidental file stem) and either:
   - constructs it (`Class(` / alias / `module.Class(`), or
   - calls a class method that itself BFS-reaches the owner.

   The class names are the import-provenanced ones above plus those the
   direct-reach rule accepts, such as a submodule receiver (`from pkg import
   parser`, then `parser.Parser(`). A construction in a setup hook the test's
   framework runs counts as one in the test body: an attribute that the hook
   binds once to a construction of the class (`self.parser = Parser()` in a
   unittest `setUp`, the receivers of #9417) and that the test body does not
   rebind, whether or not the test then uses the attribute; a call of a
   class method on that attribute path is an entry call too (#18160). As in
   the body, the witness names the smallest entry name. pytest never runs
   `setUp` on a plain class, so it constructs nothing there.

Nested functions, lambdas, `@staticmethod` bodies, `getattr`, `super()`, and
non-receiver attributes are not edges. A same-named class imported from another
module does not fire. A cross-module function façade that never constructs the
owner class does not fire.

### When found

Set `Finding.static_limit_kind = Some(StaticLimitKind::PythonTransitiveReachUnresolved)`.
Push `StopReason::TransitiveReachUnresolved`.
Push an honest "may" limitation message, a witness pointer, and the four
structured evidence prefixes (`limitation_last_established_edge`,
`limitation_first_unresolved_edge`, `limitation_analyzer_route`,
`limitation_non_claim`).

Replace any "ripr found no Python test that references" missing line so the finding does not
claim that no tests exist.

The classification **stays `no_static_path`**. The witness is **not** added to
`related_tests`. This is a named limitation, not a reach or coverage claim.

### Value-reference trigger (#18171)

The same limitation also attaches when the owner is a unique top-level function
of its file (not rebound at module level) and a function or method of the same
file lets the owner's name escape as a value, not as a call callee. The
escaping positions are: a call argument or keyword value (`partial(fn, 1)`,
`register(fn)`); an element of a dict (value), list, tuple or set literal or
a comprehension element; a `return`, `yield` or `lambda` body value, also
through a conditional or `or`/`and`; the subscripted base of a read or the base
of `.get`/`.items`/`.values` (a module-level table such as
`CONVERTERS = {"pct": percentage}` that the function loads); and the right-hand
side of `alias = name` when the scope then calls `alias` or lets it escape (read
without order, so it over-approximates). A comparison or `is` operand, an
attribute base (`name.__name__`), an arithmetic operand, an unused assignment
and a name bound by a `lambda` or comprehension parameter inside it are not
escapes.
The referrer must be reached by a test: the test relates to the referrer
directly, reaches it through the weak caller relation (`helper_owner_call`), or
the referrer is a method that satisfies the same-class trigger above.

The reference is read from the parse of the referrer's own scope: a comment, a
string, an attribute (`obj.percentage`), a parameter, a name the referrer binds
and a nested definition's block are not references. A direct call of the owner
is not a value reference (it is the weak `helper_owner_call` relation, #4568).
The evidence uses analyzer route `analysis/python-value-reference-reach`, names
the referrer as the first unresolved edge, and the missing line says a test may
reach a function that holds the owner as a value. Classification stays
`no_static_path`, `related_tests` stays empty and no credit is given: the
callable that runs the owner is not traced, and nothing shows the test's
assertion observes the owner's result.

### When not found

Leave the finding exactly as the direct-call classifier produced it.

## Required Evidence

- Positive fixture: `fixtures/python_transitive_reach_positive/` — limitation fires.
- Negative fixture: `fixtures/python_transitive_reach_negative/` — limitation does not fire
  for a same-named other-module class.
- Unit tests in `crates/ripr/src/analysis/language/python/transitive_reach.rs`
  covering construction, alias/module import, bound-method alias, classmethod
  `cls.` edges, import-without-construct, other-module class, missing self-path,
  getattr/foreign receiver, nested function, lambda, depth 5 vs 6, direct
  `.owner(` remaining related, and a `requests.post`-style façade staying silent.

## Non-Goals

- Relating the witnessing test at medium confidence (`helper_owner_call`).
- Tracing dunder protocol dispatch (`console.print(table)` → `__rich_console__`)
  except insofar as constructing the class plus an internal `self.` path is
  enough to *name* the limitation. The one exception is a syntactically
  exercised protocol dunder of the helper's own class (example 7, #13776),
  which stays `static_unknown` and earns no relation or credit.
- Function-to-helper and cross-module façade reach (#4568).
- Promoting classification, emitting a repair packet, or claiming coverage.

## Acceptance Examples

The limitation applies only where no credit already relates a test. A chain of
one-`return` callables that a test pins exactly is evaluated instead
(RIPR-SPEC-0028, #9226), so examples 1, 5 and 6 credit `exposed` when every hop
is in that model and the pinned assertion flips with the edit. Otherwise they
read as written below.

1. `table = Table()` and `render` → `_get_padding_width` via `self.`: `no_static_path` + `python_transitive_reach_unresolved`.
2. `from other.models import Table; Table()`: silent `no_static_path`.
3. `from src.table import Table` with no construct/call: silent `no_static_path`.
4. `table._get_padding_width(` in the test: related test; this limitation does not attach.
5. `requests.post(...)` without constructing `PreparedRequest`: silent `no_static_path` (#4568).
6. six-hop `self.` chain: silent `no_static_path`.
6a. `self.parser = Parser()` in a unittest `setUp` (or `from pkg import
    parser`, then `parser.Parser()`) and `self.parser.parse(...)` in the test,
    with `parse` → `_do_parse` → `_parse` via `self.`: `no_static_path` +
    `python_transitive_reach_unresolved` (jmespath, #18160). The same hook on
    a plain pytest class, a same-named class from another module, or an
    attribute the test body rebinds stays silent.
7. A non-dunder helper that only a same-class dunder reaches through `self.`
   (`Cache.getsizeof` via `Cache.__setitem__`, `LFUCache.__touch` via
   `LFUCache.__getitem__`; #13776) and a test that references the class through
   an import of the owner's module and uses the protocol syntax of one of those
   dunders somewhere in its body (`cache[key] = value`, `len(cache)`, `with
   cache:`, `a == b`, ...). The syntax is not tied to an instance of the
   owner's class (a dict subscript in the same test counts); that is accepted
   because the reading only withdraws the confident claim and grants nothing:
   the finding reads `static_unknown` with `dynamic_dispatch` (or
   `weakly_exposed` when the explicit dunder call relates the test), never
   `exposed`, and no oracle credit. A test that only constructs the class (as
   in examples 1 and 2), imports a same-named class from another module, or
   exercises no protocol of a reaching dunder stays `no_static_path`; a dunder
   with no syntactic protocol (`__rich_console__`, `__repr__`, `__call__`)
   never satisfies the rule, constructor and finalizer dunders (`__init__`,
   `__new__`, `__post_init__`, `__init_subclass__`, `__del__`) never start the
   reach, so a helper called only from `__init__` keeps its earlier reading,
   and dunders never reach another class's helper (name mangling keys the
   helper to its own class).
8. Whenever the implicit-dunder `dynamic_dispatch` limit attaches (a dunder
   owner, or a helper reached from one as in example 7) and no test relates,
   the reach stage reads `unknown`, not `no`, and its summary says the owner
   may be reached through dunder syntax and that test reach is not
   established; it never names "0 related" tests beside a limit that
   withholds that claim (#15339). An untested owner with no such limit keeps
   reach `no` with "0 related". The class stays `static_unknown`, and the
   stage never reads `yes` from this rule.

## Test Mapping

- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::partial_argument_of_a_reached_function_names_limitation`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::dispatch_table_read_by_a_reached_function_names_limitation`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::value_reference_in_an_unreached_function_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::table_no_reached_function_reads_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::local_binding_or_parameter_shadowing_the_name_stays_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::attribute_comment_and_string_mentions_stay_silent`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::a_direct_call_is_not_a_value_reference`
- `crates/ripr/src/analysis/language/python/transitive_reach/tests.rs::same_named_function_in_another_module_is_not_the_owner`

- `crates/ripr/src/analysis/language/python/transitive_reach.rs`
- `crates/ripr/src/analysis/language/python/dunder_helper_reach_tests.rs`
- `crates/ripr/src/analysis/language/python/tests.rs::unbound_dunder_reach_stage_is_unknown_while_ordinary_untested_owner_stays_no`
- `fixtures/python_dunder_truthiness_foreign_import/`
- `crates/ripr-contract/src/domain/language.rs::tests::static_limit_kind_wire_strings_are_stable`
- `fixtures/python_transitive_reach_positive/`
- `fixtures/python_transitive_reach_negative/`

## Implementation Mapping

| Component | Location |
|---|---|
| `StaticLimitKind::PythonTransitiveReachUnresolved` | `crates/ripr-contract/src/domain/language.rs` |
| Same-class callee facts | `crates/ripr/src/analysis/language/python/same_class_callees.rs` |
| BFS + post-classify attach | `crates/ripr/src/analysis/language/python/transitive_reach.rs` |
| Classifier wiring | `crates/ripr/src/analysis/language/python/classify.rs` |
| Stop-reason map | `crates/ripr/src/analysis/language/python.rs` |

## Metrics

- Gate: 0 golden drift on existing fixtures; both new transitive-reach fixtures passing.
- Behavioral repro: positive fixture shows `static_limit_kind: "python_transitive_reach_unresolved"`,
  classification stays `no_static_path`, `related_tests` empty. Negative fixture shows
  bare `no_static_path` with no `static_limit_kind`.
- Unit tests in `crates/ripr/src/analysis/language/python/transitive_reach.rs` cover
  construction, alias/module import, bound-method alias, classmethod, import-without-use,
  other-module class, missing self-path, getattr/foreign receiver, nested function, lambda,
  depth 5 vs 6, direct owner call, and a cross-module façade staying silent.

## Follow-up Boundary

Relating method-to-method tests as `helper_owner_call` remains owned by #4568
and is not part of this named-limitation slice.
