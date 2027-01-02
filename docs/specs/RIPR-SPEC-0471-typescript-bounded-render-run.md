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
  credit. Rule 2 adds it, for one replaced line and only on an answer.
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
  `ByAltText` and `ByTitle` queries without options, `ByLabelText`, `ByRole`
  with or without a `name`, `querySelector` with one
  tag, class or id, and `textContent`, `className`, `id` and `getAttribute`;
- the matchers `toBe`, `toEqual`, `toStrictEqual`, `toBeNull`,
  `toBeUndefined`, `toBeDefined`, `toBeTruthy`, `toBeFalsy`, `toHaveLength`,
  `toContain`, `toBeInTheDocument`, `toHaveTextContent`, `toHaveAttribute` and
  `toHaveClass`, `toBeVisible`, `toBeEnabled` and `toBeDisabled`, each with or without `.not`;
- text patterns that are plain text with optional `^`, `$` and the `i` flag;
- `beforeEach`, `beforeAll` and constants around the test.

A role query is answered for the common roles, and only when nothing on the page
may hide an element: no `hidden`, `aria-hidden`, `style`, `inert`,
`aria-labelledby`, `details` or `dialog`. An accessible name is read from
`aria-label`, one label, `alt`, or plain text; a name put together in another way
stops the run. So does a label with a nested block, image or `aria-label`, whose
text is not the name it gives, the name of an `<input>` that is a button, a button
with a label, and a `role` that is not named by its text.
`getByLabelText` reads the label's text alone; a label that names one element and
holds another control, or an id used twice, stops the run.
An element whose content React keeps off the page (`noscript`, `template`) or moves
to its head (`title`, `meta`, `link`) stops the run too.

Anything else stops the run without an answer: a hook, a rest pattern, an import
of another file or package, a module with top-level effects, an
`import "./patch"` or `import "lib/patch"` for its effects (style sheets and
known libraries are fine), a call of `Math`, `describe`, `vi` or the like in a
file that gives that name to other code, a `let` of the
module, a ref, an assignment, a test file that mocks, spies, sets timers or
names `document`, a suite whose body calls anything but tests and hooks, a
`findBy` query that is not awaited, a test that reaches no assertion. Runner setup files are
not read.

An object or array of a module or a suite exists before the test starts, so
code that runs earlier may have changed it: another test, a hook, a table, a
first value such as `const rows = [patch()]`. The run reads such an object as
written only when neither file writes to an object it did not just make, the
name is not given to code of another file, and the test file takes only
components from the component's file and imports nothing else but known
libraries. An import path without a dot may be an alias of a project file. In
the component's file, an import whose code is not read may only be the tag of
an element that names no value, such as `<Check size="2" />`: a child, a hook or
a helper may be handed the object under another name. Otherwise the run
stops. Strings, numbers and booleans in a `const` stay known. A page rendered
before the tests, in a module, a suite body or `beforeAll`, stops the run too.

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

**Rule 2. An assertion that holds on one version only is credited.** When the
run says that a related test passes on one version of the line and fails on the
other, and an extracted assertion sits in the statement that fails, that
assertion is an `exact_value` / `strong` oracle and a `weakly_exposed` or
`static_unknown` result reads `exposed`. The missing line and the evidence line
`typescript_render_run` name the test and the assertion. One such test is
enough; the other tests need no answer. That test and that assertion are shown
first, also when another assertion of the test is stronger. Two assertions on
the lines that fail are not told apart, and neither is credited. A named static limit keeps the verdict.

Rule 1 also gives its missing line to a result that was `weakly_exposed`
already.

## Required Evidence

- The subset is checked against the real libraries: each unit case was run
  under Vitest with jsdom and Testing Library on both versions.

## Non-Goals

- No verdict changes for a component the run cannot answer.
- This is not a runtime result. A finding never says that a test was run.
- Hooks, effects and events are not read yet.

## Acceptance Examples

1. `cents / 100` becomes `cents / 1000`; the only test renders `cents={0}` and
   expects `0.00`: `weakly_exposed`.
2. As example 1, with a second test that renders `cents={250}`: `exposed`.
3. As example 1, where the component imports another file: the verdict it had
   without this rule.
4. `"9+"` becomes `"10+"` in one arm of a condition; the only test renders that
   arm and expects `getByText("10+")` to be in the document: `exposed`.
5. As example 4, where the test's props render the other arm: `weakly_exposed`.

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/render_run/tests.rs` pins the
  answers on both versions, the shapes that stop the run, and the work limit.
- Fixtures `typescript_render_unseen` and `typescript_render_seen` pin
  examples 1 and 2 through `ripr check`, and `typescript_render_credit` and
  `typescript_render_other_arm` examples 4 and 5; the honesty corpus holds all
  four.
- `crates/ripr/tests/typescript_jsx_render_credit.rs` holds the shapes that must not
  be credited.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/classifier/render_run.rs`: `outcomes`,
  modules and test files; `render_run/eval.rs`: expressions and statements;
  `render_run/react.rs`: components; `render_run/dom.rs`: queries and matchers;
  `render_run/library.rs`: known functions; `render_run/value.rs`: values;
  `render_run/quiet.rs`: code outside the test; `render_run/shared.rs`: objects
  that outlive a test.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_render_reading` (both rules).

## Metrics

- `typescript_render_run_mismatch`: unit cases whose answer differs from
  Vitest. Target: zero.
