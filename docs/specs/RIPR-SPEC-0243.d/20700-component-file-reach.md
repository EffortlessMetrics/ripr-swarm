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

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/unread_components.rs`
  follows imports from test files through component files;
  `UntracedReach::Component` in `classifier.rs` makes the finding unknown and
  `unread_component_limitation` in `mod.rs` makes the run incomplete.
