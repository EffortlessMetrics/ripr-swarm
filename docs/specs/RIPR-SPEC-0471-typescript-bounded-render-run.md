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

A change that only adds one line or only deletes one line is read the same way:
the old version is then the file as it was before the change. A change with any
other line in the file has no such reading.

The run knows a small subset of the language and of React:

- literals, templates, arithmetic, comparisons, conditions, destructuring with
  defaults, spreads in arrays, objects and props, optional chaining, arrow functions and plain functions;
- a listed set of string, number, array and `Math` functions;
- JSX elements, fragments, function components, `memo`, `createContext` with
  `useContext` and `Provider`;
- other files of the project that the test or the component imports, by a relative
  path, a `tsconfig.json` / `jsconfig.json` path or a `package.json` subpath;
- `classnames` and `clsx`, and `react-icons` and `lucide-react` icons, which draw an
  `svg` without text;
- `render(element)` with or without a `wrapper`, the `ByText`, `ByTestId`, `ByPlaceholderText`,
  `ByAltText` and `ByTitle` queries without options, `ByLabelText`, `ByRole`
  with or without a `name`, `querySelector` with one
  tag, class or id, and `textContent`, `className`, `id` and `getAttribute`;
- the matchers `toBe`, `toEqual`, `toStrictEqual`, `toBeNull`,
  `toBeUndefined`, `toBeDefined`, `toBeTruthy`, `toBeFalsy`, `toHaveLength`,
  `toContain`, `toBeInTheDocument`, `toHaveTextContent`, `toHaveAttribute` and
  `toHaveClass`, `toBeVisible`, `toBeEnabled` and `toBeDisabled`, each with or without `.not`;
- text patterns that are plain text with optional `^`, `$` and the `i` flag;
- `useState`, `useReducer`, `useRef`, `useMemo`, `useCallback`, `useEffect` and
  `useLayoutEffect`, with renders repeated until nothing changes;
- `fireEvent` clicks, changes, submits and keys; awaited `userEvent` clicks,
  typing and clearing; `act`, `renderHook`, `rerender`, `unmount` and `within`;
- `vi.mock(path, factory)` and `jest.mock(path, factory)` at the top level of the test
  file or of a runner setup file, `vi.hoisted`, `vi.mocked` and `vi.clearAllMocks`;
- `vi.fn()` and `jest.fn()` with `mockReturnValue`, `mockImplementation`, `toHaveBeenCalled`,
  `toHaveBeenCalledTimes` and `toHaveBeenCalledWith`; `toHaveValue` and
  `toBeChecked`;
- `toBeGreaterThan`, `toBeLessThan` and their `OrEqual` forms;
- assignments to local variables and to `ref.current`, `switch`, `for (.. of ..)`;
- `new Set(..)` and `new Map(..)` with `add`, `set`, `get`, `has`, `delete`, `clear` and
  `size`. A test that reads a list or collection made once for the whole file stops
  the run when an earlier test may have changed it;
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

A mock answers with what this test, or a hook around it, told it to return. When
only another test of the file gives it a result, or a component calls it and the
test counts the calls, the run stops: the order of tests and the number of renders
are not known. A result queued with `mockReturnValueOnce` anywhere in the test
file, or set by another file the run can reach, stops the run too, since a mock
of the whole file may still hold it.
A render that writes a variable from outside it, such as `renders++` in the test, stops
the run for the same reason.

Anything else stops the run without an answer: another hook, an import of
a package outside the lists above, a module with top-level effects, an
`import "./patch"` or `import "lib/patch"` for its effects (style sheets and
known libraries are fine), a call of `Math`, `describe`, `vi` or the like in a
file that gives that name to other code, a write to a `let` of the module, an event
inside `act`, a state update outside `act`, a user action that is not awaited, a
module mock without a factory, inside a function, or of React or the page itself, a
queued result such as `mockReturnValueOnce`, a promise, a test file that spies, sets
timers or names `document`, a suite whose body calls anything but tests and hooks, a
`findBy` query that is not awaited, a test that reaches no assertion. Only the module
mocks of a runner setup file are read.

An object or array of a module or a suite exists before the test starts, so
code that runs earlier may have changed it: another test, a hook, a table, a
first value such as `const rows = [patch()]`. The run reads such an object as
written only when no file that may be handed it writes to an object it did not
just make. Starting from the test file and the component's file, those are the
files behind every import, up to an import that is only the tag of an element
that names no value, such as `<Check size="2" />`. When a file exports the
object, the files behind such tags count too. A package outside a short list of
libraries that leave their arguments alone may write. Otherwise the run stops.
Strings, numbers and booleans in a `const` stay known. A page rendered before
the tests, in a module, a suite body or `beforeAll`, stops the run too.

The run is bounded: 20,000 steps, 64 nested calls, 16 related tests for a line,
32 other files and 64 KiB for a file. Past a bound it gives no answer.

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
- Timers, promises, requests and custom events are not read yet.

## Acceptance Examples

1. `cents / 100` becomes `cents / 1000`; the only test renders `cents={0}` and
   expects `0.00`: `weakly_exposed`.
2. As example 1, with a second test that renders `cents={250}`: `exposed`.
3. As example 1, where the component imports a package that is not listed: the verdict it had
   without this rule.
4. `"9+"` becomes `"10+"` in one arm of a condition; the only test renders that
   arm and expects `getByText("10+")` to be in the document: `exposed`.
5. As example 4, where the test's props render the other arm: `weakly_exposed`.
6. As example 4, where the text comes from a component of another file that reads a
   hook the test mocks with `vi.mock`: `exposed` when the mocked result renders the
   changed arm, `weakly_exposed` when it renders the other.
7. The only changed line deletes a `Set` cleanup from an effect; the only test never
   unmounts: `weakly_exposed`. With a second test that unmounts and checks the set's
   `size`: `exposed`.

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
  `render_run/files.rs`: other files and module mocks;
  `render_run/library.rs`: known functions; `render_run/value.rs`: values;
  `render_run/keyed.rs`: `Set` and `Map`;
  `render_run/quiet.rs`: code outside the test; `render_run/shared.rs`: objects
  that outlive a test.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_render_reading` (both rules).

## Metrics

- `typescript_render_run_mismatch`: unit cases whose answer differs from
  Vitest. Target: zero.
