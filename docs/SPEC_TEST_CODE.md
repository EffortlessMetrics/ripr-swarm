# Spec-Test-Code Traceability

`ripr` should be easy for humans and LLM agents to reason about. Every
meaningful behavior should have a three-way match:

```text
spec -> test -> code
```

The purpose is not bureaucracy. The purpose is to make expected behavior,
verification, and implementation discoverable without reconstructing intent from
chat history.

## Spec IDs

Specs live in [specs](specs/) and use stable IDs:

```text
RIPR-SPEC-0001
RIPR-SPEC-0002
```

Each spec should include:

- problem
- user-facing behavior
- non-goals
- data contract, when relevant
- acceptance examples
- test mapping
- implementation mapping
- metrics

See [Spec format](SPEC_FORMAT.md) for the mechanically checked section format.

Machine-readable mapping starts in `.ripr/traceability.toml`. Keep it aligned
with spec files, fixtures, code modules, output contracts, and metrics. The
manifest is intentionally lightweight now and will become stricter as xtask
traceability checks land.

`cargo xtask check-traceability` checks registered behavior entries, coverage of
spec files, fixture spec IDs, and the existence of files named by registered
references. A pass does not mean every test is registered: the checker does not
enumerate newly added test symbols. Keep tests that explain a meaningful
behavior in the appropriate spec mapping during review; a helper or test that
does not bear on an authored behavior need not receive a spurious entry.
A Rust `tests` reference with a `file::symbol` suffix must name a function that
is declared in that file or in its own test module. The check reads
declarations only. It does not show that the function has a test role, ran, or
establishes the behavior; that belongs to #2345. Suffixes in other fields stay
advisory. References that were already unresolved when the check began are
listed in `policy/traceability-unresolved-tests.txt` and stay advisory. Repair
a reference and remove its line; do not add lines to that file.

To register fixtures that already declare their owning spec, run
`cargo xtask specs fixture-links RIPR-SPEC-0090` with the relevant ID. It prints
the missing fixture paths in a TOML fragment, in path order. Review that
fragment and save it under `.ripr/traceability.d/` alongside the change.
Existing links in the base manifest or a fragment count as registered.
A fixture's `Spec:` declaration establishes its owner. Execution evidence
still comes from the fixture check.

Run `cargo xtask specs source-links RIPR-SPEC-0077` with the relevant ID
to derive Rust links from the registered document. Under **Test Mapping**,
start a bullet with `` - `tests/example.rs::rejects_empty_input` ``. Under
**Implementation Mapping**, use `` - `crates/example/src/lib.rs` ``. Use
unindented bullets directly under the heading. Subheadings, planned tests,
fenced examples, comments and module-qualified names stay manual.

The command checks that each file exists inside the checkout and that the
Rust test scanner finds a single matching declaration in the named file.
A stale path or ambiguous test stops generation before any fragment is
printed. Review the sorted additions before saving them. This command
does not run tests or change the traceability gate.

## Test Mapping

Tests should make the behavior visible in names or comments.

Preferred:

```rust
#[test]
fn given_changed_boundary_when_equal_value_is_missing_then_reports_weak_exposure() -> Result<(), String> {
    // Covers RIPR-SPEC-0001.
    Ok(())
}
```

Avoid generic names like:

```text
works
handles_case
test_output
```

Golden fixtures should map to specs in a small manifest or README beside the
fixture.

[RIPR-SPEC-0002](specs/RIPR-SPEC-0002-fixture-laboratory.md) covers human
golden drift. In xtask, `golden_drift_human_evidence_classification` exercises
the detail-window swap, semantic change, and malformed fallback through the
classifier in `xtask/src/reports/fixtures.rs`.
`golden_drift_human_evidence_reports_preserve_unknown_and_multiword_states`
checks the Markdown and JSON projections in that module.

## Code Mapping

Implementation modules should map naturally to concepts. When the mapping is not
obvious, add a short module-level or function-level comment naming the spec or
behavior.

Do not add noisy comments that merely restate code.

## PR Checklist

For behavior changes, the PR should answer:

- [ ] Which spec changed or was added?
- [ ] Which tests prove the behavior?
- [ ] Which code module owns the behavior?
- [ ] Which golden outputs changed?
- [ ] Which conservative static-language rules were checked?
- [ ] Which metrics should move?

For long-context agent work, also answer:

- [ ] What is the narrow production delta?
- [ ] What is the supporting evidence delta?
- [ ] What is the single acceptance criterion?
- [ ] What is intentionally out of scope?

## Output Changes

Any output change should update:

- JSON schema docs, if JSON changed
- human golden output, if human output changed
- context-packet golden output, if agent context changed
- LSP diagnostic expectations, if editor output changed

Output changes must preserve the static-vs-mutation language boundary.
