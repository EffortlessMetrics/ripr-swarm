# RIPR-SPEC-0224: Examined-test miss evidence

This spec is the one language-neutral contract for `RelatedTest.miss` and its
rendered `why` (#5566, parent #5445). The sections below that name Rust,
Python, TypeScript or Perl describe each adapter's slice of it.

Status: proposed

Owner: analysis

Created: 2026-10-04

Linked issues:

- #5344 (finding says "Related tests were found" while listing none)
- #5329 (finding reports `reach: yes` with `related_tests_total: 0`)
- #5356 (`ripr explain` repeats the human-full block)
- #5508 (`observation_unconfirmed` read as an established miss)
- #5498 (Perl findings list tests without a reason)
- #5566 (promote to a language-neutral related-test miss contract)
- #5445 (Python, TypeScript and Perl related tests without a reason)
- #6889 (TypeScript residual no-assertion admission forms)

Support-tier impact:

- None. No language support claim changes; the contract discloses facts a
  producer already computes and promotes no adapter tier.
  [docs/status/SUPPORT_TIERS.md](../status/SUPPORT_TIERS.md)

Policy impact:

- The controlled output enum `related_test_miss` is registered in
  `policy/output_contracts.txt` and `docs/OUTPUT_SCHEMA.md` by the Rust slice.
  This revision adds no policy entry and changes no gate, badge or report file.

## Problem

A gap finding named at most the tests whose assertions matched the change. A
related test whose assertions all failed to match was dropped, so the finding
could say "Related tests were found" and `reach: yes` while listing no test
(16 findings across 4 of 12 shared-corpus repos, #5344). Where tests were
listed, the finding did not say why each one fails to catch the change, so a
developer who disagreed had to re-derive the analysis.

## Language-neutral contract

`miss` explains one related-test row. It is evidence, not a verdict, and a
renderer never decides it.

### Producer and renderer responsibility

A language producer owns, per test row: which test is related; relation
certainty and provenance; assertion admission state; the assertion judged for
the changed behavior family; row-local activation or boundary evidence;
row-local owner/sink observation state; row-owned discriminator support; and
the final typed miss, if one is established. Renderers, transports and policy
facades own none of these.

### Class gate

- `exposed`: no class-derived row miss. Row-level facts may still appear.
  They describe what one row's own assertion evidence shows, whatever the
  finding's class. On a Rust row these are `no_call_path`, `no_assertion`,
  `assertion_not_observing`, the refused assertion values (`assertion_inert`,
  `assertion_admission_unproven`) and an `observation_unconfirmed` recorded
  while matching that row's own assertion, or on a reach-only row with no
  matched assertion. For example,
  `fixtures/asserting_same_file_test_positive_control` is `exposed` through
  `wrapper_reads_back` while `wrapper_is_send` reads `no_call_path`, and in
  `fixtures/rust_return_value_inline_tail_if_arm_crate_qualified` the row for
  the other arm's assertion reads `observation_unconfirmed`.
  `weak_assertion`, `missing_input` and `missing_exact_assertion` are
  class-derived and never appear on an `exposed` finding.
- Known oddity: a row-level value can sit on the row that earned an `exposed`
  verdict. In `fixtures/returned_comparison_panic_guard` the panic guard in
  `boundary` is the discriminating check, and in
  `fixtures/rust_expect_text_edit_pinned_by_should_panic` the
  `#[should_panic]` test is the one that tells the two texts apart; both rows
  read `no_assertion`, because neither check is an assertion macro.
- `static_unknown` and every other explicitly unknown, blocked or partial
  state: no class-derived miss is assigned from that class. A finding withheld
  to `static_unknown` after its rows were marked can keep or restore those
  misses (`fixtures/rust_indirect_owner_item_scope`), and Python marks a
  caller-reach row `observation_unconfirmed` on a `static_unknown` finding.
- A concrete gap class may carry a miss only on a row for which the producer
  established it. A row inside a concrete gap stays `miss: null` when its own
  evidence is unresolved.
- A producer never changes the finding class to obtain a more satisfying
  explanation. Language deviations follow the existing classification
  taxonomy; no cross-language class exists for this feature.

### Explanation is non-decisional

`miss` and `why` cannot determine gate, actionability or fix-site eligibility
(#5563). A row's decision or evidence role is a separate producer-owned fact,
so changing only the explanation changes no decision field.

### Row-owned support

- `missing_input` requires a typed predicate-activation or boundary fact that
  applies to the same row.
- `missing_exact_assertion` requires a typed changed-observable or
  discriminator fact that applies to the same row.
- A finding-wide fact is never attached to one test by renderer convention. A
  row without its own support falls back to `observation_unconfirmed` or no
  miss; it never borrows another row's fact (#5564).
- The support is one typed, bounded record, `RelatedTest::miss_support`
  (`RelatedTestMissSupport`: the `value` the row misses and an optional
  `flow_sink`). It is semantic data, not prose, and is selected by the
  producer before the row is projected. It is evidence only: it joins no
  class, confidence, ranking, window, actionability, fix-site or identity
  decision. The `miss` wire token is unchanged; the field is additive,
  optional and skipped when absent, so artifacts that predate it read as no
  support.
- `output::related_test_miss` renders `no_call_path` as "no established call
  path to the changed code" (keeping the `; linked by <link> only` suffix),
  because a producer may retain an owner-name or co-location candidate whose
  symbol identity is unresolved; it is an unestablished-path claim, never proof
  that no call text exists. `assertion_not_credited` renders one
  language-neutral sentence that names no macro or language construct;
  language-specific detail belongs in producer evidence (#5493).
- `output::related_test_miss` renders `missing_input` and
  `missing_exact_assertion` detail from the stored `miss`, the finding's typed
  `ProbeFamily` and the row's own `miss_support`, and never reads the
  finding-wide `missing_discriminators`. `missing_input` reads `enters` for a
  side-effect or call-deletion guard, `reaches` for a predicate or returned
  comparison boundary, and `selects arm` for a match arm; any other family, or
  absent support, renders the generic sentence with no guessed value. Wording
  never depends on ` == ` in the value. Absence of support is a real state.
- A producer that proves one finding-wide fact applies to every row it assigns
  the miss to may attach that same support to each of them explicitly (Rust).
  Perl v1 has no row-owned discriminator fact, so it attaches none. The
  finding-level "To change the verdict" summary still reads the finding-wide
  list and is labelled as finding-level evidence.

### Assertion admission

Three states stay distinct: a recognized assertion; established absence of any assertion-like
construct after complete extraction; and an assertion-like, refused, custom or
dynamic form whose admission is unresolved. An empty recognized-assertion
vector is not by itself `no_assertion`. `assertion_not_credited` is not a
bucket for unsupported syntax; only a typed established refusal (#5446) may use it. Rust splits
every such row into `assertion_inert` or `assertion_admission_unproven` from its typed
refusal (#5446), so the unsplit value is not left on a Rust refused row.
An `assertion_inert` row whose every refusal names the same conditional
construct carries that construct as its `miss_support` value (`a \`for\` loop,
which may run zero times`), and `output::related_test_miss` renders "this
test's assertion is inside <construct>" (#15337). Refusals that disagree, or
that name no construct, leave the support absent and the generic sentence in
place. The support stays evidence only.

### Minimum evidence per miss

| miss | Minimum evidence |
| --- | --- |
| `no_call_path` | no established path to the changed owner under the producer's relation model |
| `no_assertion` | path established, extraction complete, no executable assertion-like construct |
| `assertion_not_observing` | affirmative evidence the admitted assertion observes another owner, value or sink |
| `assertion_not_credited` | a typed established refusal; the Rust adapter reports it as `assertion_inert` or `assertion_admission_unproven` (#5446) |
| `weak_assertion` | an admitted, family-relevant oracle at a weak or smoke tier, below the producer's strong or exact threshold |
| `missing_input` | a row-owned predicate-activation or boundary omission |
| `missing_exact_assertion` | a row-owned observed-surface or exact-discriminator omission |
| `observation_unconfirmed` | a path/assertion relationship exists but observation can be neither proved nor refuted |

The typed `ProbeFamily` is authoritative for behavior-family prose; source
text such as ` == ` never decides whether a fact is a boundary, return value,
field, error variant, effect, call deletion or match arm.

In the Rust slice-table boundary fixture (#14808), the assertion-free direct
caller carries `no_assertion`. Its neighbor, linked only by file proximity,
carries `no_call_path`. Known implicit dispatch also establishes row reach.

### Adapter capability table

This table documents which propositions each adapter may emit today. It is
normative documentation, not a second capability registry; once #5531 lands it
is validated against or derived from that registry (which has no `miss` field yet;
adding one is a follow-up). An adapter that reports an
unsupported state as unknown and fabricates no reason conforms.

| miss | Rust | Python | TypeScript | Perl v1 |
| --- | --- | --- | --- | --- |
| `no_call_path` | yes | yes (closed-body reach fact on a function owner, name-only rows; residual limits below) | no (absence unprovable from one file) | no |
| `no_assertion` | yes | yes (extraction-complete admission, fail-closed; residual limits below) | no (admission blind spots) | no |
| `assertion_not_observing` | yes | no (known limit: affirmatively-other rows carry no reason) | yes (affirmative other-sink only, #5528) | no (#3223) |
| `assertion_not_credited` | yes, split into `assertion_inert` and `assertion_admission_unproven` (#5446) | no (no typed refusal) | no (no typed refusal) | no |
| `weak_assertion` | yes | yes (weak and smoke only) | yes (weak and smoke only) | no |
| `missing_input` | yes | yes (predicate boundary, row-owned) | yes (row-owned `MissedBoundary` fact only, hedged "seen" wording, #10040) | no (#4061, perl-lsp-swarm#17237, #5562) |
| `missing_exact_assertion` | yes | no (no row-owned fact) | yes (literal message edit with unchanged built-in class) | no |
| `observation_unconfirmed` | yes | yes (strong assertion neither credited by its own row nor judged to be on another sink; a reach-only `helper_owner_call`, `cross_module_caller_call` or `route_helper_call` row showing its caller-side assertion, #17855) | yes | yes |

Rust "yes" means the reason is emitted; it does not claim conformance with every
law above (see Current Rust conformance gaps).

A Python row whose test calls the owner but asserts only another behavior
family, such as a return value beside a changed `raise`, also carries
`observation_unconfirmed` (#20254). It shows the test's strongest assertion
and leaves `oracle_strength` at `unknown`: the assertion is not graded against
the change.

A weak Python finding must not contradict its rows (#22151). When its reason
would say that a strong assertion does not observe the changed owner's output,
but a strong row whose assertion stands in the test itself carries
`observation_unconfirmed`, the finding's `missing` line
says that ripr cannot tell, names the first such test with its location, and
asks the reader to break the line and run that test before adding an assertion.
The human `Why weak` line then says ripr could not tell. Where a finding without
a repair card would ask to add or strengthen a test by hand, it asks to check the
existing tests first, as for TypeScript (#20570), and the gap ledger uses the
same words; a more specific step stays. `Next step` does not change: it is what
to add when the test still passes. The same wording is used when the changed line
is an `if`, `elif` or `while` header and a strong row carries no reason, after any
row marked `observation_unconfirmed`: a branch can change anything the test reads
later, so ripr has not shown that the assertion misses it. A changed store or
return keeps the plain request. The agent format still counts the finding
under `unconfirmed_gaps=`, because some of these lines are real gaps.

A call such as `x.process(...)` relates a test to every class that has a
`process` method. For a changed method, related tests of equal rank are listed
with those whose file or fixture names the class or its module first. When no
related test does but another test file imports the class, the `missing` line
says that the related tests may run another class, and names that file as the one
to run instead of a test of another class (#22984). When ripr finds none
that imports the class, it says that too, and asks for a test that calls the method on it. A test with a fixture ripr
did not read counts as naming the class. The rows and the class of the finding
stay.

TypeScript (#5495) maps only row-local merged evidence: the owner-path
disposition (#5523), assertion admission, the family-relevant assertion (#5525)
and per-row predicate activation (#5527). `weak_assertion` is a row whose own selected oracle is weak or smoke (a medium
snapshot or mock oracle keeps no miss). `observation_unconfirmed` covers a
mocked or spied owner call with an admitted assertion (an
unanchored or unresolved-alias call keeps no miss: its identity is unproved), a
strong assertion of another behavior family, and a strong row whose
changed-sink observation is unproven. `missing_input` (#10040) is emitted from
the row-owned `MissedBoundary` activation only: a direct, alias or imported
owner-call relation with a trusted import, the owner named exactly once in its
own module and only in test bodies in the test file, every owner reference a
plain call, closed body constants, and literal integer arguments that all miss
the pinned boundary. The renderer words a TypeScript or JavaScript row as "no
input this test passes was seen ...", naming the finding's boundary from the row's `miss_support` when the finding has one. Residuals that stay invisible: runner
config the test never names (`setupFiles`, `moduleNameMapper`, global setup)
and import-time effects of imported modules. Three reasons are withheld on
purpose: `no_call_path` (a single-file reading cannot prove a call path
absent: a heuristic-only row may reach the owner through an alias, callback or
table, and a shadow or unrelated-import rejection refutes only the apparent
call, not hooks, helpers or re-exports; a sound fact needs a reach mode of the
admission scan that treats production imports, barrel and `export *`
re-exports, side-effect imports, `jest.mock`/`vi.mock` factories, `it.each`
tables, dynamic `import()`/`require`, class and instance owners, hook bodies
and runner config as reaching), `assertion_not_observing` (only when row-local
changed-sink observation is `affirmatively_other_sink`, #5528; unresolved
observation stays `observation_unconfirmed`) and
`no_assertion` (the single-file admission scan cannot see project setup files
or runner plugins). Rows with unresolved admission, static-limited findings,
`exposed`, `static_unknown`
and Bun bridge findings keep `miss: null`.

"Pending" means the producer has not mapped that reason yet; the row-evidence
prerequisites for it are specified in this document. Perl's narrower coverage is
a capability difference, not a parity failure.

Python (#5491) writes a miss on a `weakly_exposed` finding without a static
limit, one row at a time, in `python/row_miss.rs`. The one other case is a
`static_unknown` finding with a `helper_owner_call` test: its caller-reach rows
that show an ungraded assertion carry `observation_unconfirmed` (#21313). The
reasons are:

- `weak_assertion`: the family-selected assertion is weak or smoke. A bare
  assertion calling the changed owner can distinguish a compound range
  predicate through the truthiness of its return. If the selected assertion
  remains smoke and the predicate contains multiple order comparisons, the
  row reports `observation_unconfirmed`. A medium assertion (a mock that may pin the changed call) keeps no miss.
- `missing_input`: a strong family-selected assertion on a predicate change
  whose own owner calls all bind, resolve both compared operands and place
  neither on the boundary. The row-owned part is the omission computed in
  `boundary.rs` from that row's own calls; the boundary quoted in the "why"
  text is the finding's changed-boundary fact, carried as the row's
  `miss_support` only because that row's omission proof holds against it. A
  sibling without the proof carries no support. A free-function call counts as an
  owner call only when the row's import resolves the name to the owner's
  module; a same-named function of another module is not one. An unresolved
  operand or an unreadable call is unknown, and another row's input never
  counts. The row must reach the owner only through direct calls: a helper,
  alias, `map`/`partial` reference, fixture, dynamic construct or any other
  callee the reader cannot vouch for keeps no miss, as does implicit setup RIPR can see, decided by existence and never by reading
  it: an autouse fixture, `pytestmark`, a setup or teardown hook, a test class
  with a base other than none, `object` or `unittest.TestCase` or with a
  decorator, a module-level call or attribute/subscript assignment, a
  test-module definition or rebinding of the owner's name, a decorated owner,
  or a `conftest.py` on the directory chain that declares any fixture or hook,
  has such top-level code, or could not be read. This reads visible evidence
  only. Known limits that stay invisible: an autouse fixture imported by name
  from another module, import side effects of a sidecar module, `from conftest
  import helper`, and plugins loaded by `-p`, ini/`addopts` or `sitecustomize`.
  The row guard is a closed-world allowlist: a callee read from a subscript
  or call result (a subscripted or called value that is then called), a test decorator other than an inert
  `pytest.mark.*` or skip mark, a `pytest_*` function in the test module, or a
  rebound import alias keeps no miss, as does a star import into the test module, an `assert*`/`check*`/`verify*` helper or any non-test method defined in the module when the test can run a definition of its own file (the file names one of its non-test functions outside every function body, or the test takes a parameter, carries a decorator other than `pytest.mark.parametrize`, or its source from `def` on spells a name the file binds, a dynamic lookup such as `getattr`, or any non-ASCII character; a helper no test can name reaches no test, #19567), or a relational change that reverses direction (`>` to `<`) instead of moving only inclusivity. A keyword argument binds an operand only when it names a declared parameter; one captured by `**kwargs` never stands for a body local of the same name. The changed line must be identical on both sides once the one relational operator is blanked (an `and` to `or` edit keeps no miss), and an equality change must be the whole condition. An owner that calls its own name, another project function, or a same-class callee keeps no miss (recursion can reach the boundary); the self-call read is textual and covers `name(`, `self.name(` and `module.name(`. So does an owner that makes any call in its body or a parameter default other than a method of a literal (`", ".join(..)`) or an inert builtin it neither binds nor takes as a parameter and hands no callable as `key=` or through a `**` spread (`sorted(xs, key=score)` counts; a lambda key's body is read like other code): any method call (`registry.retry(cls, qty)`, `type(cls).retry(..)`, `self.store.retry(..)`, `super().retry(..)`, `math.floor(..)`, `cls.max(..)`), a call of a parameter, local, subscript or call result, and any owner with a nested `def`, `class` or `match`. Such a call may run project code that calls the owner back with inputs no test names (#19501). The owner's own decorators, lambda parameter defaults and the dunder methods builtins and operators run on its arguments (`qty + other`, `len(items)`) are not read. A builtin counts as inert only while the test and its module do not rebind it (import alias, assignment, `def`, parameter), and a framework API name is trusted only on an established receiver: `self` in a `unittest.TestCase` class, or the real `pytest` import for `raises`/`warns`/`approx`; any other receiver is unknown. The arguments of a trusted call may only be literals, unshadowed builtins and builtin exceptions, plain locals (assigned once, on one balanced physical line, from such expressions, and otherwise used only as bare operands: never indexed, attributed, called, augmented, unpacked or stored through) and nested calls: a project callable passed by reference (`pytest.raises(E, probe)`, `sorted(x, key=probe)`, an attribute or an import-bound local) keeps no miss, as does a test that mentions or imports `builtins`. A test may call only the real `unittest.TestCase` assertion API and `pytest.raises`/`warns`/`approx` besides the owner. An instance method is never claimed,
  because its constructor (`__init__`, `__new__`, `__post_init__`) is unread;
  a classmethod or staticmethod called on its class can be. Decorators of an
  unnamed shape (`@registry['x']`) are another invisible limit. Compared parameters must be
  ones the owner body never rebinds; a relational change must keep the same
  operands; literals of mixed kind (`True` vs `1`) or with escapes are unknown,
  never unequal.
- `no_assertion`: a call-bearing row (a relation that credits an oracle, never a
  name- or location-only row) whose test is
  `extraction_complete_no_assertion` after the workspace passes. Parametrize is
  activation evidence, never an oracle, so a parametrized assertion-free test
  carries it with no oracle. The row keeps `miss: None` instead when the test
  has any skip / xfail / expected-failure control, when the finding is not a
  `weakly_exposed` gap or carries a static limit (a `request` or other
  unresolved fixture parameter is one), or when admission is anything but
  established absence. Admission is withheld for:
  - calls RIPR cannot resolve: helper, `self.` and same-module callees, unittest
    and mock assertions, `pytest.raises`/`warns`/`fail`, `raise`, nested defs,
    lambdas, comprehensions, dynamic callees, `request.getfixturevalue`,
    `applymarker`, `node.add_marker` and `addfinalizer`, and any member of
    `recwarn`, `pytester` or `testdir` (`recwarn.pop` raises `AssertionError`);
    `capsys.readouterr` and `caplog.clear` stay inert;
  - context managers and decorators imported from anywhere other than a short
    standard-library or pytest list (`responses.RequestsMock()`, `respx.mock`,
    `freeze_time`, a project guard), and a `pytest.param` carrying `marks=`;
  - names imported from assertion libraries (`nose`, `pytest_check`,
    `pytest_assume`, `hamcrest`, `responses`, `respx`, `httpretty`, `doctest`,
    other `pytest_*` plugins), `subprocess.run`, `sys.exit`, `unittest.main`,
    `importlib.import_module` and `runpy`;
  - fixtures and hooks: a same-module autouse fixture, `usefixtures`,
    `pytestmark`, an opaque fixture parameter, an asserting setup hook or an
    asserting override of `__init__`, `__init_subclass__`, `doCleanups`, `run`,
    `debug`, `__call__` or `_callTestMethod`/`_callSetUp`/`_callTearDown`/
    `_callCleanup`/`_callAsync` in any class, and `pytest_plugins`;
  - module-level effects in the test module itself: a call RIPR cannot
    resolve (`warnings.filterwarnings("error")`, `pytest.skip(...,
    allow_module_level=True)`, `pytest.importorskip`), a module-level `assert`
    or `raise`, or a star import;
  - any conftest on the directory chain that declares any fixture or `pytest_*`
    hook, has a top-level call or attribute write, installs implicit setup, or
    could not be read (this covers a built-in fixture override, including a
    `name=` rename, `pytest_configure` adding `filterwarnings`, and
    `pytest_generate_tests`, whether or not the test names it);
  - a bare-importable module: a module or package beside the test file, in
    a parent while each directory is a package up to the first one that is not
    (pytest's rootdir insertion), or at the repository root (root conftest,
    `python -m pytest`), is test support RIPR cannot read. The module
    or package that contains the changed owner is exempt, so a flat layout
    keeps the reason.
  Residual limits that stay invisible, so the reason is explanation only and
  never a proof: plugins or `usefixtures` set by `-p`, ini/`addopts`, entry
  points or `filterwarnings = error` in an ini file, plugins registered
  dynamically, an autouse fixture imported by name into the test module, a
  helper in a path-configured (`pythonpath`) source root, a helper inside the
  owner's own package, import-time effects in `__init__.py` files of the
  package chain (not scanned), an assertion helper in a third-party library not named
  above and not assertion-like by name, assertions raised inside an imported
  project module, and a test that fails only by crashing the process.
- `observation_unconfirmed`: a strong family-selected assertion that the row,
  evaluated alone, neither credits as observing the changed sink nor judges to
  be affirmatively on another sink (that case carries no reason; see
  `assertion_not_observing` below). No credit never becomes a claimed
  mismatch.
  A row whose callee is a local stand-in of the owner stays here: stand-in
  detection is textual and errs toward withholding credit, so it cannot
  support an affirmative no-call claim.

Python does not yet write:

- `no_call_path` (#10040): a `same_stem` or `test_name_similarity` row (a test
  that references the owner without a recognized call) whose own closed body
  proves it never reaches the owner. The proof is
  `row_reach::row_cannot_reach_owner`, the closed reading of the guard behind
  `missing_input`: every call in the test is a vouched builtin or
  `unittest`/`pytest` API with closed arguments (no project callable by
  reference); the test has no fixture parameter, no decorator beyond inert
  marks, no `usefixtures`; the module has no autouse fixture, `pytestmark`,
  `pytest_plugins`, hook, setup/teardown hook, module-level call or attribute
  write, star import or non-`object`/`TestCase` base; no conftest on the
  directory chain declares a fixture or hook, has a top-level effect, or is
  unreadable; no dynamic construct (`getattr`, `eval`, `exec`, `globals`,
  `importlib`, `__import__`, `lambda`, `partial`, `builtins`) appears; and
  no module-level `def`/`class` header (decorator outside the inert list,
  call in a default, annotation, return annotation, base or keyword) or
  module-level statement outside a function body (headers included) holds a
  call, an import, or any use of an imported object other than
  `pytest`/`unittest` (`X = OBJ.attr`, `assert OBJ == 1`, `with CTX:`,
  `for i in ITEMS:`, `if OBJ:`), since each runs code at import; a decorator
  counts as inert only when its whole text is a dotted name with at most one
  flat argument group (no nested call, no subscript or boolean hiding a call)
  whose head is on the inert list and which mentions no import; any `(` in a
  module statement, even `if (True):`, withholds, enforced by the shared
  module-effect check and duplicated in the header check as defense in depth;
  no `import` appears in the test body; no import other than the owner,
  `pytest` and `unittest` is used in the body; and
  every mention of the owner, strings and comments included, is one of
  `callable(owner)`, `owner is [not] None`, `owner.__name__`/`__qualname__`/
  `__module__`/`__doc__` or a bare `assert owner`. Only a function owner is
  claimed (a method is reached through an instance whose constructor is
  unread, a constant by a plain read), and only on a `weakly_exposed` finding
  without a static limit. Accepted recall costs, all fail-closed: a module
  docstring or string naming the owner, an imported name or the word `import`,
  `X = sys.platform`, a def annotated with an imported type,
  `skipif(sys.version_info < (3, 8))`, and any string holding `(`.
  Withheld, so the row keeps no miss: any other
  mention or use of the owner (alias, value, attribute, string), any
  unvouched call (helper, project import, `map`), a fixture-name,
  dunder-protocol, helper-owner, fixture-owner or activation-limited
  relation, and every call-bearing row (its call path exists). Residual
  limits that stay invisible, so the reason is explanation only and never a
  proof: subscripted annotations (`Foo[int]`) and attribute reads in headers,
  a bare module-level `import` of a module that calls the owner at load,
  plugins or `usefixtures` set by `-p`, ini/`addopts` or entry points,
  `sitecustomize`, import-time effects of imported modules and
  `__init__.py` files, and an autouse fixture imported by name into the test
  module.
- `assertion_not_observing`: not emitted. Known limit: a strong row that row
  sink alignment judges affirmatively on another sink carries no public reason
  at all (`miss` is omitted), unless the `missing_input` proof above applies
  to it first. `observation_unconfirmed` is not used instead, because it would
  turn the finding's "does not observe" text into "cannot tell" (#22151,
  above) for a row alignment did not leave open. `assertion_not_observing` is
  not yet sound there either: the "affirmatively other" judgement rests partly
  on the assertion text not naming the changed owner, and an assertion can
  read the owner's output without naming it (through a result local, say). The
  limit can be lifted, and these rows can carry `assertion_not_observing`,
  once that judgement rests only on positive evidence that the assertion reads
  a different owner, value or sink. The value does not mark a row
  examined-only: that is the explicit `role` (#5563), so emitting it later
  cannot move ordering or witnesses.
- `missing_exact_assertion`: `missing_discriminators` is finding-wide and no
  row-owned observed-surface fact exists; no `miss_support` is attached.
- `assertion_not_credited`: no typed refusal (#5446). Skipped, xfail and
  expected-failure tests keep the classifier's `static_unknown` and no oracle
  credit.

### Row facts are separate

Three different facts describe a listed row and none derives from another:
why the row is listed (`relation_reason`), whether it belonged to the
legacy/matched decision set (`role`) and why it misses the changed behavior
(`miss`). Only `role` is read by decision paths (gates, actionability,
fix-site selection, repair routing); `miss` is explanation only and may be
attached to a row of either role without changing any decision. `role` is not
runtime execution evidence.

### Projection law

Every surface that carries related tests derives from the stored enum and the
shared renderer: human and human-full, JSON/context/JSONL, explain, LSP, MCP,
applicable agent and repair projections, and single-row TypeScript preview
cards or packets. No transport defines its own miss semantics.

### Compatibility

`miss` is optional; artifacts that predate it read as no miss.

`role` (`contributing` | `examined_only`, #5563) is optional and additive and
is omitted when `contributing`. Artifacts that predate it read every row as
`contributing`, because every row in an old artifact was part of that
artifact's decision set; the field is never inferred from `miss`. The enum is
controlled in `policy/output_contracts.txt`. Additions are additive and bump
the schema only as `docs/OUTPUT_SCHEMA.md` requires. Explanatory prose is
excluded from deterministic identity.

### Current Rust conformance gaps

The contract above is the target. The Rust slice described under Behavior does
not yet satisfy all of it, and these gaps are tracked rather than claimed away:

- Decision independence (#5563): resolved for the `RelatedTest::miss` field.
  `RelatedTest::role` is the one producer-owned fact that remembers whether a
  row belonged to the legacy decision set; `RelatedTest::is_contributing()`,
  `is_examined_only()` and `Finding::oracle_related_tests` read it and never
  `miss`. The Rust reveal pass marks rows retained only for an examined test
  whose assertions matched nothing `examined_only`; every other row keeps the
  `contributing` default. A source-text test fails if a decision helper
  branches on `RelatedTestMiss`. Two readers still branch on a miss directly
  and are tracked separately: `exact_oracle_gap_next_step` on
  `missing_exact_assertion`, and the Rust oracle pass on
  `assertion_not_credited` when choosing the macro-wrapped-assertion limit
  and its next step. One ranking read orders rows, never admits or drops
  them: `RelatedTest::observation_tier` (#14454, #14483) reads only the
  recorded miss and ranks a `no_call_path` row lowest, then
  `assertion_not_observing`, then every other row, including `no_assertion`
  (its minimum evidence is an established path, so the row is where the
  missing assertion goes; the Rust reveal pass also sets it on oracle-free
  proximity rows whose path is not established, tracked as #14808) and the
  unknown-edge
  misses such as `observation_unconfirmed`, which record an unestablished
  observation, not an absent one. It does not read the relation: a
  proximity-only row can still reach the owner through a helper, and the
  producer's `no_call_path` miss records that fact.
- The human headline, agent test reference, JSON oracle summary and the
  first row of a capped context packet use one display selection (#15347).
  A Python sink-alignment credit or a witnessed JavaScript/TypeScript
  predicate input can identify the test by its exact file and start line.
  Remaining candidates are ordered by recorded miss, graded assertion and
  strength. Equal candidates retain producer order, subject to the Python
  same-diff tie-break. Equally graded exposed JS/TS tests need row-specific
  evidence to identify the observer. A location-only match cannot
  supply the headline. When the retained rows identify no representative, the
  human display says so, the JSON summary reports unknown/none and the packet
  keeps its navigation rows. Repair fix sites and test-side weak-assertion
  navigation retain their own eligibility and ranking. The TypeScript repair
  preview can still identify a place to add the missing assertion when no
  existing assertion supplies a headline.
  For a modeled Python predicate, the credited assertion must observe the
  located call at the edited boundary directly or through a once-bound
  result local (#17225). Parameter cases from a
  single source call share its original statement, even when the boundary
  value appears in a later case. Multiple calls on one line remain ambiguous.
  A lone test that discards the located boundary call and asserts on a
  different input cannot supply the headline. For Python namesakes, qualify
  an uncertain relation with the file and test start line so it affects only
  the corresponding row. Legacy name-only evidence remains conservative.
  A name-only or file-only preview
  relation remains navigational even when the legacy row omits a domain
  relation. Artifact replay preserves a unique observer’s source identity
  and abstains when that identity is ambiguous.
- Row-owned support (#5564): the Rust annotation pass still computes boundary
  and exact-assertion presence once from the finding-wide
  `missing_discriminators` list and assigns `missing_input` or
  `missing_exact_assertion` to every eligible row. It now attaches that same
  fact to each row it assigns as `miss_support`, an explicit universal
  application rather than renderer borrowing; per-row proof that the fact
  applies to each test is not yet computed.
- Family-typed fact selection (#5493): the renderer is family-typed, but the
  Rust producer's `input_boundary_fact` still selects predicate and
  returned-comparison facts by ` == ` text.

Until those land, Rust is listed as supported in the capability table only for
the vocabulary it emits, not as conforming to decision independence, row
ownership or typed-family rendering. New adapters must meet the contract as
written and must not copy these gaps.

## Behavior

- Every related test the Rust classifier examines is retained in
  `related_tests`, including a test whose assertions match nothing. Such a
  test carries its first assertion as `oracle` (checked text), `oracle_kind:
  unknown` and `oracle_strength: none`, so it never supplies an oracle.
- Each retained test may carry `miss`, a `RelatedTestMiss` naming why it would
  not notice the change: `no_call_path`, `no_assertion`,
  `assertion_not_observing`, `assertion_not_credited`, `weak_assertion`,
  `missing_input`, `missing_exact_assertion`, `observation_unconfirmed`. The
  analyzer sets `no_assertion`, `assertion_not_observing`,
  `assertion_not_credited` and the name-only `no_call_path` while matching
  assertions; these are facts about the test and can appear under any class.
  The finding builder sets `no_call_path` for `no_static_path`, and
  `weak_assertion`, `missing_input` (predicate boundary facts and
  RIPR-SPEC-0229 unselected-arm facts),
  `missing_exact_assertion` (error-variant and field facts) and
  `observation_unconfirmed` for `weakly_exposed` and `reachable_unrevealed`.
  The analyzer also records `observation_unconfirmed` while matching, on a row
  whose own assertion calls for it or on a reach-only row with no matched
  assertion; that one is a row-level fact too. `exposed` findings and the
  unknown classes are assigned no class-derived miss; the row-level facts
  listed under Class gate can still appear on them, and a finding withheld to
  `static_unknown` can keep a class-derived one.
- `observation_unconfirmed` is an unknown, not an established miss: its sentence
  says ripr could not confirm that the assertion observes the changed
  behavior (#5508). Only `assertion_not_observing` claims the assertion
  observes something else.
- The Perl v1 producer (#5498) sets `observation_unconfirmed` on a row only
  when the finding is `weakly_exposed` and comes from a complete packet with
  no blocking limit (a concrete discriminator is not required), the row is a reachable direct owner call, its linked
  oracle is the strong exact, owner-targeted oracle that earned the weak
  exposure, and the shared sink-alignment check establishes no alignment for
  that row. Unequal sink text stays unconfirmed. Every other Perl row keeps no
  miss: advisory relations, weak or missing oracles, partial or blocked
  packets, and the finding-wide discriminator, which has no test identity.
- `miss` is evidence only (target; the Rust exceptions are listed under
  Current Rust conformance gaps). The target is that no stage, class,
  confidence, stop reason, limit or next step reads it; the Rust readers are
  those gaps. Post-classification gates that asked whether any related
  test survived oracle matching use `Finding::oracle_related_tests`, which
  skips `assertion_not_observing` rows, so their decisions are unchanged.
- Oracle rows are ranked and packed into the eight-row window by the rules
  below; `assertion_not_observing` rows take only the slots left free, so
  adding them changes no window, fix site, exact-oracle alignment or repair
  readiness.
  Fix-site selection (`DiagnosticWitness`) reads only oracle rows.
- Within one relation-confidence tier, after diff-touched tests (#8387), a row
  whose test calls the owner or a function the bounded caller walk says
  reaches it ranks ahead of name order (#15026). In a single-file crate every
  inline test is `same_test_file`, so without this the window filled with
  name-order neighbours while tests calling the owner's wrapper were cut.
  Matching is by called name, not type, so a common name can mark an
  unrelated row near; that only moves it within its tier. The rule never
  lifts a row a tier, but when a tier holds more rows than the window it
  decides which of them fill it, so the window and what reads it (fix site,
  exact-oracle alignment, next step) can change.
- On an `Err`-to-`Err` variant swap (an `error_path` or `return_value`
  probe whose paired base line and head line each hold exactly one `Err`
  construction, with differing literal variants, and are otherwise identical
  up to whitespace; unknown base text fails closed), a row the annotation pass marked `missing_exact_assertion`
  whose oracle is an `assert_eq!` or `debug_assert_eq!` pinning only the `Ok` arm (an
  `Ok(..)` side, or a direct `.unwrap()` / `.expect(..)` side; no text
  naming `Err` and no `.err()`, `.unwrap_err()`, `.expect_err(..)` or
  `.map_err(..)`; and the `Ok` side is the changed call's result: an
  `Ok(..)` wrapping a call compared with a bare binding, or an unwrap of a
  bare binding compared with a call, fails closed; an empty `()` argument
  list is not read as a call, so a no-argument owner call in those shapes is
  a known limit) becomes
  `assertion_not_observing` with no `miss_support`
  (#14454). Such a pin cannot separate one `Err` variant from another: if its
  input reaches the changed branch it fails on old and new code alike, and if
  not it never sees the change. A guard flip or an `Ok`-to-`Err` change is
  not a swap, because an `Ok` pin can fail on the new code there. The row
  keeps its role and oracle, so no class or gate changes, and the
  exact-oracle next step never runs for a literal `Err` variant probe. The
  pickers that name one row prefer a row that can observe the change (see
  Current Rust conformance gaps). A changed struct field, an `assert_ne!`
  and an `Err`-naming side keep `missing_exact_assertion`. Limits: the base
  line comes from line pairing in the replacement block, so a guard rewritten
  on an earlier line of the same block is not seen by this check (that guard
  gets its own predicate finding). A test marked `#[should_panic]` keeps its
  original annotation because an expected panic message can distinguish the
  variant printed by `.unwrap()` or `.expect(..)`. This pass does not verify
  that the expected substring matches either variant.
  A weak `assert!(matches!(f(), Ok(_)))` row with a direct owner-call
  relation also becomes `assertion_not_observing` when the scrutinee is the
  bare owner call with simple inputs (bindings, plain strings or decimal
  integers). Other patterns and expressions keep their original annotation.
  Debug assertions with no credited oracle keep their existing miss.
  Two conservative limits also keep the original annotation:
  `let value = f(..)?;` followed by `assert_eq!(value, expected)` needs a
  binding traced across statements, and `.ok_or(A)?` to `.ok_or(B)?`
  lacks the explicit paired `Err(..)` constructions this pass requires.
- One prose owner, `output::related_test_miss`, renders the reason. The human
  digest appends it in parentheses after the related test; human-full prints
  `misses: <why>; checked <assertion>`; JSON, the context packet and MCP gap
  documents carry `miss` and `why`; LSP hover uses human-full's label and
  reason with its own row shapes (a matched row keeps its oracle strength and
  kind, only an unmatched row uses `<label>: ...; checked ...`, and a row with
  no recorded oracle shows only the reason, where human-full still prints its
  `uses no oracle` projection first), and diagnostics add up to three
  related-information rows that open the examined test.
- Human evidence rows stay one line (#9165): a related-test oracle or an
  observed source value whose text spans lines (a closure body, a snapshot, a
  multi-line string literal) collapses its whitespace through
  `output::related_test_miss::single_line_evidence_text`; single-line text is
  byte-identical and JSON keeps the raw text.
- `output::related_test_miss::related_test_miss_label` owns the word before
  the reason: `unconfirmed` for `observation_unconfirmed`, `misses` otherwise.
  Human-full, `ripr explain`, LSP hover and LSP related information use it;
  JSON, MCP and the context packet carry no label.
- `output::related_test_miss::oracle_projection` owns the oracle phrase of a
  related-test row, after "uses" (#8388): `<strength> <kind> oracle` for a
  graded row (a multi-word kind that already leads with the strength word is
  not doubled: `smoke_only` with strength `smoke` reads `smoke only oracle`,
  #8711; the shared `output::oracle_phrase` helper owns that join); `<kind> oracle, not graded against this probe` when the
  strength is `unknown` (the probe family has no typed oracle relationships,
  so the assertion is not graded, not of unknown quality); `an unclassified
  oracle, not graded against this probe` when the kind is also `unknown` and
  an assertion was selected; and `no oracle` when the strength is `none`
  (whatever the kind, #8747) or when no assertion was selected. The JSON
  `evidence_path` uses the same projection, so strength `none` reads
  `no oracle` there too.
  Pinned by `oracle_projection_separates_ungraded_assertions_from_absent_ones`
  and the fixture-honesty matcher test
  `evidence_promotion_human_oracle_line_accepts_deduplicated_smoke_only_wording`.
  Finding hover, fix-site diagnostic links, seam diagnostic links and targeted
  agent briefs use this same phrase (#8951). The diagnostic witness owns the
  selected test; prose does not reselect a stronger row. Finding hover retains
  its reason-only form when no assertion is recorded. Compact seam-hover
  metadata and structured oracle kind/strength fields retain their raw tags.
- `ripr explain` adds a "Why this verdict" section: every retained examined
  test with its verdict and checked assertion, what a test would need to change
  the verdict (gap classes only), and the meaning of each stop reason.
  Tests whose every row is already in the Evidence list are counted by verdict
  when two or more share one (`5 tests listed under Evidence above: misses`),
  and named otherwise. In `explain` only, an Evidence row whose reason is the
  one the row directly above states prints `<label>: same reason as above`, and
  source values print one row per kind of value and test file (#20589).
  A refused assertion contributes the always-run assertion recipe only when its
  row records `assertion_inert`. Rows with `assertion_admission_unproven` or
  legacy `assertion_not_credited` leave the recipe to independently established
  test or input evidence (#5446).

### Assertion admission prerequisite (Python, TypeScript)

Which adapters write a miss is stated in the capability table above. Before a
producer may write a `no_assertion` miss, each extracted test carries an assertion
admission state, computed fail-closed from the test's syntax:

- `recognized_assertion_present`: the oracle extractor credited an assertion.
- `extraction_complete_no_assertion`: every callee and value in the test, its
  hooks and its file or `describe` setup resolves to something known not to
  assert. Only this state may later justify a `no_assertion` miss.
- `assertion_like_present_but_unresolved`: anything else, including custom
  matchers, helpers, third-party callees, `throw`, rejected promises,
  `done(err)` and asserting setup.

A related test whose state is not `recognized_assertion_present` adds the
evidence line `test_assertion_admission: <state> (<test>)` to its finding.
The line is evidence only: it changes no verdict, ranking, miss or
actionability. For Python, a `conftest.py` on the test's directory chain that
declares an `autouse` fixture, a `pytest_runtest_*` hook or `pytest_plugins`,
or a test-item hook (`pytest_collection_modifyitems` and similar), or that imports names from any module outside a short standard-library list (the name may be an autouse fixture or hook), builds an autouse fixture decorator, aliases the fixture decorator or an external fixture, star-imports or imports relatively, passes `**options` to `fixture`, or that could not be read, withholds `extraction_complete_no_assertion` from
every test in its scope (#6657). For the Python `no_assertion` miss a conftest that declares any fixture or `pytest_*` hook, or has a top-level call, taints every test below it as well. Remaining blind spots (dynamically registered
plugins, plugins or `usefixtures` set in pytest ini `addopts`, TypeScript setup files and neutrally named colocated helpers; Python bare sibling modules are recorded per test and withhold the Python `no_assertion` row) are tracked in #6657
and #6889. TypeScript admission withholds `extraction_complete_no_assertion` for AVA's default `failWithoutAssertions`, thenable `reject` aliasing, a describe/loop parameter that shadows a production import, and a sibling test that assigns an enclosing name (#6889).

### Family-relevant assertion selection (Python)

A Python miss producer (#5491) must read the assertion a finding actually
judged. Each related test therefore projects one assertion selected for the
changed line, not its strongest assertion overall (#5572):

1. Keep the assertions whose oracle shape can observe the changed probe
   family. Value families (return value, field construction) never take an
   exception assertion; an error path never takes a normal-value assertion or
   a mock expectation, except on a changed `try:`, `except` or `finally:` line,
   where the handler's result is observed by any assertion. Predicates and
   effects admit every shape, with three exceptions. First (#17974), when the owner
   source is available and nothing from the changed statement to the end of
   its function can raise (no `raise`, `assert`, call, subscript, division,
   unpacking target such as `a, b = value`, `yield` or `await` in that text,
   and the statement is not inside a loop,
   `try`, `with` or `match`), an exception assertion pins a raise that ended
   the call before the changed statement ran, and is not kept. A changed
   line outside a function, or source that does not parse, keeps every
   shape. Second (#20284), a local whose changed value leaves its function
   only inside a raised exception (`msg = "..."`, then
   `raise ValueError(msg)`) takes the assertions an error path takes, and the
   finding asks for one on the exception. This holds when every path from the
   assignment ends in a `raise` past nothing but plain local bindings and
   `if` statements, and one of those raises reads the value or a local made
   from it. It also holds when the old and new values are constants, the
   function assigns the name once, and only `raise` statements read it (an
   attribute or keyword of the same name counts as another reader). Every
   other form keeps every shape: a value that no `raise` reads; an assignment
   or `raise` in a `try` body, a `with`, or a `try` with `finally`; a
   function that declares a `global` or `nonlocal` name, holds a `lambda` or
   nested `def`, is itself nested in another function, or both holds a `try`
   and names itself (except on an attribute other than `__class__`, as in
   `self.inner.pop(key)`, taken to be another object's); an old line that is not an assignment or a
   value on its own, such as one entry of a dict; a raised call not spelled
   as a class (`self.error(msg)`); and a value, condition or raised
   expression that is more than names, text, numbers, tuples, lists, dicts,
   attributes, subscripts, operators, formatting and pure builtins.
   Attributes, subscripts and class calls are taken to store nothing. Such a
   finding carries no missing discriminator from the shape of the assignment
   itself, which would name a returned value, a call effect or a boundary
   instead of the exception, and so has no repair card.
   Third (#21450), when the edit only changes, adds or replaces a
   `warnings.warn(...)` call or a call of a logging method on a logger by name
   (`logging`, `log`, `self._logger`), an assertion on the owner's result is not
   kept. The call may span lines, and its arguments are names, literals,
   attributes, subscripts, operators, formatting and pure builtins. A local
   counts as part of the message when nothing but such calls reads it
   (`message = "..."`, then `warnings.warn(message)`). An edit that only swaps
   one integer literal for another (`stacklevel=2` to `stacklevel=3`) is not
   taken here and keeps the reading of #9226, and neither is a line that holds
   another statement as well. Every assertion is kept
   when a related test may look at a message: its text, decorators or fixtures
   name warnings, logs, captured output, a mock or a patch; code of its file
   outside the tests records them (a `setUp` that adds a handler, a helper with
   `warnings.catch_warnings`, a `pytestmark` or an autouse fixture); or the
   pytest configuration may turn a warning into an error.
2. Rank an assertion on the changed sink first (for a field change whose
   changed attribute or dict key is known, a sibling-field assertion ranks
   last), then the strongest, then a family-preferred shape, then a whole
   value over a `len(...)` aggregate, then shape, then the later source line,
   then text. Extractor traversal order never decides. For a predicate or
   return-value finding, resolve a tie between inline exact value
   assertions using that row's own sink credit (#6910). If the selected
   assertion passes no credit branch and the row credits a tied assertion,
   show the latest such observer. RIPR-SPEC-0238 rule 4 still decides the
   finding's observed sink, independently of that tie.
3. The row, the `test_oracle` evidence, sink alignment, the error-path,
   boundary and changed-default gates, and test-side static limits all read
   that one selection. A strong assertion of another family never suppresses
   a static limit.
4. A test whose assertions all observe another family shows no oracle, adds
   `test_oracle_shape: no_<family>_relevant_assertion (<test>)`, and its
   finding's prose names the kind of the strongest assertion it does have.

Class and stages may move only where the strength-only pick was wrong-family
or depended on source order. Delegation stays fail-closed: a weakly exposed
finding with a no-family-relevant row surfaces `alignment_reason:
no_family_relevant_assertion`, and one whose row now shows a different
assertion than the strength-only pick surfaces
`other_behavior_assertion_passed_over`. The gap ledger delegates neither
reason as a repair of the related test, so no repair card becomes agent-packet
eligible because of this selection.

One repair does start from `no_family_relevant_assertion` (#22006): a new test
for a changed `raise` that no test checks, put beside the related test, which
stays as it is. The adapter marks the finding with
`suggested_new_test_beside: <test>` and `suggested_repair_action:
add_new_test`, and the verify command runs the whole test file. It marks a
finding only when all of these hold:

- the missing check is `raises <type> matching "<text>"`, where the text is
  plain, at least four characters long and part of a text literal that the
  raise hands its exception, directly or through a local that the statement
  just before it sets in the same block, an f-string only when it formats plain
  names, and the class shows it to
  a caller (a builtin that keeps its message, or a project class whose body is
  empty);
- the raise leaves the function: the owner is defined once, as an undecorated
  function of a module that takes an argument, and the statement is not in a
  `with`, a `try` body or a `finally`. A method refuses: a library may call it
  where no Python file names the call, as `csv.writer(value)` calls
  `value.write`;
- the check fails on the code before the edit. In production Python the
  edit changes only raises of this function that leave it, with such a local,
  and adds module imports: without those, the old and the new file are the same
  Python code, token by token. Another changed production file is so without
  any exception. So an input that reaches it now reached
  the old one. The old exception was an untouched builtin that
  the new class does not cover, or that showed other literal text. The message
  stands in no other place in the workspace's Python files, also not spelled
  with an f-string, an escape or a sum of literals. An added `raise`,
  a changed condition or any other production edit refuses: Python or a helper
  may have raised the same error for that input;
- no test ripr can read checks it already. Every use of the owner, and of each
  function that uses it, is a plain call outside `try`, `with`, `lambda` and
  nested definitions, in an undecorated module function that takes an
  argument. In a test file that function may take no argument, names no
  exception check, carries only `pytest` marks, and may be a method of a
  `Test` class or a `TestCase`. A name passed as a value, listed in a table,
  written in a string or called when production code is imported refuses. One
  value passes: the `benchmark(area, 2, 3)` of pytest-benchmark. Each function
  on the way is itself called by code ripr reads, or run by pytest: one that
  nothing calls is called by a tool. The owner and those functions are no
  plugin hook by name (`pytest_*`, `includeme`, `setup`,
  `load_ipython_extension`), and no module that holds or exports one of them is
  passed on as a value, as to a template;
- nothing in the workspace finds functions by a computed name (`getattr` with
  a name that is not a literal, `dir`, `vars`), marks a test `xfail` or hooks
  how pytest runs one;
- the workspace was read to the end, and each Python file left out of it
  (generated, vendored, ignored or excluded) is no test and does not name the
  owner, and none is a script without `.py`. A link that leads out of the
  workspace is not opened and refuses.

The gap ledger does not start this repair on Windows for a project below the
workspace root: the command stays at the root there (#14230), and the new
test has no node that the project-local form could name.

Six things stay outside this rule. A check in a file that is not Python (a
doctest in a README), or a call from one (a `_target_` in YAML), is not seen.
Neither is a module handed to a template when it exports the function only
through `import *`, nor code in a dot directory, `node_modules` or an installed
environment. Another error whose text only a run spells the same way is not
seen, for example a value in an f-string or a sum, a `%`, `format` or `join`
argument, a text added to a variable, decoded bytes, or a literal split in the
default of a `lambda` or the guard of a `case`. An old raise whose own
arguments failed, as `"a" + 1` does, is read as the error it names. A file that
cannot be parsed is searched for the longest word of the message only. A module
the edit deletes, adds without code or renames, a data file it changes, or a
name an added import replaces, is not compared with the old code. And ripr refuses a raise that visibly cannot run (after a statement
that always leaves or an `assert`, under a constant, version or platform test,
or under a test that already left), but does not prove that some input reaches
it.

Any shape the adapter cannot read keeps the ordinary placement and stays
refused.

For Python, a sink-alignment credit identifies its test while the producer
still holds the file and name. An ambiguous identity supplies no preference.
A same-diff file-and-line stamp breaks ties within the fallback rank, whose
first key is the observation tier (#14483). A test with a different strength
or observation tier cannot win on a diff stamp. The Python adapter writes no
changed-file marks when the ranked anchor is already in a changed file; a
changed first row that ranks below the anchor does not suppress them (#14083).

### First test of a new Python function

A function the change adds and no test calls has no related test, so its
finding is `no_static_path`. One such finding starts a repair (#21206): a new
test put beside a test of another function of the same module, which shows how
the module is imported and stays as it is. The finding keeps its class and its
empty related tests. The adapter adds `new_function_without_test: <function>`,
the placement lines of a new test (`suggested_new_test_beside`), and the
`(unreferenced in workspace)` marker of RIPR-SPEC-0219. It does so only when
all of these hold:

- the changed line is the `return` of a value that ends the function, and no
  statement before it plainly stops every call (`sys.exit()`, `assert False`,
  an `if` whose branches all leave). A `try` that may leave, or a `match` with
  a case that plainly leaves, directly in the function's body, gets no start
  either: a correct test of a call that gets past it may not close the finding. An exact check of a call that gets there
  is what the classifier credits for that line. A function has at most one such
  line, so it gets at most one start;
- the change adds every line of the function, and removes no line anywhere that
  names it. A moved function may keep tests under its old place;
- the function is a plain function of a production module: undecorated, not a
  generator or coroutine, bound once, with an argument a caller must give and
  no code example of its own;
- nothing uses it. Production code names it only in its own definition, in
  comments and where a module exports it (an import under the same name,
  `__all__`), not in the docstring of a module or class; no test file names it
  at all, also not in a comment; no code looks functions up with a
  tool ripr knows (`globals()`, `locals()`, `getattr` with a computed name,
  `getmembers`, `sys.modules` and the like), hands the module over, or holds
  the start of the name as a text (`"cmd_"`); and no other file names it that a
  program or a test runner reads (settings, templates, notebooks, tables,
  scripts, text files whose path holds `test`, `fixtures`, `data` or `cases`,
  other prose that holds code: `>>>`, a fence
  or an rst directive). ripr's own reports do not count;
- the analysis root is the top of the repository, so no test beside it is
  missed;
- a pytest function, the only one of its name in its file, calls another
  function of the module. That function's name is defined once in production,
  and the test file imports the module or a package around it.

No start is given while two findings of the run share a gap, as two early
returns of the same value do: the after phase refuses such a report.

Files that are neither read nor small enough to search (16 MiB together) refuse
the start. A last line that has a family of its own instead of a returned value
(a comparison, for example) gets no start either. Limits: a test in another
repository, a lookup through a tool that is not in the list, and a tool that
spells the name in another way than `pct_of` or `pct-of` (Robot Framework's
`Pct Of`) are not seen. The check asks for a result other than
None, because the classifier does not credit `is None` as exact. As for every
Python finding, it cannot always tell which `return` a call takes: a test whose
arguments it cannot read, or a guard it cannot evaluate, can close the line
without reaching it.

### Family-relevant assertion selection (TypeScript)

TypeScript classification already judges assertions one at a time through
`ts_oracle_kind_matches_seam` (RIPR-SPEC-0104). Each related-test row now
projects the same choice instead of the test's strongest assertion overall
(#5525):

1. Keep the assertions whose oracle kind `ts_oracle_kind_matches_seam`
   admits for the changed probe family. No second family table exists.
2. The strongest one wins. Equal strength is broken by the later source
   line, then the rendered oracle text, observed expression, expected value,
   matcher and kind. The order of the assertion inventory never decides; the
   later line keeps the previous projection for equal candidates.
3. The row's `oracle_kind`, `oracle_strength` and `oracle` text, and every
   other fact read from it, come from that one assertion.
4. A test whose assertions all observe another family shows no oracle
   (`unknown`) rather than the strongest wrong-family assertion.

Exposure verdicts and the aggregate strongest-family result are unchanged:
the classifier already reads the same rule. Owner-level candidate ordering
and Bun bridge rows have no TypeScript probe family and keep the strongest
assertion. Delegation stays fail-closed: the repair-packet target row and
verify command are chosen by row strength, so when a row's selected strength
differs from the strength-only pick the finding adds
`typescript_assertion_selection: no_<family>_relevant_assertion (<test>)` or
`typescript_assertion_selection: other_behavior_assertion_passed_over
(<test>)`, and `typescript_gap_record_for` emits no repair packet for it.
One case is excepted (#22006): the finding carries
`typescript_error_class_pin` (RIPR-SPEC-0087 G-C) and every line reads
`no_error_path_relevant_assertion`. With that fact, the target row and the
verify command both follow `typescript_oracle_evidence_ref`. The passed-over
tests then check only a returned value, and the target row is the one that
already checks the changed `throw`.

### Owner-path disposition (TypeScript)

So that the TypeScript miss producer (#5495) can say why a related test does not
catch a change, each candidate must say what it establishes about the
changed owner. `TypeScriptRelationKind` stays the relation's provenance; each
`TypeScriptRelatedCandidate` also carries one internal
`TypeScriptOwnerPathDisposition`, computed once by the same relation and
identity gates when the candidate is built (#5523):

1. Established or present: `trusted_owner_path` (a trusted relation calls
   the owner) and `module_entry_path` (a same-module entry reaches the
   owner; observation in each test is unresolved).
2. Unknown: `owner_name_call_unanchored`, `heuristic_only` (proximity or
   name evidence, no owner-name call), and `unresolved_alias_or_reexport` (an
   import or `require` specifier the resolver cannot place).
3. Affirmative mismatch: `rejected_local_shadow` (a declaration of the owner
   name in the test body or in an enclosing `describe` scope, #6940),
   `rejected_unrelated_import_or_destructure`, `rejected_owner_module_mock`
   and `rejected_spy_fabrication`. An affirmative mismatch wins over an
   unresolved binding in the same test.

`candidate_observes_owner_call` is a projection of the disposition, not a
second gate run. The disposition is not serialized and promotes no relation.
Its only effect is that projection: a rejected disposition stops counting the
test's assertion as owner-call oracle evidence. That can lower the class (for
example `exposed` to `weakly_exposed`) and the actionability derived from it,
but it never raises credit or promotes a relation. Since #6940 this covers an
enclosing `describe`-scope shadow, so that test's assertion is no longer read
as an oracle for the changed owner.

### Predicate-boundary activation (TypeScript)

A `missing_input` reason must belong to the row that lacks the input. The
finding-wide RIPR-SPEC-0027 boundary witness cannot carry that: in a mixed
finding one test hits the changed boundary and another misses it. Each
related candidate therefore gets one internal
`TypeScriptPredicateActivation`, computed from the same parsing, owner-call
identity, receiver resolution, shadow guard, constant resolution and
position rules as the witness (#5527):

1. `not_applicable`: the changed line is not a predicate.
2. `witnessed`: a strong, pinned, family-matching assertion of this test
   observes an owner call carrying the boundary input, and its expected side
   is live. The finding-wide witness is "some row is `witnessed`". An owner
   call is spelled with the owner's name, through a namespace receiver bound
   to the owner module, or as a bare call of a renamed import of the owner
   (`import { applyDiscount as discount }`, `const { applyDiscount: discount }
   = require(...)`) whose source resolves to the owner module. The aliases are
   exactly those that give the test its `ImportAliasOwnerCall` relation, so a
   body-local, destructured or enclosing-scope shadow of the alias is not an
   owner call (#16452). A renamed import through a barrel the
   resolver cannot place, and a re-export that renames the owner (`export {
   applyDiscount as discount }`), are not owner calls here.
3. `reached_without_discriminator`: an owner call in this test carries the
   boundary input, but no such assertion witnesses it. The input is present,
   so this is never a missing input.
4. `missed_boundary`: the owner module pins the boundary statically (the
   `typescript_boundary_input` or `typescript_boundary_parameters` fact), and
   every input the test can feed the owner is visible, by one closed rule:
   - The owner module names the owner only at its declaration, so no
     recursion, mutual recursion or self alias re-enters it.
   - The test reaches the owner through a direct, import-alias or namespace
     call, and its assertion admission is `recognized`.
   - Outside every test body (with its imports dropped), the test file holds
     only inert lines: `describe('name', () => {` openers, their closers and
     comments. A hook, helper, global getter or loader there refuses,
     whatever its spelling. It has no side-effect import (`import './setup'`)
     and no `import x = require(...)` or `import (...)`; each import must be
     one complete static import with nothing after its terminator.
   - The file imports only the owner's names, owner-module namespaces,
     the owner module's own `const` integers and test frameworks. An
     UPPER_CASE import from any other module refuses, since it may be a
     function or getter that reaches the owner.
   - The body is closed: every statement is
     `expect(<one owner call or body local>)<literal matcher chain>`, a
     `const` bound to one owner call, or a `const` integer. Matcher
     arguments are literals (numbers, plain strings, `true`, `false`,
     `null`, `undefined`, object keys) or body `const` integers.
   - Every owner-call argument, read or not, is a plain integer or a
     resolved constant, every read one is off the boundary, and no
     constant argument is rebound by an enclosing scope.

   Project-level setup files (vitest `setupFiles`, jest
   `setupFilesAfterEnv`) are outside this rule's view; a hook there that
   calls the owner is a known limit, as is a module the owner's own module
   imports for its side effects that registers such a hook.

   A visible owner call at the boundary is checked first and yields
   `reached_without_discriminator`. `missed_boundary` is the only state that
   may support a row-owned `missing_input`.
5. `unresolved`: anything else (an untrusted or shadowed path, an unparsed or
   underived boundary, a computed, absent or spread input, or an owner
   reference that is not a plain call). Never a missing input.

Activation is not serialized. The per-row split itself changes no class,
stage, missing text, actionability or rendered output: the finding-wide
witness it reduces to is the RIPR-SPEC-0027 boundary witness, so only a
change to the witness rules (such as the owner-call spellings in state 2,
#16452) moves a class.

### Exact discriminator coverage (TypeScript)

Each ordinary TypeScript candidate retains its owner path, complete assertion
inventory, family selection and predicate activation together (#5504).
The public row and the changed-sink check read that same selection. A strong
assertion on a different surface cannot donate its observation to the selected
one. Aggregate classification continues to consider all eligible assertions.

For a concrete gap, the selected assertion can establish exact coverage of
a returned literal, the changed field's literal, a built-in error class swap
or a credited mock call's literal argument (#5529). A direct relational check,
a broad throw check or an unchanged class check across a message edit can
observe the surface without pinning its changed value. Only that latter
coverage state carries a reference to the changed discriminator. A sibling
field retains its other-sink result. Dynamic operands and unresolved targets
cannot claim exact coverage. Predicates keep their own boundary activation,
and TypeScript produces no match-arm discriminator.

On a weakly exposed error-path finding, a direct `toThrow(TypeError)` check
can pin the class across a change to the literal message alone (#5495).
When the changed throw is the function's only statement and the callback
contains only the class check, that row carries `missing_exact_assertion`
with its own message discriminator. Other built-in subclasses follow the
same rule. The adapter abstains if the owner's module mentions the class
elsewhere, since another declaration could shadow the built-in constructor.
A bare `toThrow()` keeps `weak_assertion`. Additional assertions,
helper statements, a guarded throw, a dynamic message or an unresolved
class keep the omission unproven. The verdict and finding-wide missing
discriminators remain unchanged.

## Required Evidence

- A unit test that a test whose assertions match nothing is listed as
  `assertion_not_observing` with `none` strength and `unknown` kind, and the
  stages stay `no`.
- A unit test that eight matched tests keep the window when a ninth examined
  miss exists, and the total counts all nine; and that a test's second, strong
  assertion row keeps its slot when seven examined misses exist.
- A unit test that a finding whose only related tests are examined misses has
  no fix site.
- A unit test that each miss renders a reason naming a checkable fact.
- Golden fixtures re-blessed with no change to any finding's classification,
  confidence, severity, stop reasons, missing entries, or next step.

## Non-Goals

- Changing any verdict. Whether a self-contradicting gap should become an
  unknown is RIPR-SPEC-0221's admission rule.
- Splitting `assertion_not_credited` for the Python, TypeScript and Perl adapters; the
  Rust split into proven-inert and admission-unproven cases landed with the typed
  admission refusal (#5446, #5359), and those adapters have no typed refusal.
- Per-adapter miss mappings: the capability table states which reasons each
  adapter writes, and each producer PR owns its own column. Richer Perl reasons that need row-owned facts (#5562).
- Any producer implementation, parser, call-graph or oracle expansion,
  support-tier promotion, or runtime or mutation-kill claim.

## Acceptance Examples

1. semver 1.0.23, `src/parse.rs:272` changed from `Some(&b'=')` to
   `Some(&b'>')`: the finding now lists `test_comparator_parse` with
   `miss: assertion_not_observing` and the checked
   `assert_to_string(parsed, "^1.2.3-alpha")`; before, it listed none while
   reporting `reach: yes`.
2. On the 20 fast-tier corpus repos, findings whose observe summary says
   "Related tests were found" with zero listed fall from 13 to 0, and
   `reach: yes` with zero listed falls from 5 to 0. Default human output keeps
   its line count (868 lines); JSON grows 5.1%.

## Test Mapping

- The `oracle_wording` controls in `lsp/tests.rs`, the seam diagnostic tests and
  `output/agent_seam_packets.rs` pin ungraded classified and unclassified rows,
  graded rows, reason-only absent-assertion hover and producer-owned fix-site
  selection beside a stronger row.
- `crates/ripr/src/analysis/classify/reveal/tests.rs` — examined misses are
  listed and rank after matched tests.
- `crates/ripr/src/analysis/classify/reveal/tests.rs::near_owner_rows_name_tests_that_call_the_owner_or_its_caller`,
  `crates/ripr/src/analysis/classify/reveal/tests.rs::finalized_related_tests_lead_with_rows_near_the_owner_within_a_tier`
  and `crates/ripr/tests/related_window_near_owner.rs::wrapper_tests_fill_the_window_before_file_only_neighbours`
  — rows near the owner lead their tier and fill the window (#15026).
- `crates/ripr/src/output/related_test_miss/tests.rs` — reason prose and the
  row-owned support controls (#5564): per-row boundaries, no cross-row or
  finding-wide borrowing, typed-family wording, absent support, row-order
  permutation and serde ownership.
- `crates/ripr/src/analysis/language/perl/tests.rs` — the Perl v1 rule: only
  a direct, reachable, strong row without sink alignment is unconfirmed. These
  controls consume frozen packets (#5510); whether the live perl-lsp emitter
  produces complete, unblocked packets is tracked by #3216 and #3223.
- `crates/ripr/src/analysis/language/perl/tests.rs` (#5510 section) — the
  packet-backed matrix: advisory, deferred, weak, missing and limited rows keep
  no miss; the reason follows relation, test and oracle IDs under reordered
  packet arrays; and the rule writes no field but `miss`.
- `crates/ripr/src/output/related_test_miss/tests.rs`,
  `crates/ripr/src/output/human/tests.rs`, `crates/ripr/src/lsp/tests.rs`,
  `crates/ripr/src/mcp/gaps/tests.rs` — the same packet-backed row, token and
  shared sentence in check JSON, the context packet, human-full, `ripr
  explain`, the human digest, LSP hover, related information and diagnostic
  data, and MCP gap evidence; no projected surface adds a decision that reads
  `miss` beyond the Rust gaps listed above.
- `crates/ripr/src/output/human/explain/tests.rs` — an unconfirmed row is not
  labelled a miss.
- `crates/ripr/src/analysis/language/python/python_tests.rs` and
  `crates/ripr/src/analysis/language/typescript/admission_tests.rs`
  (`assertion_admission_separates_no_assertion_from_unresolved_assertion_like_forms`)
  — table tests separating established no-assertion from unresolved
  assertion-like forms.
- `crates/ripr/src/analysis/language/python/assertion_selection_tests.rs` —
  the family-relevant selection controls (each required control, parsed
  inventories, reordering, stronger orthogonal assertions, single assertions,
  handler lines, the later-line tie-break, static-limit suppression, and the
  classified row and evidence sharing one selection).
- `crates/ripr/src/analysis/language/typescript/assertion_selection_tests.rs`
  — the TypeScript selection controls (parsed inventories with an
  `old_differs` column, Jest/Vitest, AVA, Node assert and chai forms,
  reordering, the later-line tie-break, unmerged facts, row moves, and
  classifier rows matching the aggregate family result).
- `crates/ripr/src/analysis/language/typescript/owner_path_tests.rs` — the
  owner-path disposition controls: each parsed case asserts relation,
  disposition, parity with the frozen pre-#5523 boolean, and the row oracle.
- `crates/ripr/src/output/typescript_packet_projection/tests.rs`
  (`moved_assertion_selection_is_never_agent_packet_eligible`) — a moved row
  keeps the finding out of the repair packet.
- `crates/ripr/src/app/tests/python_family_selection_packets.rs` — end-to-end
  check output through the gap ledger: no-family-relevant and passed-over
  cards are never agent-packet eligible, and a changed raise keeps its class
  in either assertion order.
- `crates/ripr/tests/python_new_error_test_repair.rs` — the repair that adds a
  test for an unchecked raise closes the finding, and each case where the named
  check could not tell the versions apart, the raise is caught, or a test may
  check it already is refused.
- Golden fixtures under `fixtures/*/expected/` — rendered parity.

## Implementation Mapping

| Surface | Responsibility |
| --- | --- |
| `crates/ripr-contract/src/domain/probe.rs` | `RelatedTestMiss`, `RelatedTest::miss`, `Finding::oracle_related_tests` |
| `crates/ripr/src/analysis/classify/reveal.rs` | retain examined tests; set assertion-level misses; ranking |
| `crates/ripr/src/analysis/classifier/finding.rs` | class-level misses |
| `crates/ripr/src/analysis/language/perl/mod.rs` | Perl v1 `observation_unconfirmed` rows |
| `crates/ripr/src/analysis/language/{python,typescript}/admission.rs` | fail-closed assertion admission state per extracted test |
| `crates/ripr/src/output/related_test_miss.rs` | the one prose and label owner |
| `crates/ripr/src/domain/diagnostic_witness.rs` | selected typed fix-site test shared with diagnostic prose |
| `crates/ripr/src/output/agent_seam_packets.rs` | targeted brief oracle prose |
| `crates/ripr/src/analysis/language/python/assertion_selection.rs` | family-relevant assertion selection per related test |
| `crates/ripr/src/analysis/language/python/{classify,related_tests,boundary,no_behavior,static_limits}.rs`, `python/repo/evidence.rs` | consumers of the one selection; non-delegatable alignment reasons |
| `crates/ripr/src/output/gap_decision_ledger.rs` | never delegates `other_behavior_assertion_passed_over`; delegates `no_family_relevant_assertion` only as a new test beside the related one |
| `crates/ripr/src/analysis/language/python/new_error_test.rs` | when a changed raise asks for a new test |
| `crates/ripr/src/analysis/language/typescript/assertion_selection.rs` | TypeScript family-relevant assertion selection per related test |
| `crates/ripr/src/analysis/language/typescript/{related_tests,classifier}.rs` | row projection from the selection; `typescript_assertion_selection` move disclosure |
| `crates/ripr/src/analysis/language/typescript/{types,related_tests}.rs` | `TypeScriptOwnerPathDisposition` per candidate; `candidate_observes_owner_call` projects it |
| `crates/ripr/src/output/typescript_packet_projection.rs` | no repair packet for a finding with a moved row |
| `crates/ripr/src/output/human/{sections,evidence_lines,explain}.rs`, `output/json/report.rs`, `lsp/{hover,diagnostics}.rs`, `mcp/gaps.rs` | projections |

## Metrics

- `trust.self_contradictions` (dx-scoreboard rule R3): target 0.
- Share of gap findings whose listed tests carry a reason: 141 of 195 on the
  fast tier at this slice.

## Abstaining headline for an exposed finding (#17145)

When an exposed finding's headline abstains because no single row is
identified as the observer, the report must not say that no discriminating
test was identified, because the exposed class comes from related-test
evidence. It states that the exposed verdict rests on related-test evidence
but that the retained rows do not say which test observes the change, or that
the retained rows are only name or file matches. Findings of any other class keep the
no-related-test headline, which reads `ripr found no test that checks this
change` (#12907). Class and JSON fields are unchanged.
