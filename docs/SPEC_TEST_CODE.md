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
In the `tests` array, a Rust `file.rs::symbol` reference must name a function
declared in that source. A direct `owner.rs::tests::name` can also resolve in
the owner's declared out-of-line `tests.rs` under the #16694 convention.
A direct `owner.rs::module::name` can resolve in a file explicitly named by
that top-level module's `#[path]` attribute. Tests deeper in those files can
cite their physical file directly. Other symbol suffixes remain advisory. Test role, execution and the strength of the
oracle require separate evidence (#2345).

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
