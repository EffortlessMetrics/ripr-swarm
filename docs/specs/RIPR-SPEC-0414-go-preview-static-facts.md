# RIPR-SPEC-0414: Go Preview Static Facts

Status: proposed

Created: 2026-11-04

Linked issues:

- [#5533](https://github.com/EffortlessMetrics/ripr-swarm/issues/5533)
- Parent [#5520](https://github.com/EffortlessMetrics/ripr-swarm/issues/5520)

Linked authorities:

- [RIPR-SPEC-0026](RIPR-SPEC-0026-language-adapter-contract.md) language adapter contract
- [ADR 0025](../adr/0025-go-parser-substrate.md) Go parser substrate
- [ADR 0030](../adr/0030-go-toolchain-typed-facts.md) Go facts from the installed toolchain
- [ADR 0019](../adr/0019-language-adapters-reuse-shared-packet-contract.md) shared packet contract
- [#5526](https://github.com/EffortlessMetrics/ripr-swarm/issues/5526) multi-language architecture, including
  [#5531](https://github.com/EffortlessMetrics/ripr-swarm/issues/5531) capability manifest,
  [#5542](https://github.com/EffortlessMetrics/ripr-swarm/issues/5542) activation law and
  [#5546](https://github.com/EffortlessMetrics/ripr-swarm/issues/5546) completeness

## Problem

Go is the next planned language adapter. Its facts differ from the existing
adapters in ways that can silently produce false gaps or false exposure:

- test oracles are control flow (`if got != want { t.Fatalf(...) }`), not
  assertion macros;
- which files form a package depends on build tags, filename suffixes and cgo;
- package and module identity come from `go.mod` and `go.work`, not paths;
- Go caches successful test results, so "this test will run" needs an explicit
  statement about `-count=1`;
- interfaces, method values, reflection and cgo hide call edges.

This spec defines the normative preview contract before any parser dependency
or adapter code lands. It extends RIPR-SPEC-0026 and adds no new output schema.

## Behavior

Initial Go support is preview and advisory only. The spec grants no gate,
badge, baseline, RIPR Zero, default-feature, repair-loop or publication
authority.

The first implementation needs an installed Go toolchain (ADR 0030). `ripr`
builds a small embedded helper with the user's `go`, and the helper reads
packages and types from it. It downloads nothing and executes no code from the
analyzed repository. When `go` is missing or fails, the Go part of the run fails
with a reason; it is never an empty clean result.

### First slice: test cases against one change

The first slice answers one question for each changed place in non-test Go code:
would an assertion that an existing test makes fail if this place still behaved
the old way?

| Answer | Class | Leads the report |
| --- | --- | --- |
| An assertion would fail | `exposed` | No |
| An assertion would fail, but no test uses the exact limit of an integer comparison | `weakly_exposed` | Yes |
| Tests reach the place, but every input gives the same result as before | `weakly_exposed` | Yes |
| A test sees a different result and no assertion checks it | `reachable_unrevealed` | Yes |
| Tests call the function, but none reaches the place | `weakly_exposed` | Yes |
| No test calls the function | `no_static_path` | Yes |
| Any step was not followed exactly | `static_unknown` | No |

Rules for the slice:

- At most two gaps lead, at most one per function. The remaining gaps and the
  undecided places are counted in one `static_unknown` finding, so the
  denominator is never lost. That finding also carries the canonical gap ids of
  both in `unlisted_gaps`, so `ripr outcome` does not report one of them as new,
  removed or closed when it enters or leaves the list.
- A gap names the input that is missing, or the result that is not checked. It
  names an existing test when one is related. A suggested name for a new test is
  one that the package does not use yet; when the names in use are not known, the
  verify command has `medium` confidence.
- A change to message wording only never leads.
- A comparison whose two sides give the same result at the limit, as in a
  clamp or in `if n < 0 { return -n }`, is not a gap. When that cannot be worked
  out the place is undecided.
- Fuzz targets and property tests are not table rows and are not credited as
  exact input cases.
- The before and after findings for one place share one `canonical_gap`, so a
  recheck can show that the gap closed.
- Go findings carry no repair packet and no gate authority.
- A run is partial when work was not done: a changed file was not read
  (generated, cgo, left out by the build context, outside a module, missing from
  the worktree), a changed line in a read file has no evaluated change
  (`go_change_not_evaluated`), or a place stayed undecided because a test that
  reaches it is left out of the build (`tests_left_out_of_build`), is in another
  module of the repository (`tests_in_another_module`), needs a module that is
  not in the module cache (`go_dependency_missing`), has saved fuzz inputs that
  are not read (`fuzz_corpus_not_read`), uses a Go feature that is not followed
  (`unsupported_feature`), or was stopped by a time or step limit. When several
  reasons keep one place undecided, these come first. Places are grouped by
  reason; each group is one limitation with their number and the first few of
  them by file and line. A place that was followed to the end and stayed undecided is an ordinary
  `static_unknown`: it keeps the run complete, and it still rules out any
  statement that every changed behavior is noticed.
- A change that no single expression shows is `go_change_not_evaluated` too:
  `switch` cases in another order when both could match, another import path or
  package name, struct fields in another order, package variables whose
  initialisers run code in another order, and entries of a literal that no
  answer covers. Entries that only changed places are one change of the whole
  literal, and a removed entry never offsets an added one. A constant that takes
  its value from its place in the list (`iota`) is named when another line moves
  it. A constant of another type is a change even when its value is the
  same. New types and constants, `interface{}` written as `any`, regrouped
  declarations and a renamed parameter change nothing and are not reported.
- Code that looks new because the code around it changed, but has no line that
  the diff added, gets no answer of its own (`change_not_evaluated`).
- When changes are put back one at a time and all together with different
  answers, they are undecided (`changes_act_together`). A check of a sum notices
  each of two numbers that balance, but not both.
- `exposed` names the test that notices the change, with its table row or
  subtest when that is known. Without a test the place is undecided.
- A test that fails with the new code cannot vouch for it (`test_fails_now`),
  and neither can one that `TestMain` or a skip may stop before it runs, or whose
  failure `TestMain` does not pass on (`test_may_not_run`). Both leave the place undecided.
- Output that a test captures by assigning `os.Stdout` is not followed; the place
  is undecided.
- A test whose package does not type-check cannot run, so it notices nothing
  (`go_package_does_not_type_check`). The same holds for a package that `go list`
  reports as broken, for example over an embed pattern without files or an
  internal import, also when only its tests have the error. Packages that import
  each other have a reason of their own (`go_import_cycle`). An error in a changed file is named at its own line and is not
  counted as a changed place. Errors that only `go vet` finds are not checked. A
  module that is missing from the module cache is a separate reason (`go_dependency_missing`).
- Not compared, each group a limitation: deleted non-test Go files; Go files
  renamed into another directory, to or from a `_test.go` name, to or from a
  name that Go ignores, or to another `_GOOS` or `_GOARCH` ending; changed, deleted or renamed `go.mod`, `go.work` and
  assembly files in a module; and files that a `//go:embed` pattern in non-test
  code names, whether text, binary or Go source. Code that moved out of a deleted
  file is compared as new code.
- When the analysis of one module fails, the results of the others are kept and
  the failure is a limitation with the module and its changed files. When every
  module fails, the Go part of the run fails.
- Each module is read on its own, also inside a `go.work` workspace. Tests of
  another module are never run through; when they may call the changed code, no
  gap is claimed.
- A related test is a direct call only when its own body calls the changed
  function. The check that fails sets the oracle kind of the
  [Oracle model](#oracle-model); an unnamed check is `unknown`.
- The slice reads one build context, the host's `GOOS` and `GOARCH` with cgo off
  and no tags. Configured contexts, and the rules below that depend on them, are
  not implemented yet.

The slice follows calls by their resolved target, with concrete values, within
step and time limits. The two-call-edge bound in [Related-test reach](#related-test-reach)
and the shape table in [Oracle model](#oracle-model) apply to a syntax-only
producer, which has no values to follow. A call or assertion that cannot be
followed exactly is undecided in both.

### Soundness invariant

Unresolved Go semantics are never a clean unreached gap. Build-context
ambiguity, interface dispatch, method values, reflection, cgo, assembly,
`go:linkname`, concurrency, dynamic subtests and opaque helpers produce typed
limitations and `infection_unknown`, `propagation_unknown` or `static_unknown`
classifications. They do not produce `no_static_path` merely because an edge
could not be resolved.

### Identity and routing

| Concern | Contract |
| --- | --- |
| Wire language | `go` (no `golang` alias) |
| Feature gate | `lang-go` |
| Status | `language_status = "preview"` |
| Routing | `.go` routes to `GoAdapter` only when Go is enabled in `[languages] enabled` and `lang-go` is compiled |
| Disabled or not compiled | `.go` stays an unanalyzed source language and the run records a typed limitation, never a clean zero |
| Test source | `*_test.go` is test source, never production source |
| Project markers | `go.mod`, `go.work` |

```toml
[languages]
enabled = ["rust", "go"]
```

Explicit configuration is authoritative. Auto-detection from `go.mod` is out of
scope until preview calibration (#5555) and must never override an explicit
`enabled` list.

Package identity derives from module and package facts, never from absolute
paths:

```text
go:<module_path>/<package_dir>::<package_name>
```

`package_name` is part of every owner identity (below), so `TestX` in
`package n` and `TestX` in `package n_test` never collide.

- Same-package tests (`package foo`) and external tests (`package foo_test`)
  are distinct identities. An external test reaches only exported API.
- Nested `go.mod` files define separate modules; a file belongs to the nearest
  enclosing module root.
- `go.work` binds modules into a workspace; membership comes from its `use`
  directives and is recorded, not inferred from directory layout.
- A nested `go.mod` makes its directory a separate module: files below it are
  not part of the parent module's packages, and a route for the parent module
  never names them.
- A change to `go.mod` or `go.work` is project-graph movement. It is reported
  as a changed-input fact and can never disappear as "non-source".

### Build and source law

Default is fail closed: the preview does not inherit the host `GOOS`/`GOARCH`
as semantic truth.

| Input | Contract |
| --- | --- |
| `//go:build` and legacy `// +build` | Parsed from comment nodes. Constraint expressions are recorded verbatim with their span |
| `_GOOS`, `_GOARCH`, `_GOOS_GOARCH` filename suffixes | Recorded as implicit constraints. A trailing `_test` is stripped first: `b_linux_test.go` is a linux-constrained test file, while `c_test_linux.go` is linux-constrained production source (its stem does not end in `_test`). `d_unix.go` and a bare `linux.go` carry no suffix constraint (`unix` is a tag only; a bare name has no underscore) |
| `//go:build` placement | Counts only before the `package` clause and followed by a blank line. A later `//go:build` comment is an ordinary comment |
| `cgo` tag and `CGO_ENABLED` | Never read from the host environment. `cgo` is just another tag a configured context sets or leaves unset; with no context it is unresolved |
| No configured build context | Constrained files are analyzed individually and tagged `go_build_context_unresolved`; mutually exclusive files are never merged into one program |
| Configured build contexts | A context is an explicit list of `GOOS`, `GOARCH` and tags in repo configuration. Evidence is reported per context |
| `import "C"` (cgo) | `go_cgo_boundary` for owners touching C-linked code |
| `.s` files and `//go:linkname` | `go_assembly_or_linkname` for the affected owner |
| Generated source | Detected only from a line matching `^// Code generated .* DO NOT EDIT\.$` placed before the first non-comment text; excluded from mutation seams and counted as skipped |
| `vendor/`, `testdata/`, and files or directories starting with `_` or `.` | Not production or test evidence; counted as skipped with role |
| Build contexts | Configured explicitly, never inherited from the host: `[languages.go] contexts = [{ goos = "linux", goarch = "amd64", tags = ["integration"] }]`. Absent means no context |

Every changed `.go` file that is skipped, generated, vendored, or excluded by the
configured context is a typed fact, never silence. Such a file makes the run
partial (`not_established` for that file), is counted with its role or the
reason `go_excluded_by_context`, and feeds the shared completeness accounting
(#5546). A diff in which every changed file was skipped or excluded is never
reported as clean.

### Owners and probes

Portable owner identity is repository-relative and language-qualified:

```text
go:<module_path>/<package_dir>::<package_name>::<owner_path>[@<file>]
```

Owner paths: `Func`, `Type.Method` for both value and pointer receivers
(receiver kind recorded as a field, not part of the identity), and generic
forms `Func[#n]` and `Type[#n].Method` where `n` is the type-parameter arity
(the parameter name is arbitrary and never part of identity). Two methods with
the same name on different receiver types never collapse.

The `@<file>` discriminator is appended only when the same owner path is
defined in more than one file of the package (build variants such as
`calc_linux.go` and `calc_windows.go`, or the legal repeated `init`). `init`
additionally carries its in-file ordinal (`init#2`). Anonymous functions and
closures are not owners; their probes attach to the enclosing owner.

Shared `owner_kind` values used by Go: `function` and `method` (generic forms
use the same values). Whether an owner is a test, example, fuzz target,
benchmark or `TestMain` is recorded in the spec-level `test_kind` field, not in
the shared `owner_kind` vocabulary.

Every owner and probe carries an exact byte span plus line and column from the
first implementation. Probe families:

- `predicate` (`if`, `for` condition, `switch` case guards, boolean expressions);
- `return_value` (`return` expressions, named results);
- `error_path` (error construction, `return err`, wrapping);
- `field_construction` (struct and composite literals, field assignment);
- `call_side_effect` (statically resolved calls whose effect is observable);
- `panic_behavior` (`panic`, `recover`).

When a construct cannot be classified, emit a limitation, not an invented probe.

### Tests and verification

Test admission:

| Surface | Contract |
| --- | --- |
| `func TestXxx(t *testing.T)` in `*_test.go` | Ordinary test. Bare `Test` is valid. A nonempty suffix must begin with a rune that is not a lowercase letter, so `Test2` is valid and `Testlower` is excluded. The `testing` import is resolved through its local alias, for example `import tt "testing"` with a `*tt.T` parameter |
| `t.Run("name", func(t *testing.T) {...})` | Subtest registration identity `Parent/name`; registration occurrence identity and runtime selector identity are separate facts. Substitution-free literal names only for an exact child selector. Go rewrites whitespace to `_` and non-printing runes to escaped forms in runtime names, then makes collisions unique with `#NN` suffixes. Emit an exact child selector only when that normalized runtime identity, including any collision suffix, is statically established. Otherwise retain the registered child and its distinct source occurrence identity, disclose why exact selection is unavailable, and use the narrowest established parent route. Empty, computed, slash-containing, repeated, normalized-collision or explicit `#NN`-collision names use that parent fallback under the bounded contract |
| Table-driven loops | Rows are extracted only from a literal slice or map of struct literals. Each row is a distinct discriminator candidate. Computed or appended tables are `go_dynamic_table_or_subtest` |
| `func ExampleXxx()` with `// Output:` or `// Unordered output:` | Executable example; the output comment is an oracle over stdout after Go trims leading and trailing whitespace. Ordered output is exact after that normalization; unordered output compares lines as a multiset. An explicit empty output directive, written as the directive with no expected output lines, asserts no non-whitespace stdout. Without either comment the example is compiled but not run and earns no oracle credit |
| `func FuzzXxx(f *testing.F)` | Fuzz target. Seed corpus entries from `f.Add` are rows. The fuzz engine itself is not modeled |
| `func BenchmarkXxx(b *testing.B)` | Separate evidence kind, never an ordinary test |
| `func TestMain(m *testing.M)` | Package-level harness state, typed separately from an ordinary test. The bounded transparent forms `func TestMain(m *testing.M) { m.Run() }` (natural return) and `os.Exit` called with exactly the result of `m.Run()` preserve ordinary test eligibility. Any other harness may skip, filter or repeat `m.Run`; it grants no reach or oracle credit itself, and every dependent test carries `go_testmain_gate`. Invalid or multiple declarations are explicit and no arbitrary setup or environment code is interpreted |
| `func Testfoo(t *testing.T)` (lowercase after `Test`) | Not a test; `go vet` rejects it, so it surfaces as a build problem, not a skip |

Focused verification routes name the established package and test as an argv
token list, with no shell quoting inside any token:

```text
["go", "test", "-json", "-count=1", "./<package_dir>", "-run", "^TestName$"]
```

A human display may shell-quote the selector, for example
`go test -json -count=1 ./<package_dir> -run '^TestName$'`; the quotes belong to
that display, never to the typed argv.

- The command runs from the module root of the owning module (or the `go.work`
  root for a workspace member). A route for a nested module names that module's
  root, never the parent's.
- `-json` package/test events are the machine-verifiable evidence shape. Human
  display may render a `-v` form for people, but typed argv is the authority
  and console text is presentation, not result authority. `-run` matching zero
  tests exits 0 with `no tests to run`, so exit status never establishes that
  a test executed. Execution is established only by a structured `-json`
  event with `"Action":"run"` whose `Test` equals the selected runtime name,
  and only when static admission established a test with that name in the
  selected package and build context. Console text, including an
  `=== RUN` line inside an `output` event, is never execution evidence.
- Events are not tamper-proof. Go derives them from the test binary's
  standard output, so package code that prints framework-shaped lines
  manufactures events: with go1.24.7, a package `init` that prints
  `=== RUN   TestTarget` and `--- PASS: TestTarget (0.00s)` yields `run` and
  `pass` events for `TestTarget` under `-run '^TestTarget$'` although no such
  test exists, and the package still reports `no tests to run`. A `run` event
  for a name that static admission did not establish, or a package whose
  output reports `no tests to run`, refuses execution and result credit for
  the route.
- A package directory's internal tests (`package foo`) and external tests
  (`package foo_test`) link into one test binary. When both declare the
  selected runtime name, `-run` runs both and their `-json` events carry the
  same `Package` and `Test` values, so no event identifies its variant. RIPR
  does not bind such events by order or output text. It withholds per-test
  execution and result credit from both variants and reports
  `go_test_variant_ambiguous`; static identities stay distinct.
- A test in a file constrained by a tag or `_GOOS`/`_GOARCH` suffix is not run
  by a plain `go test`. The route must carry the configured context
  (`-tags`, `GOOS`, `GOARCH`) or be refused.

- `-count=1` is mandatory whenever RIPR says a test will execute rather than be
  served from Go's cache. A command without it must not claim execution.
- `-run` selectors are anchored and regex-escaped from literal names only.
  Subtests use `-run '^TestName$/^sub_name$'` only when the exact normalized
  child selector is established; otherwise the narrowest established parent or
  package fallback is disclosed.
- A passing parent or package result with the intended child absent cannot
  satisfy a child-result requirement.
- A selected build context is an analysis target, not proof that the current
  runner can execute its tests. A foreign or native target without an
  established compatible runner carries `go_test_runner_unavailable`; build-only
  success never satisfies test execution.
- No exact route is emitted when the test name or package is unresolved. A
  route whose target lacks an established compatible runner is inspectable only
  as a typed target plus `go_test_runner_unavailable`; it cannot support an
  execution claim.

Ordinary static analysis never executes this command. Caller-produced JSON event/result admission fixtures are owned by
#16572; installed runtime journeys remain with #5521/#5555. Neither those
runtime journeys nor optional mutation evaluation is a prerequisite for the
ordinary static-facts contract.

### Oracle model

The contract does not assume assertion macros. The primary standard-library
oracle is a comparison or error predicate whose failing branch reaches a
`testing` failure call.

```go
got := F(x)
if got != want {
    t.Fatalf("F(%v) = %v, want %v", x, got, want)
}
```

Bounded credit:

| Shape | Oracle kind |
| --- | --- |
| `if got != want` or `==` on a value derived from the changed call, failing branch calls `t.Error`, `t.Errorf`, `t.Fail`, `t.FailNow`, `t.Fatal`, `t.Fatalf` on the governing `t` | `exact_value` when `want` is a literal or fixed local, otherwise `relational_check` |
| `<`, `<=`, `>`, `>=` against any value | `relational_check` (a boundary check, never `exact_value`) |
| `if err != nil` then fail | `broad_error`. It credits only a probe that changes whether an error is returned; it never credits a changed error value or variant |
| `errors.Is(err, X)` / `errors.As(err, &X)` with a resolvable sentinel or type `X`, failing branch fails | `exact_error_variant` |
| `reflect.DeepEqual(got, want)` (import resolved to `reflect`), or `cmp.Equal(actual, expected)` (import resolved to `github.com/google/go-cmp/cmp`, carrying no variadic options, and with no reachable `Equal` method as defined below) whose boolean result drives an admitted failure path | `exact_value` when `want`/`expected` is fixed; otherwise `relational_check`. Name-only matches earn nothing |
| `cmp.Diff(expected, actual)` (import resolved to `github.com/google/go-cmp/cmp`, carrying no variadic options, and with no reachable `Equal` method as defined below) whose empty/nonempty result drives an admitted failure path, for example `diff := cmp.Diff(expected, actual); if diff != "" { t.Fatal(...) }` | `exact_value` when `expected` is fixed; otherwise `relational_check`. Preserve the `expected`/`actual` argument order. Diff text used only in a failure message earns no independent oracle |
| `defer func(){ r := recover(); ... }()` comparing the recovered value | `exact_value` over the panic value |
| Example `// Output:` or `// Unordered output:` | `exact_value` over printed text after Go's output normalization |
| Failure call outside any branch condition, except a bounded inverted or `else` observer path, or not on the governing `t` | No credit |
| Any other shape (an unbound boolean check such as `if !ok`, an unchecked boolean result, message-only output, or control flow outside the bounded observer path) | No credit; the finding is `static_unknown` with `unsupported_syntax`, never an actionable gap |

The bounded observer path includes a direct condition-to-failure body, one
local assignment from observed expression to condition, and simple inverted or
`else` forms whose control flow is equivalent within that bound. For example,
`if got == want { return }; t.Fatal(...)` can carry the same proposition as
`if got != want { t.Fatal(...) }` when the same observed value and governing
failure sink are bound and no intervening control flow changes the meaning.
Forms outside that bound remain unsupported rather than actionable gaps.

For go-cmp, only no-option calls receive ordinary credit. A custom `Comparer`,
`Transformer`, filter, exporter, any other option, or an unresolved option
value alters or may alter comparison semantics and yields
`go_custom_cmp_options`, never ordinary exact-equality credit.

Options are not the only source of custom semantics. go-cmp calls a value's
`Equal` method of the form `(T) Equal(T) bool` or `(T) Equal(I) bool` (with
`T` assignable to `I`) even when the call passes no options, and it does so at
every level of the compared values, not only the top. An `Equal` method that
ignores a changed field makes `cmp.Equal` return true and `cmp.Diff` return
empty, so the failure branch cannot observe that change. A no-option call earns
ordinary credit only when the compared static types are resolved and neither
they nor any type reachable through their fields, elements, map keys or values,
or pointer targets has such a method in the value or pointer method set. A
reachable `Equal` method, including a standard-library one such as
`time.Time.Equal`, or a compared or nested type that does not resolve
(including an interface whose dynamic type is unknown) yields
`go_custom_cmp_options`. `reflect.DeepEqual` does not call `Equal` methods, so
this rule does not apply to it.

The governing `t` is the lexically nearest enclosing test or subtest parameter
of the failure call. The outer `t` called from inside a `t.Run` closure does not
govern a branch inside that closure.

Credit requires data flow from the changed call to the compared value. A
failing call elsewhere in the test, a test name, or file proximity cannot
credit an unrelated changed observable. Common assertion libraries (`testify`,
`go-cmp`) are recognized by resolved import path only (#5549); a name match
alone earns nothing.

### Related-test reach

Relation strength, strongest first:

1. Direct call to a resolved package function, including through an import alias.
2. Method call on a receiver whose concrete type resolves from a composite
   literal or constructor call in the same test.
3. Helper or public-API chain of at most two established call edges from the
   eligible test entry to the changed owner, with literal arguments.

The depth bound counts call edges, not functions or the test entry node. A
direct test-to-owner call is depth one. `test -> helper -> owner`, and the
same-length external-test path `test -> exported API -> internal owner`, are
depth two and exactly at the bound. A path through two intermediate helpers is
three call edges and is beyond the bound. This edge-count rule is the single
SPEC-0414 convention; older two-/three-hop prose is not a separate bound.
Traversal is deterministic and cycle-safe, retains every established edge plus
the last established edge and count at the stop, and never converts an
unresolved path into direct reach.

A method call on a receiver whose type is not statically resolved is matched by
name at most as `dynamic_dispatch`, never as reach. Embedded-struct promotion,
type aliases and dot-imports are `missing_import_graph` until the package graph
resolves them. Anything beyond the edge-count bound is
`go_transitive_helper_unresolved`.

### Limitation vocabulary

Reuse shared `StaticLimitKind` values when truthful: `dynamic_dispatch`,
`missing_import_graph`, `unsupported_syntax`, `mocked_module`,
`opaque_custom_assertion_helper` (project helper wrapping `t.Fatal`),
`metaprogramming` (a `reflect` call on the production path), and
`property_based_test` (fuzz targets). Go-specific tokens, added only where the
shared vocabulary cannot express the stop:

| Token | Stop |
| --- | --- |
| `go_build_context_unresolved` | Constraints present and no configured build context |
| `go_module_graph_unresolved` | Module or package graph incomplete (missing `go.mod`, unresolved `replace`, unreadable `go.work`) |
| `go_interface_dispatch` | Call through an interface value |
| `go_function_value` | Method value or function variable call |
| `go_cgo_boundary` | cgo reached |
| `go_assembly_or_linkname` | Assembly or `go:linkname` reached |
| `go_concurrency_observer` | Result observed through goroutines or channels the adapter does not follow |
| `go_dynamic_table_or_subtest` | Table rows are computed, or a subtest's exact runtime selector identity is computed, ambiguous or outside the bounded exact-selector rules |
| `go_testmain_gate` | Package has a non-transparent or unresolved `TestMain` that may skip, filter or repeat `m.Run` |
| `go_excluded_by_context` | Changed file excluded by the configured build context |
| `go_transitive_helper_unresolved` | Helper/public-API chain beyond the two-call-edge bound, or traversal stopped by a cycle or dynamic edge |
| `go_custom_cmp_options` | go-cmp custom comparison options, unresolved option values, a reachable `Equal` method on a compared or nested type, or an unresolved compared type prevent ordinary equality semantics |
| `go_test_variant_ambiguous` | Internal (`package foo`) and external (`package foo_test`) tests in one package directory share the selected runtime name, so `-json` events cannot be attributed to either variant |
| `go_test_runner_unavailable` | The selected analysis target has no established compatible test runner or execution wrapper; it is emitted with native/foreign target identity so those remain distinct capability states |

The shared output contract admits these tokens before a Go producer emits them.
Use `go_module_graph_unresolved` for module or workspace membership and
dependency identity. An unresolved source import in an identified package uses
`missing_import_graph`. Use `go_interface_dispatch` or `go_function_value`
when the call is known to use that Go construct. A dynamic call whose
mechanism is unknown stays `dynamic_dispatch`. A project helper wrapping
`t.Fatal` that stays opaque uses `opaque_custom_assertion_helper`. A go-cmp
comparison with custom or unresolved options, a reachable `Equal` method, or an
unresolved compared type uses `go_custom_cmp_options`. A comparison form
outside the modeled syntax uses `unsupported_syntax`.

### Capability and authority boundary

Register cells under #5531: `go/any/diff/static_facts`, `go/any/repo/static_facts`
and `go/any/diff/repair_routing`. All remain `not_proven` and tier `preview`
until fixture proof lands. No cell implies that `lang-go` is compiled.

Go output uses the one shared schema family: `language = "go"`,
`language_status = "preview"`, the existing finding, SARIF, LSP, MCP and agent
surfaces. Any actionable packet passes the shared
`validate_agent_gap_record_packet` (ADR 0019); there is no Go-specific validator,
classifier or renderer.

## Required Evidence

This slice is documentation only. Satisfaction requires:

- this document with a positive and a negative example for each contract area;
- the RIPR-SPEC-0026 vocabulary pointer to this spec;
- spec index, traceability, capability and doc-artifact rows;
- `cargo xtask check-spec-format`, `check-doc-index`, `check-static-language`
  and `check-traceability` clean on the landing PR.

Later implementation must add fixture-backed proof per #5536 and a judged
corpus per #5555 before any cell leaves `not_proven`.

## Non-Goals

- No parser dependency, adapter, Go subprocess, test execution or generated tests.
- No support-tier promotion, release, gate, badge, baseline or RIPR Zero authority.
- No Go-specific output schema, classifier or packet validator.
- No automatic `go generate`, dependency download or `gopls` use.

## Acceptance Examples

Each example states static evidence vocabulary only; none implies a runtime
mutation outcome.

### 1. Policy threshold and equivalent integer clamp (positive and negative)

```go
func Discount(total int) int {
	if total >= 100 {
		return 10
	}
	return 0
}
```

```go
func TestDiscountAtThreshold(t *testing.T) {
	if got := Discount(100); got != 10 {
		t.Fatalf("Discount(100) = %d, want 10", got)
	}
}
```

Expected positive: owner `Discount`, `predicate` probe on `total >= 100`, and
an `exact_value` oracle because the compared value flows from `Discount` and
the expectation is the literal `10`. Inputs 99 and 101 do not separate a
`>=`-to-`>` change: both forms return 0 at 99 and 10 at 101. The
assertion at 100 does separate them because the inclusive form returns 10 and
the strict form returns 0. This is source-level reasoning, not a claim that Go
implementation or mutation execution has run.

```go
func Clamp(x, max int) int {
	if x > max {
		return max
	}
	return x
}

func TestClampAtEquality(t *testing.T) {
	if got := Clamp(5, 5); got != 5 {
		t.Fatalf("Clamp(5, 5) = %d, want 5", got)
	}
}
```

Expected negative: changing integer Clamp's `>` to `>=` is observationally
equivalent. At `x == max`, the two branches return `max` and `x`, which are
the same integer. Even an exact assertion at equality cannot discriminate the
two forms. The answer key must not demand an impossible equality discriminator
or report a false missing-boundary gap for this pair.

### 2. Failure call not tied to the changed value (negative)

```go
func TestClampOther(t *testing.T) {
	_ = Clamp(10, 5)
	if len(os.Args) > 99 {
		t.Fatal("unreachable")
	}
}
```

Expected: no oracle credit. The failure branch does not depend on the changed
call's result.

### 3. Aliased `testing` import (positive)

`import tt "testing"` with `func TestX(t *tt.T)` is admitted as an ordinary
test. A parameter typed `*other.T` is not.

### 4. Same-package versus external test package (positive and negative)

`package calc` test may call unexported `clamp`; `package calc_test` calling
unexported `clamp` is a compile-level impossibility and yields no relation. The
two packages keep distinct identities.

### 5. Table test rows (positive and negative)

A literal `[]struct{in, want int}{{1,1},{5,5}}` loop yields one candidate per
row. `tests := buildTable()` yields `go_dynamic_table_or_subtest`, not a gap.

### 6. Build constraints (positive and negative)

`calc_linux.go` and `calc_windows.go` define the same function. With no
configured context both are analyzed separately and tagged
`go_build_context_unresolved`; they are never merged, and their owner
identities differ by `@<file>`. With `contexts = [{ goos = "linux" }]` only
`calc_linux.go` participates and the report names the context. If the diff
changes only `calc_windows.go`, it is reported as `go_excluded_by_context` and
the run is partial, never clean.

### 7. Interface dispatch (negative)

A test calls `var s Shape = Circle{}; s.Area()` and the changed owner is
`Circle.Area`. Expected: `go_interface_dispatch`, `propagation_unknown`; never
`no_static_path`.

### 8. Example with output (positive and negative)

`func ExampleClamp()` with `// Output: 5` (or `// Unordered output:`) is an
oracle over stdout after Go's leading/trailing whitespace normalization. An
explicit `// Output:` directive with no expected output lines asserts no
non-whitespace stdout. The same example without either directive earns no
credit.

### 9. Focused command (positive and negative)

Expected machine-verifiable route for `TestClampAtEquality`, run from the
module root as this argv token list:
`["go", "test", "-json", "-count=1", "./pkg/calc", "-run", "^TestClampAtEquality$"]`.
Human display may shell-quote the selector as
`go test -json -count=1 ./pkg/calc -run '^TestClampAtEquality$'` or use `-v`,
but the structured package/test events are the evidence authority. A typed
token that still contains shell quotes, such as `'^TestClampAtEquality$'`,
matches no test and is refused, as is a selector such as `^TestClamp$` that
does not match the intended test. A route without
`-count=1`, built from a computed test name, or naming a test in a
tag-constrained file without its context is refused. A run whose events show
no `run` event for the selected test did not execute it; an `=== RUN` line in
output text is not that event. A `run` event for a name static admission did
not establish, or a package reporting `no tests to run`, earns no execution
credit. When `package calc` and `package calc_test` both declare
`TestClampAtEquality`, neither variant earns per-test execution or result
credit and the route carries `go_test_variant_ambiguous`. When exact child
identity is unresolved,
the narrowest established parent fallback is disclosed; a parent pass with the
selected child absent does not satisfy the child result. A foreign target or
native analysis target with no compatible runner carries
`go_test_runner_unavailable`, and build-only success is not test execution.

### 10. Generated and vendored files (negative)

A change under `vendor/` or in a file with a `Code generated ... DO NOT EDIT.`
header produces no seams and increments the skipped count with its role.

### 11. Module files as movement (positive)

A diff touching only `go.mod` reports a changed project-graph input; it is not
reported as "no analyzable changes".

### 12. Exact spans (positive)

Every probe cites start and end byte and line/column from the parse. A probe
without an exact span is not emitted.

### 13a. Shadowed or outer `t` (negative)

```go
func TestClampSub(t *testing.T) {
	got := Clamp(10, 5)
	t.Run("case", func(t *testing.T) {
		if got != 5 {
			t.Fatal("bad") // governing t is the inner t; got was computed outside the subtest
		}
	})
}
```

and the same shape calling the outer `t.Fatal` from inside the closure: the
outer `t` does not govern the inner branch and earns no credit.

### 13b. Ordering operator and unrecognized shapes (negative)

`if got < 5 { t.Fatal(...) }` is `relational_check`, never `exact_value`. The
bounded inverted form `if got == 5 { return }; t.Fatal(...)` can carry the
same exact-value proposition when the observed value and governing failure
sink are bound within the simple inversion rule. Unbounded shapes such as
`if !ok` or control flow outside that rule earn no credit and yield
`static_unknown`, not an actionable gap.

### 13c. Filename suffixes (positive and negative)

`b_linux_test.go` is a linux-constrained test file; `c_test_linux.go` is
linux-constrained production source; `d_unix.go` and `linux.go` carry no
suffix constraint.

### 13d. Directive placement (negative)

A `//go:build linux` comment after the `package` clause is an ordinary comment
and constrains nothing.

### 13e. Subtest names (negative)

`t.Run("a/b", ...)`, `t.Run("", ...)`, a repeated `t.Run("x", ...)` and a
computed name yield `go_dynamic_table_or_subtest` with the narrowest
established parent fallback rather than an invented child selector. Go
normalizes whitespace and non-printing runes, so `"a b"` and `"a_b"` can
collide in runtime selector identity; tab/non-printing variants and explicit
`#NN` names can collide with generated suffixes as well. An exact child
selector is emitted only when the normalized runtime identity, including any
collision suffix, is statically established. A parent pass without the
selected child does not establish that the child ran.

### 13f. Same name, different package (positive)

`TestX` in `package n` and `TestX` in `package n_test` have distinct identities
(`::n::TestX` and `::n_test::TestX`). Two `init` functions in one package are
`init#1` and `init#2`.

### 13g. Nested module and workspace (positive and negative)

A file under a nested `go.mod` belongs to the nested module; a parent-module
route never names it. A `go.work` `use` entry places a module in the workspace;
a directory merely adjacent to it is not a member.

### 13h. Fuzz, benchmark, TestMain, cgo (negative)

`FuzzXxx` seeds are rows but carry `property_based_test`; `BenchmarkXxx` earns
no ordinary-test credit; an owner reaching `import "C"` carries
`go_cgo_boundary`. A transparent `func TestMain(m *testing.M) { m.Run() }`
with natural return preserves ordinary eligibility, as does `os.Exit` called
with exactly the result of `m.Run()`. An opaque, conditional, filtering,
repeated-run or omitted-run `TestMain` carries `go_testmain_gate` for
dependent tests without fabricating inactivity or erasing their identities.

### 13i. `errors.Is` and `recover` (positive)

`if !errors.Is(err, ErrNotFound) { t.Fatal(...) }` with a resolvable sentinel is
`exact_error_variant`. A deferred `recover()` whose value is compared with
`!=` is `exact_value` over the panic value.

### 13j. Bare `Test` and suffix boundaries (positive and negative)

Bare `Test` is valid. Nonempty suffixes that start with a non-lowercase rune,
such as `Test2` and `TestX`, are valid ordinary tests. `Testlower` starts
with a lowercase suffix and is not admitted as a test.

### 13k. Helper edge count (positive and negative)

Depth counts established call edges from the eligible test entry. A direct
call is depth one. `TestOwner -> assertOwner -> Owner` is depth two and exactly
at the bound, as is an external-test path through one exported API function to
an internal owner. `TestOwner -> firstHelper -> secondHelper -> Owner` is three
call edges, beyond the bound, and yields `go_transitive_helper_unresolved`
with the last established edge and count retained.

### 13l. go-cmp forms (positive and negative)

`if !cmp.Equal(actual, expected) { t.Fatal(...) }` can earn exact-value credit
when `expected` is fixed and no semantically custom options are present.
`diff := cmp.Diff(expected, actual); if diff != "" { t.Fatal(...) }` can earn
the same credit with the argument roles preserved. An ignored `cmp.Equal`, a
`cmp.Diff` used only to format failure text, or an assertion on unrelated data
earns no oracle. A custom comparer, transformer, filter, exporter or
unresolved option yields `go_custom_cmp_options`. So does a no-option call on
a type with an `Equal` method: given `type Point struct{ X, Y int }` with
`func (p Point) Equal(o Point) bool { return p.X == o.X }`, a change to `Y`
leaves `cmp.Equal(got, Point{X: 1, Y: 2})` true and earns no exact-value
credit, and the same holds when `Point` is a field of the compared struct.

### 13. Disabled adapter (negative)

With Go not enabled, a changed `.go` file yields the unanalyzed-language
limitation and a partial result. It never yields a clean empty result.

## Test Mapping

`crates/ripr-contract/src/static_limit_wire_tests.rs` pins the admitted tokens,
wire bytes, description predicates and strict rejection of aliases.
`crates/ripr/src/lsp/gap_artifacts/tests.rs` exercises strict artifact reading.

- `crates/ripr/src/analysis/language/go/tests.rs` runs the real helper on small
  modules for the first slice; the other acceptance examples follow;
- `crates/ripr/src/analysis/language/go/projection_tests.rs` feeds hand-written
  packets to the projection and needs no Go;
- `crates/ripr/src/output/go_findings_tests.rs` checks what the human, agent and
  JSON output say about such packets;
- `fixtures/go-preview-static-facts/` golden check output (#5536);
- `cargo xtask check-fixture-contracts` and `cargo xtask goldens check` once
  adapter code exists.

## Implementation Mapping

`crates/ripr-contract/src/domain/language.rs` owns the public limitation
vocabulary and descriptions.

- `crates/ripr/src/analysis/language/go/` starts the helper and projects findings;
- `crates/ripr/src/analysis/language/go/facts/` is the embedded helper;
- `crates/ripr/src/config.rs` for `[languages]`; build contexts are planned;
- shared renderers consume language metadata only; no Go fork.

## Metrics

- `language_adapter_go_spec_registered`: spec, traceability, capability and doc
  index rows present;
- future: `language_adapter_go_findings_preview` and per-limitation counters
  once fixtures exist.
