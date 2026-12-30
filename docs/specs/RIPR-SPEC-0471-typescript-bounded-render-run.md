# RIPR-SPEC-0471: TypeScript bounded render run

Status: proposed

Owner: product / analysis

Created: 2026-12-25

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #17571 (React Testing Library queries and jest-dom matchers)
- #21212 (what real pull requests need from the findings)

Linked PRs:

- #18729 (an earlier rule for one query shape, not merged)

Support-tier impact:

- No tier change. TypeScript stays Preview. Rule 1 only withdraws `exposed`
  credit; it never adds credit.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.d/` and `.ripr/traceability.d/`.
- No schema version bump. No new oracle kind, strength, class or limitation
  name. Rust is not changed.

## Problem

A React test reads the page, not the component's return value:

```tsx
render(<Price cents={0} />);
expect(screen.getByTestId("price").textContent).toBe("0.00");
```

An exact assertion on the page read as an exact assertion on every line of the
component. A change of `cents / 100` to `cents / 1000` was `exposed`, although
the page shows `0.00` on both versions.

## Behavior

For one replaced line of a function component, the adapter works out from
source what the component renders for the props each related test passes, on
the old and on the new version of the line, and answers the test's queries and
matchers on both pages. No process is started. Files are read, never run.

The run knows a small subset of the language and of React:

- literals, templates, arithmetic, comparisons, conditions, destructuring with
  defaults, spreads in arrays, objects and props, optional chaining, arrow functions and plain functions;
- a listed set of string, number, array and `Math` functions;
- JSX elements, fragments and function components of the same file;
- `render(element)`, the `ByText`, `ByTestId`, `ByPlaceholderText`,
  `ByAltText` and `ByTitle` queries without options, `querySelector` with one
  tag, class or id, and `textContent`, `className`, `id` and `getAttribute`;
- the matchers `toBe`, `toEqual`, `toStrictEqual`, `toBeNull`,
  `toBeUndefined`, `toBeDefined`, `toBeTruthy`, `toBeFalsy`, `toHaveLength`,
  `toContain`, `toBeInTheDocument`, `toHaveTextContent`, `toHaveAttribute` and
  `toHaveClass`, each with or without `.not`;
- `beforeEach`, `beforeAll` and constants around the test.

Anything else stops the run without an answer: a hook, a rest pattern, an import
of another file or package, a module with top-level effects, a `let` of the
module, a ref, an assignment, a test file that mocks, spies, sets timers or
names `document`, a test that reaches no assertion. Runner setup files are
not read.

The run is bounded: 20,000 steps, 64 nested calls, 16 related tests for a line
and 64 KiB for a file. Past a bound it gives no answer.

**Rule 1. A change every related test answers the same way is not `exposed`.**
When the run gives an answer for every related test on both versions, and every
test passes on both, an `exposed` result reads `weakly_exposed`, with
discrimination `weak`. Its missing line names the tests and asks for props that
make the two versions differ. One test without an answer, or one that fails on
either version, keeps the verdict. The rule runs after the rules that name a
more specific cause.

A test of a function that calls the owner may notice the change, and the run
does not read such a test. When the owner has a tested caller, the result reads
`static_unknown` and the missing line names the callers (RIPR-SPEC-0243).

## Required Evidence

- The subset is checked against the real libraries: each unit case was run
  under Vitest with jsdom and Testing Library on both versions.

## Non-Goals

- No credit is added by this rule, and no verdict changes for a component the
  run cannot answer.
- This is not a runtime result. A finding never says that a test was run.
- Hooks, effects, events, roles and labels are not read yet.

## Acceptance Examples

1. `cents / 100` becomes `cents / 1000`; the only test renders `cents={0}` and
   expects `0.00`: `weakly_exposed`.
2. As example 1, with a second test that renders `cents={250}`: `exposed`.
3. As example 1, where the component imports another file: the verdict it had
   without this rule.

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/render_run/tests.rs` pins the
  answers on both versions, the shapes that stop the run, and the work limit.
- Fixtures `typescript_render_unseen` and `typescript_render_seen` pin
  examples 1 and 2 through `ripr check`; the honesty corpus holds both.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/render_run.rs`: `outcomes`,
  modules and test files; `render_run/eval.rs`: expressions and statements;
  `render_run/react.rs`: components; `render_run/dom.rs`: queries and matchers;
  `render_run/library.rs`: known functions; `render_run/value.rs`: values.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_render_unseen` (rule 1).

## Metrics

- `typescript_render_run_mismatch`: unit cases whose answer differs from
  Vitest. Target: zero.
