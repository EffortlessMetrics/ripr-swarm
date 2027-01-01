# RIPR-SPEC-0243 addendum: a function tests reach only through a component file is unknown

**Rule 21d, after rule 21b (#20700).** ripr does not read single-file components (`.vue`, `.svelte`). It follows the
imports of every test file, and reads a component on that route for the imports
in its `<script>` blocks only. When a changed owner has no related test and a
component a test loads, or a module below that component, imports the owner (or
an export that calls it, or its module as a namespace), the finding reads
`static_unknown` with reach, observation and discrimination unknown. It names
the test file, the component and the importing module, and the run carries a
`language_scope_unsupported` limitation, `typescript_unread_component_route`,
so its analysis is not complete. Its next step is to check the tests that render
the component, not to add a test. The rule relates no test and credits no
oracle; an owner with a related test keeps its ordinary verdict. A component no
test loads, an export no file below a component imports, and a component named
only through a bundler alias that no tsconfig `paths` carries keep the
confident negative. Rule 21b is read first, then this rule, then rules 21b-2 and 21c.

**The owner's own package first (#22896).** When the test on the component route
is in another package than the owner, a route that starts in the owner's package
is named instead. If there is none, and a test of the owner's package loads the
owner's file through module imports alone, the finding names that test first:
the one named after the changed file (`label.test.ts` for `label.ts`), else the
nearest. Only an import that runs the file counts: a value or side-effect
import, a value re-export, or `import("...")` with a literal path. An import of
types only, a comment, a plain string and a type test (`*.test-d.ts`) do not.
The finding stays `static_unknown` and its next step names the test's path. The
component is still unread, so its route stays in `missing` and the run keeps
its `typescript_unread_component_route` limitation. Without such a test the
component route is named as before. Package means the nearest `package.json`; a
test file below none is in no package and is not named. A module the test file
mocks (`vi.mock`, `jest.mock`) does not run there, so neither it nor what only
it loads counts as loaded.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/unread_components.rs`
  follows imports from test files through component files;
  `UntracedReach::Component` in `classifier.rs` makes the finding unknown and
  `unread_component_limitation` in `mod.rs` makes the run incomplete.
