# Fixture: python_method_result_local_guarded_assert_weak

Spec: RIPR-SPEC-0238

Additional contract: #17865; #17881 (RIPR-SPEC-0028 body guard); RIPR-SPEC-0108
(honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more. The test binds
`response = View().headers_for(500)` and asserts the whole dict only under
`if sys.platform == "plan9":`, which never holds on the platforms the test
runs on.
The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `static_unknown`. Every assertion of the only related test sits
behind a body guard the test does not set, which #17881 reads as the body form of a
conditional skip (RIPR-SPEC-0028): static evidence does not establish that any
assertion runs. The analyzer limit names the guard and its line. Before #17881 this
fixture read `weakly_exposed` with a "does not observe the changed owner's output"
next step, which pointed at the wrong repair: the assertion is exact but never runs.
The fixture name keeps its original `_weak` suffix for history.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> static_unknown
```

## Must Not

- Credit a result-local assertion that a guard can skip.
