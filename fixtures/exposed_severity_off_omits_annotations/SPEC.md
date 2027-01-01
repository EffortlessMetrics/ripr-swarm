# Fixture: exposed_severity_off_omits_annotations

Spec: RIPR-SPEC-0008

Issue: #17602

## Given

The input is the `typescript_rejects_literal_equality` workspace and diff. The
diff changes the thrown rejection reason and the normal return of `load`. The
rejection finding is `exposed` and the return finding is not. `ripr.toml` sets:

```toml
[severity.findings]
exposed = "off"
```

## When

`ripr check --root input --diff diff.patch --mode fast` renders each golden
surface.

## Then

- `sarif.json` carries no `ripr.finding.exposed` result and keeps the other
  finding's result, so code scanning opens no alert for positive evidence.
- `github.txt` carries no annotation for the exposed finding.
- `check.json` and the human outputs still list the exposed finding, with
  `severity` `off`.
- The classes and the analyzer evidence match the sibling fixture.

## Must Not

- Drop or reclassify the non-exposed finding.
- Accept `off` for any other finding class: `weakly_exposed = "off"` is still
  refused at load.
