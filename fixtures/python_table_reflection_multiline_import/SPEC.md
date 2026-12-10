# Fixture: python_table_reflection_multiline_import

Spec: RIPR-SPEC-0028

## Given

A namespace package whose bridge re-exports the table module through a parenthesized import with a closing bracket in a comment. Only the bridge links the reflective store, loaded by conftest, to the table module; the test imports the table module alone. The store restores the original price.

## When

The silver entry changes from 5 to 6.

## Then

The finding reads `weakly_exposed` (reach only, #16975; was `static_unknown`). Import links are read from whole statements, so the bridge connects to the table module and the reflective store is in its component.

## Must Not

Read import links from the first physical line only, or promote the edit to `exposed`.

These are static analyzer stimuli, not executed pytest fixtures. RIPR-SPEC-0108 pins the finding independently of golden blessing. Native pytest on the unchanged test passes on the original and the edited module.
