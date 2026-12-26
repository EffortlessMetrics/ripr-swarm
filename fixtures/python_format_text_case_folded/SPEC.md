# Fixture: python_format_text_case_folded

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

One pytest test compares `label('Box', 2).lower()` with an exact string (#20313).

## When

The text of the `%` format changes from `items` to `Items`. `.lower()` returns the same string, so the test passes before and after the edit.

## Then

One `weakly_exposed` finding: rule 30 reads the case folder as a coarse projection of an edit to the text of a format string.

## Must Not

Credit the exact assertion with the case change. Before #20313 the edit was reported as `exposed`.
